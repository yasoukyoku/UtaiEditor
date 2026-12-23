// SPDX-License-Identifier: GPL-3.0-or-later
// One connection to core or to the guardian, from a stream that is still opening to its end: the hello, the queue in front
// of the stream, the limits of time, and the reason why it ended. What happens is told as an event; nothing here waits or
// logs.
import type { Duplex } from "node:stream";
import {
  HANDSHAKE_TIMEOUT_MS,
  IPC_FRAME_MALFORMED,
  IPC_PEER_GONE,
  IPC_TIMEOUT,
  WRITE_TIMEOUT_MS,
} from "../../../../ui/src/generated/protocol/constants.ts";
import { SESSION_HELLO, SESSION_PROTOCOL_ERROR } from "../../../../ui/src/generated/protocol/methods.ts";
import type { ErrorObject, Hello, HelloResult, ProtocolError } from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "./clock.ts";
import { Endpoint, negotiate } from "./endpoint.ts";
import type { Encoded, EndpointEvent, Reply } from "./endpoint.ts";
import type { Envelope, Id, RpcError } from "./envelope.ts";
import { errorObject } from "./errors.ts";
import { encodeFrame } from "./framing.ts";

/**
 * How long the stream may take to say that it is open. The pipe is opened before the stream is made, in one attempt that
 * does not wait for a busy pipe, and the stream says so on the next turn; so this is a bound and no wait.
 */
const OPEN_TIMEOUT_MS = 250;
/** How long a message waits for room in the queue before it is given up. */
const SEND_WAIT_MS = 100;
/**
 * The wait runs as so many timers one after the other. Nothing leaves the queue while this thread is busy; a busy stretch
 * delays only the step that is due, so it uses up that step and not the whole wait.
 */
const SEND_WAIT_STEPS = 4;
/** How long our last notice has to leave after a header that cannot be read. */
const DRAIN_MS = 1000;
/** The queue holds this many messages of the largest size that our hello announces. */
const QUEUED_MESSAGES = 4;
/** After so many events the event loop gets a turn, in which the windows are served. */
const EVENTS_PER_TURN = 64;

/** What became of a message at once. */
export type Sending =
  /** It is in the queue and counted. */
  | { readonly kind: "sent" }
  /** There is no room yet; a `waited` event with this ticket follows, unless the connection is closed before. */
  | { readonly kind: "waits"; readonly ticket: number }
  /** It is not sent and never will be. */
  | { readonly kind: "refused"; readonly error: ErrorObject };

/** The part of the connection to core that sends. It may be used once the connection is ready, also after its end. */
export interface CoreSender {
  request(method: string, params: unknown): { readonly id: Id; readonly sending: Sending };
  notify(method: string, params: unknown): Sending;
  /** Refuses a request of core. */
  refuse(id: Id, error: RpcError): Sending;
}

/** What the peer's messages led to. Automatic answers are sent by the connection and not passed on. */
export type Received = Exclude<EndpointEvent, { kind: "reply" }>;

/** Why a connection ended by itself. */
export interface EndReason {
  readonly name: "peerClosed" | "truncatedFrame" | "io" | "fatalFraming" | "timeout" | "refused";
  readonly error: ErrorObject;
}

export type ConnectionEvent =
  /** The peer has answered our hello. Before this only diagnostics come, as `received`. */
  | { readonly kind: "ready"; readonly peer: HelloResult }
  | { readonly kind: "received"; readonly event: Received }
  /** What became of a message that had to wait; without an error it was sent after all. */
  | { readonly kind: "waited"; readonly ticket: number; readonly error: ErrorObject | null }
  /** The last event. The stream is closed. */
  | { readonly kind: "ended"; readonly reason: EndReason };

type Outgoing =
  | Extract<Envelope, { kind: "request" | "notification" }>
  | { readonly kind: "error"; readonly id: Id; readonly error: RpcError };

/** What has happened and was not handled yet. */
type Pending = EndpointEvent | Extract<ConnectionEvent, { kind: "waited" | "ended" }>;

interface Waiting {
  readonly ticket: number;
  readonly message: Outgoing;
  readonly cancelLimit: () => void;
}

