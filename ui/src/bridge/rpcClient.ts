// SPDX-License-Identifier: GPL-3.0-or-later
// The window's end of the JSON-RPC 2.0 hop to the shell's main process (ADR-0015 item 7), shared by both shells. A
// shell adapter only moves whole messages (ShellPort); ids, validation, the size limit, time limits and error codes
// live here. Every request ends: with a result, with a coded error, or with IPC_TIMEOUT.
import {
  HEARTBEAT_TIMEOUT_MS,
  IPC_FRAME_MALFORMED,
  IPC_MESSAGE_TOO_LARGE,
  IPC_METHOD_NOT_FOUND,
  IPC_PEER_GONE,
  IPC_TIMEOUT,
  MAX_MESSAGE_BYTES,
  METHOD_NOT_FOUND,
} from "../generated/protocol/constants.ts";
import { METHOD_TYPES, SESSION_PROTOCOL_ERROR } from "../generated/protocol/methods.ts";
import type { NotificationMethod, ParamsOf, RequestMethod, ResultOf } from "../generated/protocol/methods.ts";
import { project, WireError } from "../generated/protocol/runtime.ts";
import type { ErrorObject } from "../generated/protocol/types.ts";

/** What a shell adapter provides. */
export interface ShellPort {
  /**
   * Hands one message to the shell's main process. Messages arrive in call order, once. Rejects if undelivered. A
   * message that has not left the window when the signal aborts is not sent any more.
   */
  send(message: string, signal?: AbortSignal): Promise<void>;
  /** Sets the receiver of the messages from the shell; called once, before the first send. */
  receive(deliver: (message: string) => void): void;
}

/** A failed request. The text for the user comes from the message catalogue, by the error's code. */
export class ShellError extends Error {
  readonly error: ErrorObject;

  constructor(error: ErrorObject, options?: ErrorOptions) {
    super(`${error.code}: ${error.englishDetail}`, options);
    this.name = "ShellError";
    this.error = error;
  }
}

export interface RpcClientOptions {
  /** Told about every message that is dropped. */
  readonly report: (error: ErrorObject) => void;
  /** The time limit of requests that set none: after this time the watchdog treats a silent process as hung. */
  readonly timeoutMs?: number;
  readonly firstId?: number;
}

interface Pending {
  readonly method: RequestMethod;
  readonly resolve: (result: never) => void;
  readonly reject: (error: ShellError) => void;
  readonly timer: ReturnType<typeof setTimeout>;
}

/** setTimeout fires at once for a longer delay. */
const LONGEST_TIMEOUT_MS = 2 ** 31 - 1;

/** What the two ends of the hop are called in errors. */
const PEER = "shell";
const LOCAL = "ui";
/** The component is the end that the bad data came from. */
const malformed = (detail: string, component = PEER): ErrorObject => ({
  code: IPC_FRAME_MALFORMED,
  params: { component },
  englishDetail: detail,
});
const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const isMethod = (name: unknown): name is keyof typeof METHOD_TYPES =>
  typeof name === "string" && Object.hasOwn(METHOD_TYPES, name);
const utf8 = new TextEncoder();

/** Validates a value against a protocol type; a violation becomes a coded error that names where it happened. */
function checked(type: string, value: unknown, where: string, component = PEER): unknown {
  try {
    return project(type, value);
  } catch (error) {
    if (!(error instanceof WireError)) throw error;
    const detail = `${where}: ${error.message.slice(IPC_FRAME_MALFORMED.length + 2)}`;
    throw new ShellError(malformed(detail, component), { cause: error });
  }
}

/** A random start, so that a late answer to a page that was reloaded cannot match a request of the new page. */
const randomId = () => {
  const [high = 0, low = 0] = crypto.getRandomValues(new Uint32Array(2));
  return (high >>> 12) * 2 ** 32 + low;
};

export class RpcClient {
  readonly #port: ShellPort;
  readonly #report: (error: ErrorObject) => void;
  readonly #timeoutMs: number;
  readonly #firstId: number;
  #nextId: number;
  readonly #pending = new Map<number, Pending>();
  readonly #listeners = new Map<string, Set<(params: never) => void>>();
  readonly #unknown = new Set<string>();

