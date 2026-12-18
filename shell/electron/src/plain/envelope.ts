// SPDX-License-Identifier: GPL-3.0-or-later
// Reads and writes one JSON-RPC 2.0 message by the rules of the Rust processes (docs/dev/protocol.md).
import {
  APPLICATION_ERROR,
  INTERNAL_ERROR,
  INVALID_PARAMS,
  INVALID_REQUEST,
  IPC_FRAME_MALFORMED,
  IPC_METHOD_NOT_FOUND,
  METHOD_NOT_FOUND,
  PARSE_ERROR,
} from "../../../../ui/src/generated/protocol/constants.ts";
import { METHOD_TYPES } from "../../../../ui/src/generated/protocol/methods.ts";
import { project, WireError } from "../../../../ui/src/generated/protocol/runtime.ts";
import type { ErrorObject } from "../../../../ui/src/generated/protocol/types.ts";
import { errorObject } from "./errors.ts";

/** The peer keeps the id of a request until it has answered, so it refuses longer ones. In UTF-8 bytes. */
const MAX_REQUEST_ID_BYTES = 256;
/** The Rust processes read no message in which more containers are nested, the message itself included. */
const MAX_NESTING = 127;
const ERROR_CODES: readonly unknown[] = [
  APPLICATION_ERROR,
  PARSE_ERROR,
  INVALID_REQUEST,
  METHOD_NOT_FOUND,
  INVALID_PARAMS,
  INTERNAL_ERROR,
];

export type Id = number | string;
export interface RpcError {
  readonly code: number;
  readonly message: string;
  readonly data: ErrorObject;
}
/** One message. `params` and `result` of a generated method have its types, which decode and encode check. */
export type Envelope =
  | { readonly kind: "request"; readonly id: Id; readonly method: string; readonly params: unknown }
  | { readonly kind: "notification"; readonly method: string; readonly params: unknown }
  | { readonly kind: "response"; readonly id: Id; readonly result: unknown }
  | { readonly kind: "error"; readonly id: Id | null; readonly error: RpcError };

/** A message breaks the rule that the text names. */
export class Malformed extends Error {}

export function rpcError(code: number, data: ErrorObject): RpcError {
  return { code, message: data.englishDetail, data };
}

/** The refusal of a request for a method that `component` does not have. */
export function unknownRequest(id: Id, method: string, component: string): Envelope & { kind: "error" } {
  const data = errorObject(IPC_METHOD_NOT_FOUND, { component, method }, "unknown request method");
  return { kind: "error", id, error: rpcError(METHOD_NOT_FOUND, data) };
}