export class Connection implements CoreSender {
  readonly #stream: Duplex;
  readonly #hello: Hello;
  readonly #peer: string;
  readonly #run: string;
  readonly #onEvent: (event: ConnectionEvent) => void;
  readonly #enter: (run: () => void) => void;
  readonly #endpoint: Endpoint;
  #state: "opening" | "hello" | "up" = "opening";
  /** Set once nothing more may be sent. The stream can still be open then, for our last notice. */
  #end: EndReason | "localClose" | undefined;
  /** The largest message that the peer takes. */
  #sendLimit: number;
  /** Cancels the limit for opening, for the hello or for the last notice; there is only one of them at a time. */
  #cancelLimit: () => void;

  /** The frames behind the one that the stream is taking, with the sum of their bytes. */
  readonly #queue: Encoded[] = [];
  #queuedBytes = 0;
  /** Cancels the limit of the frame that the stream is taking; undefined while it takes none. */
  #cancelWriteLimit: (() => void) | undefined;
  /** The messages that wait for room in the queue, oldest first. */
  #line: Waiting[] = [];
  #nextId = 1;
  #nextTicket = 1;

  #events: Pending[] = [];
  /** While events are handled, also between two turns. */
  #delivering = false;
  /**
   * The events handled in this turn of the event loop, from all chunks: Node can hand over one chunk after the other in
   * the same turn, so only the next turn starts the count over.
   */
  #handled = 0;
  #discardedEvents = 0;

