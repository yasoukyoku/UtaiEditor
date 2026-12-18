// SPDX-License-Identifier: GPL-3.0-or-later
// One side of the messages of a hop, without its transport: the pipe to core, which carries frames, or the port of a
// page, which carries whole texts. It checks and counts every message, keeps the open requests of both sides, and makes
// the answers that need nobody else.
import { errorCodes } from "../../../../ui/src/generated/error-codes.ts";
import type { ErrorCode } from "../../../../ui/src/generated/error-codes.ts";
import {
  INTERNAL_ERROR,
  INVALID_PARAMS,
  INVALID_REQUEST,
  IPC_FRAME_MALFORMED,
  IPC_MESSAGE_TOO_LARGE,
  PARSE_ERROR,
  PROTOCOL_VERSION_MISMATCH,
} from "../../../../ui/src/generated/protocol/constants.ts";
import { SESSION_HELLO, SESSION_PROTOCOL_ERROR, SESSION_STATS } from "../../../../ui/src/generated/protocol/methods.ts";
import type {
  ErrorObject,
  Hello,
  HelloResult,
  MethodStats,
  SessionStatsResult,
} from "../../../../ui/src/generated/protocol/types.ts";
import {
  decode,
  encode,
  isObject,
  isRequestId,
  Malformed,
  methodTypes,
  parse,
  rpcError,
  unknownRequest,
} from "./envelope.ts";
import type { Envelope, Id, RpcError } from "./envelope.ts";
import { errorObject } from "./errors.ts";
import { Decoder, tooLarge } from "./framing.ts";
import type { Frame, FramingError } from "./framing.ts";

/** The most unknown method names that are kept, as rows and to tell each of them once. */
const MAX_UNKNOWN_METHODS = 32;
/** The longest unknown name that is kept, in UTF-8 bytes; the generated ones are far shorter. */
const MAX_METHOD_NAME_BYTES = 128;
/** The row of messages without a usable method name. */
const PROTOCOL_ROW = "<protocol>";
/** The row of the unknown methods whose names are not kept. */
const UNKNOWN_ROW = "<unknown>";

/** Every kind of message but a request. */
export type Reply = Exclude<Envelope, { kind: "request" }>;

/** What a received message led to. */
export type EndpointEvent =
  /** A valid message for the host: a request, a notification, or the answer to one of its own requests. */
  | { readonly kind: "message"; readonly message: Envelope }
  | { readonly kind: "clock"; readonly record: Uint8Array }
  /** An automatic answer, for the host to send with sendReply. */
  | { readonly kind: "reply"; readonly reply: Reply }
  /** A message broke the protocol; it is not delivered. */
  | { readonly kind: "protocolError"; readonly error: ErrorObject }
  /** `first` is true once for each name that is kept and once for all others, so a log of these stays short. */
  | { readonly kind: "unknownNotification"; readonly method: string; readonly first: boolean };

/** A message that is counted as sent; `bytes` is its size in UTF-8, without the header of a frame. */
export interface Encoded {
  readonly text: string;
  readonly bytes: number;
}
/** A message that is not sent; nothing was counted. */
export interface Refused {
  readonly error: ErrorObject;
}

export class Endpoint {
  readonly #receiveLimit: number;
  #sendLimit: number;
  readonly #since: () => number;
  readonly #localRole: string;
  #peerRole: string;
  readonly #decoder: Decoder;
  #fatal: ErrorObject | undefined;
  #isFirst = true;
  /** The methods of our own open requests and of those of the peer. */
  readonly #pending = new Map<Id, string>();
  readonly #incoming = new Map<Id, string>();
  readonly #rows = new Map<string, MethodStats>();
  #unknownRows = 0;
  readonly #toldUnknown = new Set<string>();
  #toldOtherUnknown = false;
  #countedFrames = 0;
  #uncountedFrames = 0;
  #uncountedBytes = 0;

  /**
   * `maxBytes` is the largest message that this side takes, and the largest it sends until setSendLimit. `since` gives the
   * start of the connection in ticks; it is asked each time, because their frequency is known only from the peer's hello.
   */
  constructor(maxBytes: number, since: () => number, localRole: string, expectedPeer: string) {
    this.#receiveLimit = maxBytes;
    this.#sendLimit = maxBytes;
    this.#since = since;
    this.#localRole = localRole;
    this.#peerRole = expectedPeer;
    this.#decoder = new Decoder(maxBytes);
  }