/** The types of a generated method. A peer chooses the name, so `constructor` must not find what every object has. */
export function methodTypes(method: string): readonly [params: string, result: string | null] | undefined {
  return Object.hasOwn(METHOD_TYPES, method) ? METHOD_TYPES[method as keyof typeof METHOD_TYPES] : undefined;
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** Parses the body of a message and refuses what the Rust processes do not take as JSON. */
export function parse(body: Uint8Array | string): unknown {
  let value: unknown;
  try {
    value = JSON.parse(typeof body === "string" ? body : utf8.decode(body));
  } catch {
    // The parser's own text quotes the message, which must not get into a log.
    throw new Malformed("JSON parse error: not valid JSON in UTF-8");
  }
  const fault = jsonFault(value, false);
  if (fault !== undefined) throw new Malformed(`JSON parse error: ${fault}`);
  return value;
}

/**
 * What JSON.parse takes, or JSON.stringify writes, although the Rust processes cannot read it. An integral number that a
 * double does not hold exactly is valid JSON, so a received one is left to the type of its field: then the request can
 * still be answered under its id.
 */
function jsonFault(value: unknown, outgoing: boolean, depth = 1): string | undefined {
  if (typeof value === "string") return /\p{Surrogate}/u.test(value) ? "unpaired surrogate in a string" : undefined;
  if (typeof value === "number") {
    if (outgoing && !Number.isSafeInteger(value) && Number.isInteger(value)) return "integer outside safe JSON range";
    return Number.isFinite(value) ? undefined : "number out of range";
  }
  if (typeof value !== "object" || value === null) return undefined;
  if (depth > MAX_NESTING) return "recursion limit exceeded";
  // JSON.stringify leaves out an undefined member of an object, but writes null for an undefined item.
  if (Array.isArray(value) && value.includes(undefined)) return "undefined item of an array";
  for (const [name, member] of Object.entries(value)) {
    const fault = jsonFault(name, outgoing) ?? jsonFault(member, outgoing, depth + 1);
    if (fault !== undefined) return fault;
  }
  return undefined;
}

function projected(type: string, value: unknown): unknown {
  try {
    return project(type, value);
  } catch (error) {
    if (!(error instanceof WireError)) throw error;
    throw new Malformed(error.message.slice(IPC_FRAME_MALFORMED.length + 2), { cause: error });
  }
}

/** Whether a request can have this id: a safe integer or a string that is not too long. */
export function isRequestId(id: unknown): id is Id {
  return typeof id === "string" ? Buffer.byteLength(id) <= MAX_REQUEST_ID_BYTES : Number.isSafeInteger(id);
}

function checkId(id: unknown): Id {
  if (typeof id === "string") return id;
  if (typeof id !== "number") throw new Malformed("invalid request identifier");
  if (!Number.isSafeInteger(id)) throw new Malformed("unsafe request identifier");
  return id;
}

function checkRequestId(id: unknown): Id {
  const checked = checkId(id);
  if (!isRequestId(checked)) throw new Malformed(`request identifier exceeds ${MAX_REQUEST_ID_BYTES} bytes`);
  return checked;
}

function checkRpcError(code: unknown, message: unknown, data: ErrorObject): RpcError {
  if (message !== data.englishDetail) throw new Malformed("error message must equal English detail");
  if (!ERROR_CODES.includes(code)) throw new Malformed("unsupported JSON-RPC error mapping");
  return rpcError(code as number, data);
}

/**
 * Reads a parsed message. Fields that the generated types do not have are dropped. `responseMethod` is the method of the
 * open request that this message may answer; its result is then checked as well.
 */
export function decode(raw: unknown, responseMethod: string | undefined): Envelope {
  if (!isObject(raw)) throw new Malformed("JSON-RPC must be an object");
  if (raw.jsonrpc !== "2.0") throw new Malformed("JSON-RPC version must be 2.0");
  // A member counts as there also when it is null.
  const has = (name: string) => Object.hasOwn(raw, name);
  if (has("method")) {
    if (has("result") || has("error")) throw new Malformed("ambiguous request envelope");
    const { method } = raw;
    if (typeof method !== "string") throw new Malformed("method must be a string");
    let params = has("params") ? raw.params : {};
    const types = methodTypes(method);
    if (types !== undefined) {
      if ((types[1] !== null) !== has("id")) throw new Malformed("method direction mismatch");
      params = projected(types[0], params);
    } else if (typeof params !== "object" || params === null) {
      throw new Malformed("invalid unknown method params");
    }
    if (!has("id")) return { kind: "notification", method, params };
    return { kind: "request", id: checkRequestId(raw.id), method, params };
  }
  if (!has("id")) throw new Malformed("response requires id");
  if (has("result") === has("error")) throw new Malformed("response requires exactly one result or error");
  if (has("error")) {
    if (!isObject(raw.error)) throw new Malformed("error must be an object");
    if (!Object.hasOwn(raw.error, "data")) throw new Malformed("error requires data");
    const data = projected("ErrorObject", raw.error.data) as ErrorObject;
    const error = checkRpcError(raw.error.code, raw.error.message, data);
    return { kind: "error", id: raw.id === null ? null : checkId(raw.id), error };
  }
  const type = responseMethod === undefined ? undefined : methodTypes(responseMethod)?.[1];
  const result = typeof type === "string" ? projected(type, raw.result) : raw.result;
  return { kind: "response", id: checkId(raw.id), result };
}

/** Writes a message after the checks that the peer will make. Results and errors go out as they are given. */
export function encode(message: Envelope): string {
  // JSON.stringify leaves out a member that is undefined.
  const body = { jsonrpc: "2.0", ...message, kind: undefined };
  const fault = jsonFault(body, true);
  if (fault !== undefined) throw new Malformed(fault);
  if (message.kind === "response" && message.result === undefined) throw new Malformed("response requires a result");
  if (message.kind === "error") checkRpcError(message.error.code, message.error.message, message.error.data);
  if (message.kind === "response" || message.kind === "error") return JSON.stringify(body);
  const types = methodTypes(message.method);
  if (types === undefined) throw new Malformed("outbound method is not generated");
  if ((types[1] !== null) !== (message.kind === "request")) throw new Malformed("method direction mismatch");
  const params = projected(types[0], message.params);
  if (message.kind === "request") checkRequestId(message.id);
  return JSON.stringify({ ...body, params });
}