  /**
   * `stream` is a stream to a pipe that is open, which emits "connect" when it may be written to, as the socket that
   * pipeOpen.ts makes of the module's descriptor does on the next turn; it must not use its buffers again, as a socket
   * with `onread` does. `peer` is what the process at the other end is called in errors until its hello says it, and `run`
   * is the run that it must belong to. The clock dates the start of the connection in its counts. `enter` runs each call
   * into this code that does not come from a call of its owner: the stream's events, the callbacks of its writes, and its
   * timers. The link to core passes its guard, so that what this code throws fails the link (link.ts).
   */
  constructor(
    stream: Duplex,
    hello: Hello,
    peer: string,
    run: string,
    clock: QpcClock,
    onEvent: (event: ConnectionEvent) => void,
    enter: (run: () => void) => void,
  ) {
    this.#stream = stream;
    this.#hello = hello;
    this.#peer = peer;
    this.#run = run;
    this.#onEvent = onEvent;
    this.#enter = enter;
    this.#sendLimit = hello.maxMessageBytes;
    this.#endpoint = new Endpoint(hello.maxMessageBytes, clock.since(), hello.role, peer);
    this.#cancelLimit = this.#limit(OPEN_TIMEOUT_MS, "pipe connect deadline exceeded");
    stream.on("connect", () => enter(() => this.#opened()));
    stream.on("data", (chunk: Buffer) => enter(() => this.#read(chunk)));
    stream.on("end", () => enter(() => this.#streamEnded()));
    // This listener stays for good: an error that nobody listens for would end the shell.
    stream.on("error", (error: NodeJS.ErrnoException) => enter(() => this.#streamFailed(error)));
    stream.on("close", () =>
      enter(() => {
        // A stream can close without "end" or "error".
        this.#streamEnded();
        if (typeof this.#end === "object") this.#tell({ kind: "ended", reason: this.#end });
      }),
    );
  }

  request(method: string, params: unknown): { id: number; sending: Sending } {
    const id = this.takeId();
    return { id, sending: this.requestAs(id, method, params) };
  }

  /** The id of a new request. The link takes it before it sends, so that a request that it refuses has one too. */
  takeId(): number {
    return this.#nextId++;
  }

  /** Sends a request under an id that takeId() gave. */
  requestAs(id: number, method: string, params: unknown): Sending {
    return this.#send({ kind: "request", id, method, params });
  }

  notify(method: string, params: unknown): Sending {
    return this.#send({ kind: "notification", method, params });
  }

  refuse(id: Id, error: RpcError): Sending {
    return this.#send({ kind: "error", id, error });
  }

  /** Closes the connection at once. No event comes afterwards, also not for a message that waits. */
  close(): void {
    try {
      this.#decide("localClose");
    } finally {
      // If the end was decided before, its event would still come. The stream is given up also when the limit of a
      // message that waits cannot be cancelled, which the caller still gets.
      this.#end = "localClose";
      this.#events = [];
      this.#shut();
    }
  }

  /**
   * Takes nothing more to send, and closes the connection once everything that was sent has left. `closed` is called when
   * the stream is closed, whatever closed it; no event comes meanwhile. A peer that reads nothing can hold this up to the
   * limit of a write.
   */
  drain(closed: () => void): void {
    if (this.#stream.closed) return closed();
    this.#stream.once("close", () => this.#enter(closed));
    this.#decide("localClose");
    if (!this.#stream.destroyed) this.#writeNext();
  }

  /** The fields of link.stats that a connection knows. They are final once it has ended or was closed. */
  report() {
    const { frames, bytes } = this.#endpoint.uncounted();
    return {
      stats: this.#endpoint.stats(),
      unsentFrames: this.#queue.length + (this.#cancelWriteLimit === undefined ? 0 : 1),
      // The two that count threads: here one thread reads and handles.
      inboundWaits: 0,
      discardedEvents: this.#discardedEvents,
      panickedThreads: 0,
      uncountedFrames: frames,
      uncountedBytes: bytes,
    };
  }

  #opened(): void {
    this.#state = "hello";
    this.#cancelLimit();
    this.#cancelLimit = this.#limit(HANDSHAKE_TIMEOUT_MS, "session handshake deadline exceeded");
    const error = this.#push({ kind: "request", id: 0, method: SESSION_HELLO, params: this.#hello });
    if (error !== undefined) this.#finish("refused", error);
  }

  #read(chunk: Buffer): void {
    // The stream runs on for our last messages, and what the peer sends meanwhile is dropped.
    if (this.#end !== undefined) return;
    this.#events.push(...this.#endpoint.feed(chunk));
    const { fatal } = this.#endpoint;
    if (fatal !== undefined) {
      this.#decide({ name: "fatalFraming", error: fatal });
      this.#cancelLimit();
      this.#cancelLimit = limit(this.#enter, DRAIN_MS, () => this.#shut());
      this.#answer({ kind: "notification", method: SESSION_PROTOCOL_ERROR, params: { error: fatal } });
      this.#writeNext();
    }
    this.#deliver();
  }

  #streamEnded(): void {
    const cut = this.#endpoint.finish();
    if (cut === undefined) this.#finish("peerClosed", this.#peerGone("peer closed between frames"));
    else this.#finish("truncatedFrame", this.#peerGone(cut.englishDetail));
  }

  /**
   * The message of such an error can have the path of the pipe in it, so only its code is used. The pipe was open before
   * the stream was made, so an error before "connect" is one of the stream too.
   */
  #streamFailed({ code = "unknown error" }: NodeJS.ErrnoException): void {
    this.#finish("io", this.#peerGone(`stream read failed: ${code}`));
  }

  /** The first reason is the one that is told. A message that still waits was not sent. */
  #decide(reason: EndReason | "localClose"): void {
    if (this.#end !== undefined) return;
    this.#end = reason;
    for (const { ticket, cancelLimit } of this.#line) {
      cancelLimit();
      this.#events.push({ kind: "waited", ticket, error: this.#notSent() });
    }
    this.#line = [];
  }

  #finish(name: EndReason["name"], error: ErrorObject): void {
    this.#decide({ name, error });
    this.#shut();
    this.#deliver();
  }

  /**
   * Gives the stream up; a frame that it is still taking counts as unsent. Not end(), which waits for the peer. The stream
   * is destroyed also when a step before it throws, which the caller still gets.
   */
  #shut(): void {
    try {
      this.#cancelLimit();
      this.#cancelWriteLimit?.();
      this.#endpoint.finish();
    } finally {
      this.#stream.destroy();
    }
  }

  #send(message: Outgoing): Sending {
    if (this.#end !== undefined) return { kind: "refused", error: this.#notSent() };
    if (this.#line.length === 0 && this.#hasRoom()) {
      const error = this.#push(message);
      return error === undefined ? { kind: "sent" } : { kind: "refused", error };
    }
    // An endpoint of its own finds what the peer would never take, without counting a message that may not leave.
    const trial = new Endpoint(this.#sendLimit, () => 0, this.#hello.role, this.#peer).send(message);
    if ("error" in trial) return { kind: "refused", error: trial.error };
    const ticket = this.#nextTicket++;
    const giveUp = () => {
      // All wait equally long, so the first in the line is the first to give up.
      this.#line.shift();
      const error = this.#timeout(SEND_WAIT_MS, `not sent: the queue to ${this.#peer} had no room`);
      this.#tell({ kind: "waited", ticket, error });
    };
    this.#line.push({ ticket, message, cancelLimit: limit(this.#enter, SEND_WAIT_MS, giveUp, SEND_WAIT_STEPS) });
    return { kind: "waits", ticket };
  }

  /** Whether one more message fits, whatever its size. */
  #hasRoom(): boolean {
    return this.#queuedBytes + this.#sendLimit <= this.#queueBound();
  }

  #queueBound(): number {
    return QUEUED_MESSAGES * this.#hello.maxMessageBytes;
  }

  /** Puts a message into the queue and counts it, or tells why it cannot be sent. */
  #push(message: Outgoing): ErrorObject | undefined {
    const sent =
      message.kind === "error"
        ? this.#endpoint.sendError(message.id, message.error)
        : this.#endpoint.send(message);
    if ("error" in sent) return sent.error;
    this.#enqueue(sent);
    return undefined;
  }

  #enqueue(frame: Encoded): void {
    this.#queue.push(frame);
    this.#queuedBytes += frame.bytes;
    this.#writeNext();
  }

  /**
   * Sends an automatic answer. It does not wait for room but may use a reserve of one message behind the queue. Our last
   * notice may go beyond that too, so that the frames in front of it still leave.
   */
  #answer(reply: Reply): void {
    const { sent, error } = this.#endpoint.sendReply(reply);
    if (sent !== undefined) this.#enqueue(sent);
    else if (error !== undefined) this.#tell({ kind: "protocolError", error });
    if (this.#end === undefined && this.#queuedBytes > this.#queueBound() + this.#sendLimit) {
      const detail = "automatic reply reserve exhausted: peer asks faster than it reads";
      const exhausted = this.#timeout(WRITE_TIMEOUT_MS, detail);
      this.#tell({ kind: "protocolError", error: exhausted });
      this.#finish("timeout", exhausted);
    }
  }

  /** Gives the stream one frame at a time, because its own buffer has no bound and no limit of time. */
  #writeNext(): void {
    if (this.#cancelWriteLimit !== undefined) return;
    const frame = this.#queue.shift();
    if (frame === undefined) {
      if (this.#end !== undefined) this.#shut();
      return;
    }
    this.#queuedBytes -= frame.bytes;
    this.#cancelWriteLimit = this.#limit(WRITE_TIMEOUT_MS, "frame write deadline exceeded");
    this.#stream.write(encodeFrame(frame.text), (error) => this.#enter(() => this.#written(error)));
    let next: Waiting | undefined;
    while (this.#hasRoom() && (next = this.#line.shift()) !== undefined) {
      next.cancelLimit();
      this.#tell({ kind: "waited", ticket: next.ticket, error: this.#push(next.message) ?? null });
    }
  }

  #written(error: NodeJS.ErrnoException | null | undefined): void {
    // The end of the stream has its own event, or was our doing.
    if (this.#stream.destroyed) return;
    if (error) {
      const { code = "unknown error" } = error;
      // What a pipe says when its other end is gone: EOF if it went during the write, EPIPE if before.
      if (code === "EPIPE" || code === "EOF") {
        this.#finish("peerClosed", this.#peerGone(`peer closed while writing: ${code}`));
      } else {
        this.#finish("io", this.#peerGone(`stream write failed: ${code}`));
      }
      return;
    }
    this.#cancelWriteLimit?.();
    this.#cancelWriteLimit = undefined;
    this.#writeNext();
  }

  #tell(event: Pending): void {
    this.#events.push(event);
    this.#deliver();
  }

  /** Handles the events in their order. One that comes up meanwhile takes its place behind the others. */
  #deliver(): void {
    if (this.#delivering) return;
    this.#delivering = true;
    this.#turn();
  }

  #turn(): void {
    while (this.#handled < EVENTS_PER_TURN) {
      const event = this.#events.shift();
      if (event === undefined) {
        this.#delivering = false;
        this.#stream.resume();
        return;
      }
      if (this.#handled === 0) {
        setImmediate(() =>
          this.#enter(() => {
            this.#handled = 0;
            if (this.#delivering) this.#turn();
          }),
        );
      }
      this.#handled += 1;
      this.#handle(event);
    }
    // Nothing more is read meanwhile, so what waits here is never more than one chunk.
    this.#stream.pause();
  }