  constructor(port: ShellPort, options: RpcClientOptions) {
    this.#port = port;
    this.#report = options.report;
    this.#timeoutMs = options.timeoutMs ?? HEARTBEAT_TIMEOUT_MS;
    this.#firstId = options.firstId ?? randomId();
    this.#nextId = this.#firstId;
    port.receive((message) => this.#deliver(message));
  }

  request<M extends RequestMethod>(
    method: M,
    params: ParamsOf<M>,
    options: { timeoutMs?: number } = {},
  ): Promise<ResultOf<M>> {
    return new Promise((resolve, reject) => {
      const timeoutMs = options.timeoutMs ?? this.#timeoutMs;
      if (!(timeoutMs > 0 && timeoutMs <= LONGEST_TIMEOUT_MS)) throw new RangeError(`invalid time limit ${timeoutMs}`);
      const id = this.#nextId;
      const message = this.#encode({ id, method, params: checked(METHOD_TYPES[method][0], params, method, LOCAL) });
      this.#nextId++;
      const withdrawal = new AbortController();
      const timer = setTimeout(() => {
        // The caller is told that the request failed, so it should not be carried out later if that can be helped.
        withdrawal.abort();
        this.#settle(id)?.reject(
          new ShellError({
            code: IPC_TIMEOUT,
            params: { component: PEER, timeout_ms: timeoutMs },
            englishDetail: `no answer to ${method} within ${timeoutMs} ms`,
          }),
        );
      }, timeoutMs);
      this.#pending.set(id, { method, resolve, reject, timer });
      this.#port
        .send(message, withdrawal.signal)
        .catch((error: unknown) => this.#settle(id)?.reject(undelivered(method, error)));
    });
  }

  /** Sends a notification. Nothing answers it, so a failure goes to the report. */
  notify<M extends NotificationMethod>(method: M, params: ParamsOf<M>): void {
    const message = this.#encode({ method, params: checked(METHOD_TYPES[method][0], params, method, LOCAL) });
    this.#port.send(message).catch((error: unknown) => this.#report(undelivered(method, error).error));
  }

  onNotification<N extends NotificationMethod>(name: N, cb: (params: ParamsOf<N>) => void): () => void {
    const listeners = this.#listeners.get(name) ?? new Set();
    this.#listeners.set(name, listeners);
    const listener = (params: ParamsOf<N>) => cb(params);
    listeners.add(listener);
    return () => listeners.delete(listener);
  }

  #settle(id: number): Pending | undefined {
    const pending = this.#pending.get(id);
    this.#pending.delete(id);
    if (pending !== undefined) clearTimeout(pending.timer);
    return pending;
  }

  #encode(body: object): string {
    const message = JSON.stringify({ jsonrpc: "2.0", ...body });
    const size = utf8.encode(message).length;
    if (size > MAX_MESSAGE_BYTES) throw new ShellError(tooLarge(size));
    return message;
  }

  #deliver(message: string): void {
    try {
      const size = utf8.encode(message).length;
      if (size > MAX_MESSAGE_BYTES) throw new ShellError(tooLarge(size));
      let body: unknown;
      try {
        body = JSON.parse(message);
      } catch (error) {
        throw new ShellError(malformed("a message from the shell is not JSON"), { cause: error });
      }
      if (!isRecord(body) || body.jsonrpc !== "2.0") throw new ShellError(malformed("not a JSON-RPC 2.0 object"));
      if (Object.hasOwn(body, "method")) this.#called(body);
      else this.#answered(body);
    } catch (error) {
      if (!(error instanceof ShellError)) throw error;
      this.#report(error.error);
    }
  }

  #called(body: Record<string, unknown>): void {
    const { id, method } = body;
    if (id !== undefined) {
      // A window serves no requests. The answer spares the shell the wait for its time limit.
      const data = {
        code: IPC_METHOD_NOT_FOUND,
        params: { component: LOCAL, method: String(method) },
        englishDetail: `unknown request method ${String(method)}`,
      };
      const answer = { id, error: { code: METHOD_NOT_FOUND, message: data.englishDetail, data } };
      this.#port.send(this.#encode(answer)).catch(() => {});
      throw new ShellError(data);
    }
    if (!isMethod(method) || METHOD_TYPES[method][1] !== null) {
      // A newer peer may send notifications that this version does not know; each is reported once.
      if (this.#unknown.has(String(method))) return;
      this.#unknown.add(String(method));
      throw new ShellError(malformed(`unknown notification ${String(method)}`));
    }
    const params = checked(METHOD_TYPES[method][0], body.params ?? {}, method) as never;
    // The shell could not read one of our messages, so no answer will name it.
    if (method === SESSION_PROTOCOL_ERROR) this.#report((params as ParamsOf<typeof method>).error);
    for (const listener of [...(this.#listeners.get(method) ?? [])]) {
      try {
        listener(params);
      } catch (error) {
        // One broken listener must not keep the others from the message; the error still surfaces as uncaught.
        queueMicrotask(() => {
          throw error;
        });
      }
    }
  }

  #answered(body: Record<string, unknown>): void {
    const { id, error: failure } = body;
    if (id === null && isRecord(failure)) {
      // The shell could not read one of our messages far enough to find its id.
      throw new ShellError(checked("ErrorObject", failure.data, "an error without an id") as ErrorObject);
    }
    if (typeof id !== "number" || !Number.isInteger(id) || id < this.#firstId || id >= this.#nextId) {
      throw new ShellError(malformed("an answer to no request of this window"));
    }
    const pending = this.#settle(id);
    // The request has already ended, usually by its time limit.
    if (pending === undefined) return;
    try {
      if (Object.hasOwn(body, "result") === Object.hasOwn(body, "error")) {
        throw new ShellError(malformed(`${pending.method}: an answer needs either a result or an error`));
      }
      if (isRecord(failure)) {
        pending.reject(new ShellError(checked("ErrorObject", failure.data, pending.method) as ErrorObject));
      } else {
        pending.resolve(checked(METHOD_TYPES[pending.method][1] ?? "", body.result, pending.method) as never);
      }
    } catch (error) {
      if (!(error instanceof ShellError)) throw error;
      pending.reject(error);
      throw error;
    }
  }
}

const tooLarge = (size: number): ErrorObject => ({
  code: IPC_MESSAGE_TOO_LARGE,
  params: { size_bytes: size, limit_bytes: MAX_MESSAGE_BYTES },
  englishDetail: `a message of ${size} bytes exceeds the limit of ${MAX_MESSAGE_BYTES}`,
});

const undelivered = (method: string, cause: unknown) =>
  new ShellError(
    { code: IPC_PEER_GONE, params: { component: PEER }, englishDetail: `${method} did not reach the shell: ${String(cause)}` },
    { cause },
  );