  /** What errors call the peer: the expected role, then the one that the answer to our hello states. */
  get peerRole(): string {
    return this.#peerRole;
  }

  /** The error after which the stream of frames cannot be read any further. */
  get fatal(): ErrorObject | undefined {
    return this.#fatal;
  }

  /** The messages so far, by method; an answer counts in the row of its request. */
  stats(): SessionStatsResult {
    const rows = Array.from(this.#rows, ([method, row]) => [method, { ...row }] as const);
    return { sinceQpc: this.#since(), byMethod: Object.fromEntries(rows) };
  }

  /** The received frames that are in no row. */
  uncounted(): { frames: number; bytes: number } {
    return { frames: this.#uncountedFrames, bytes: this.#uncountedBytes };
  }

  /** Lowers what is sent to what both sides take. What is received keeps the limit that our hello announced. */
  setSendLimit(maxBytes: number): void {
    this.#sendLimit = maxBytes;
  }

  /** Takes a chunk of a stream of frames, split anywhere. */
  feed(chunk: Buffer): EndpointEvent[] {
    const out: EndpointEvent[] = [];
    for (const frame of this.#decoder.feed(chunk)) this.#take(frame, out);
    return out;
  }

  /** Takes one message that came as a text, without a frame. */
  receive(text: string): EndpointEvent[] {
    const out: EndpointEvent[] = [];
    const bytes = Buffer.byteLength(text);
    this.#take(bytes > this.#receiveLimit ? tooLarge(bytes) : { kind: "json", body: text, bytes }, out);
    return out;
  }

  /**
   * Nothing more will be received. Counts a frame that was cut off, and gives the error about it; a second call does
   * neither.
   */
  finish(): ErrorObject | undefined {
    const cut = this.#decoder.finish();
    if (cut === undefined) return undefined;
    if (cut.received !== undefined) this.#countLost(cut.received);
    return malformed(this.#peerRole, cut.detail);
  }

  /** Writes a message for the peer, counts it and, for a request, waits for its answer. */
  send(message: Envelope): Encoded | Refused {
    if (message.kind === "request" && this.#pending.has(message.id)) {
      return this.#refused("duplicate outstanding request id");
    }
    const method = this.#methodOf(message);
    if (method === undefined) return this.#refused("unknown reply id");
    let text: string;
    try {
      text = encode(message);
    } catch (error) {
      return this.#refused(reason(error));
    }
    const bytes = Buffer.byteLength(text);
    if (bytes > this.#sendLimit) {
      const sizes = { size_bytes: bytes, limit_bytes: this.#sendLimit };
      return { error: errorObject(IPC_MESSAGE_TOO_LARGE, sizes, "outbound message exceeds maximum") };
    }
    this.#record(method, false, bytes);
    if (message.kind === "request") this.#pending.set(message.id, method);
    else if (message.kind !== "notification" && message.id !== null) this.#incoming.delete(message.id);
    return { text, bytes };
  }

  /**
   * Refuses a request of the peer with an error of our own. An error that lacks a parameter of its code is not sent, and
   * the request can still be answered.
   */
  sendError(id: Id, error: RpcError): Encoded | Refused {
    const { code, params } = error.data;
    const declared = Object.hasOwn(errorCodes, code) ? errorCodes[code as ErrorCode].params : [];
    const missing = declared.find((name) => !Object.hasOwn(params, name));
    if (missing !== undefined) return this.#refused(`${code} requires parameter ${missing}`);
    if (!this.#incoming.has(id)) return this.#refused("unknown response id");
    return this.send({ kind: "error", id, error });
  }

  /**
   * Sends an answer so that its request always ends here: an answer that is too large is replaced by an error response
   * with the size error, and if nothing can be sent the request is forgotten, so that a peer cannot make us keep it.
   * `error` is what the answer met, also when its replacement was sent.
   */
  sendReply(reply: Reply): { sent?: Encoded; error?: ErrorObject } {
    const sent = this.send(reply);
    if (!("error" in sent)) return { sent };
    const { error } = sent;
    if (reply.kind === "notification" || reply.id === null) return { error };
    if (error.code === IPC_MESSAGE_TOO_LARGE) {
      const replacement = this.send({ kind: "error", id: reply.id, error: rpcError(INTERNAL_ERROR, error) });
      if (!("error" in replacement)) return { sent: replacement, error };
    }
    this.#incoming.delete(reply.id);
    return { error };
  }

  #take(frame: Frame | { kind: "json"; body: string; bytes: number }, out: EndpointEvent[]): void {
    const counted = this.#countedFrames;
    if (frame.kind === "error") this.#broken(frame, out);
    else if (frame.kind === "clock") out.push({ kind: "clock", record: frame.body });
    else this.#message(frame.body, frame.bytes, out);
    if (this.#countedFrames === counted) this.#countLost(frame.bytes);
    this.#isFirst = false;
  }

  #broken(frame: FramingError, out: EndpointEvent[]): void {
    let error = malformed(this.#peerRole, frame.detail);
    if (frame.code === IPC_MESSAGE_TOO_LARGE) {
      error = errorObject(frame.code, { size_bytes: frame.bytes, limit_bytes: this.#receiveLimit }, frame.detail);
      // Nobody can tell which request this was, so the peer gets a notification instead of an answer.
      out.push({ kind: "reply", reply: { kind: "notification", method: SESSION_PROTOCOL_ERROR, params: { error } } });
    }
    if (frame.fatal) this.#fatal = error;
    out.push({ kind: "protocolError", error });
  }

  #message(body: Uint8Array | string, bytes: number, out: EndpointEvent[]): void {
    let raw: unknown;
    let message: Envelope;
    try {
      raw = parse(body);
      message = decode(raw, isObject(raw) ? this.#pending.get(raw.id as Id) : undefined);
    } catch (error) {
      this.#refuse(raw, bytes, malformed(this.#peerRole, reason(error)), out);
      return;
    }
    if (message.kind === "request") {
      this.#request(message, bytes, out);
      return;
    }
    if (message.kind === "notification") {
      const { method } = message;
      this.#record(method, true, bytes);
      if (methodTypes(method) === undefined) {
        out.push({ kind: "unknownNotification", method, first: this.#tellUnknown(method) });
        return;
      }
    } else if (message.id !== null) {
      const method = this.#pending.get(message.id);
      if (method === undefined) {
        const detail = message.kind === "response" ? "unsolicited response" : "unsolicited error response";
        out.push({ kind: "protocolError", error: malformed(this.#peerRole, detail) });
        return;
      }
      this.#pending.delete(message.id);
      this.#record(method, true, bytes);
      // Only the first message can complete the handshake. It names the peer also for the frames behind it in the same
      // chunk, so that the same bytes give the same errors however they are split.
      if (this.#isFirst && method === SESSION_HELLO && message.kind === "response") {
        this.#peerRole = (message.result as HelloResult).role;
      }
    }
    out.push({ kind: "message", message });
  }

  #request(message: Envelope & { kind: "request" }, bytes: number, out: EndpointEvent[]): void {
    const { id, method } = message;
    this.#record(method, true, bytes);
    if (this.#incoming.has(id)) {
      out.push({ kind: "protocolError", error: malformed(this.#peerRole, "duplicate incoming request id") });
      return;
    }
    this.#incoming.set(id, method);
    if (method === SESSION_HELLO) {
      // The shell speaks first on the pipe and needs no hello from a page.
      const error = malformed(this.#peerRole, "session.hello that cannot start the session");
      out.push({ kind: "reply", reply: { kind: "error", id, error: rpcError(INVALID_REQUEST, error) } });
      out.push({ kind: "protocolError", error });
    } else if (methodTypes(method) === undefined) {
      out.push({ kind: "reply", reply: unknownRequest(id, method, this.#localRole) });
    } else if (method === SESSION_STATS) {
      out.push({ kind: "reply", reply: { kind: "response", id, result: this.stats() } });
    } else {
      out.push({ kind: "message", message });
    }
  }

  /** Handles a message that could not be read. Only a request is answered: errors about errors would never end. */
  #refuse(raw: unknown, bytes: number, error: ErrorObject, out: EndpointEvent[]): void {
    const members = isObject(raw) ? raw : {};
    const has = (name: string) => Object.hasOwn(members, name);
    if (!has("result") && !has("error") && !(has("method") && !has("id"))) {
      const id = isRequestId(members.id) ? members.id : null;
      const method = typeof members.method === "string" ? members.method : PROTOCOL_ROW;
      let code: number = INVALID_REQUEST;
      if (raw === undefined) code = PARSE_ERROR;
      else if (methodTypes(method) !== undefined && members.jsonrpc === "2.0" && id !== null) code = INVALID_PARAMS;
      this.#record(method, true, bytes);
      if (id !== null && !this.#incoming.has(id)) this.#incoming.set(id, method);
      out.push({ kind: "reply", reply: { kind: "error", id, error: rpcError(code, error) } });
    }
    out.push({ kind: "protocolError", error });
  }

  /** The method in whose row a message for the peer counts, or undefined for an answer that nobody waits for. */
  #methodOf(message: Envelope): string | undefined {
    if ("method" in message) return message.method;
    const asked = message.id === null ? undefined : this.#incoming.get(message.id);
    return asked ?? (message.kind === "error" ? PROTOCOL_ROW : undefined);
  }

  #record(method: string, incoming: boolean, bytes: number): void {
    const name = this.#rowOf(method);
    const row = this.#rows.get(name) ?? { msgsIn: 0, bytesIn: 0, msgsOut: 0, bytesOut: 0, maxBytes: 0 };
    this.#rows.set(name, row);
    if (incoming) {
      this.#countedFrames += 1;
      row.msgsIn += 1;
      row.bytesIn += bytes;
    } else {
      row.msgsOut += 1;
      row.bytesOut += bytes;
    }
    row.maxBytes = Math.max(row.maxBytes, bytes);
  }

  /** A row of its own, or the collective one, so that a peer cannot make the table grow without end. */
  #rowOf(method: string): string {
    if (this.#rows.has(method) || method === PROTOCOL_ROW || methodTypes(method) !== undefined) return method;
    if (this.#unknownRows === MAX_UNKNOWN_METHODS || method.startsWith("<") || isLongName(method)) return UNKNOWN_ROW;
    this.#unknownRows += 1;
    return method;
  }

  /** Whether an unknown notification of this name is to be told. */
  #tellUnknown(method: string): boolean {
    if (this.#toldUnknown.has(method)) return false;
    if (this.#toldUnknown.size < MAX_UNKNOWN_METHODS && !isLongName(method)) {
      this.#toldUnknown.add(method);
      return true;
    }
    const first = !this.#toldOtherUnknown;
    this.#toldOtherUnknown = true;
    return first;
  }

  #countLost(bytes: number): void {
    this.#uncountedFrames += 1;
    this.#uncountedBytes += bytes;
  }

  /** A mistake of this side. */
  #refused(detail: string): Refused {
    return { error: malformed(this.#localRole, detail) };
  }
}

/** What both sides can do after their hellos, or the refusal of a peer of another major version. */
export function negotiate(local: Hello, peer: HelloResult): { minor: number; maxMessageBytes: number } | Refused {
  if (local.protocol.major !== peer.protocol.major) {
    const params = {
      component: peer.role,
      expected_version: String(local.protocol.major),
      actual_version: String(peer.protocol.major),
    };
    return { error: errorObject(PROTOCOL_VERSION_MISMATCH, params, "peer uses a different major protocol version") };
  }
  return {
    minor: Math.min(local.protocol.minor, peer.protocol.minor),
    maxMessageBytes: Math.min(local.maxMessageBytes, peer.maxMessageBytes),
  };
}

function isLongName(method: string): boolean {
  return Buffer.byteLength(method) > MAX_METHOD_NAME_BYTES;
}

/** `component` is the side that the fault comes from. */
function malformed(component: string, detail: string): ErrorObject {
  return errorObject(IPC_FRAME_MALFORMED, { component }, detail);
}

/** The rule that a message breaks. Any other error is a fault of this program and goes on. */
function reason(error: unknown): string {
  if (error instanceof Malformed) return error.message;
  throw error;
}