  #handle(event: Pending): void {
    if (event.kind === "waited" || event.kind === "ended") {
      this.#onEvent(event);
    } else if (this.#state !== "up" && this.#end === undefined) {
      this.#takeHello(event);
    } else if (event.kind === "reply") {
      if (this.#end === undefined) this.#answer(event.reply);
    } else if (this.#state === "up" || event.kind === "protocolError") {
      this.#onEvent({ kind: "received", event });
    } else {
      this.#discardedEvents += 1;
    }
  }

  /** The first message of the peer has to be the answer to our hello. */
  #takeHello(event: EndpointEvent): void {
    const message = event.kind === "message" ? event.message : undefined;
    if (message?.kind === "response") {
      this.#accept(message.result as HelloResult);
    } else if (message?.kind === "error") {
      this.#finish("refused", message.error.data);
    } else if (message?.kind === "notification" && message.method === SESSION_PROTOCOL_ERROR) {
      this.#finish("refused", (message.params as ProtocolError).error);
    } else {
      this.#finish("refused", this.#malformed("expected hello result"));
    }
  }

  #accept(peer: HelloResult): void {
    if (peer.runId !== this.#run) {
      this.#finish("refused", this.#malformed(`server run id ${peer.runId} differs from expected ${this.#run}`));
      return;
    }
    const agreed = negotiate(this.#hello, peer);
    if ("error" in agreed) {
      this.#finish("refused", agreed.error);
      return;
    }
    this.#cancelLimit();
    this.#state = "up";
    this.#sendLimit = agreed.maxMessageBytes;
    this.#endpoint.setSendLimit(agreed.maxMessageBytes);
    this.#onEvent({ kind: "ready", peer });
  }

  /** A limit that ends the connection. */
  #limit(ms: number, detail: string): () => void {
    return limit(this.#enter, ms, () => this.#finish("timeout", this.#timeout(ms, detail)));
  }

  #notSent(): ErrorObject {
    const cause = typeof this.#end === "object" ? ` (${this.#end.error.englishDetail})` : "";
    return this.#peerGone(`not sent: the connection to ${this.#peer} has ended${cause}`);
  }

  #timeout(ms: number, detail: string): ErrorObject {
    return errorObject(IPC_TIMEOUT, { component: this.#endpoint.peerRole, timeout_ms: ms }, detail);
  }

  #peerGone(detail: string): ErrorObject {
    return errorObject(IPC_PEER_GONE, { component: this.#endpoint.peerRole }, detail);
  }

  #malformed(detail: string): ErrorObject {
    return errorObject(IPC_FRAME_MALFORMED, { component: this.#endpoint.peerRole }, detail);
  }
}

/**
 * Calls `over` after so many milliseconds, unless the function that it returns is called before. When this thread was
 * blocked for longer, Node can run the timer before the completion that already waits for the thread; so the time is over
 * only after the event loop has polled once more, which it does before setImmediate. The time runs as `steps` timers one
 * after the other, each planned from the run of the one before. Each timer runs through `enter`, as the connection's
 * other entries do.
 */
function limit(enter: (run: () => void) => void, ms: number, over: () => void, steps = 1): () => void {
  let timer: NodeJS.Timeout | undefined;
  let check: NodeJS.Immediate | undefined;
  const step = (left: number) => {
    timer = setTimeout(
      () =>
        enter(() => {
          if (left > 1) step(left - 1);
          else check = setImmediate(() => enter(over));
        }),
      ms / steps,
    );
  };
  step(steps);
  return () => {
    clearTimeout(timer);
    clearImmediate(check);
  };
}
