// SPDX-License-Identifier: GPL-3.0-or-later
// What an attempt to open the pipe of core, of the guardian or of audio's clock gives, from the answer of the Node-API
// module of crates/utai-pipe-node. The module opens the pipe with the checks of utai-ipc and hands the handle to the C
// runtime of the program; Node's own socket does the reading and writing. src/main/main.ts and the pipe tests wire it alike.
import type { Duplex } from "node:stream";
import type { ErrorObject } from "../../../../ui/src/generated/protocol/types.ts";

/** The pipes that the module opens. */
export type Pipe = "core" | "guardian" | "audio-clock";

/** The functions of the module, as pipeModule.ts checks them after loading it. */
export interface PipeModule {
  /** One attempt to open this pipe of the run, as JSON: `{"fd", "serverPid"}` or `{"error"}`. */
  connect(run: string, pipe: Pipe): string;
  /** This process's creation time, a FILETIME as a decimal string; "0" when it cannot be read. */
  processStartTime(): string;
}

/** A stream to the peer with the pid of the pipe's server, or the error with which the pipe could not be opened. */
export type PipeOpen = { readonly stream: Duplex; readonly serverPid: number } | { readonly error: ErrorObject };

/**
 * Turns the module's answer into a stream. `makeSocket` makes the socket of the descriptor; such a socket is connected at
 * once and emits no "connect", so it is emitted here on the next turn, by when the link has listened for it, unless the
 * socket has been destroyed by then. An answer of another shape is a fault of ours, and so is one that is no JSON or a
 * throw of `makeSocket`: the link to core runs this inside its guard, so each fails that link, and the windows stay
 * (link.ts); on the way to the guardian or to audio's clock each ends the shell. A descriptor that the module gave stays
 * open until the process ends when `makeSocket` throws, or when the answer that carries it has another shape: this code
 * may not close a file, and the module has no function for it.
 */
export function pipeOpen(answer: string, makeSocket: (fd: number) => Duplex): PipeOpen {
  const parsed = JSON.parse(answer) as unknown;
  if (isError(parsed)) return { error: parsed.error };
  if (!isOpened(parsed)) throw new Error("the pipe module gave an answer of another shape");
  const stream = makeSocket(parsed.fd);
  setImmediate(() => {
    if (!stream.destroyed) stream.emit("connect");
  });
  return { stream, serverPid: parsed.serverPid };
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null;
const isCount = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;

function isError(value: unknown): value is { error: ErrorObject } {
  if (!isObject(value) || !isObject(value.error)) return false;
  const { code, params, englishDetail } = value.error;
  return typeof code === "string" && isObject(params) && typeof englishDetail === "string";
}

function isOpened(value: unknown): value is { fd: number; serverPid: number } {
  return isObject(value) && isCount(value.fd) && isCount(value.serverPid);
}
