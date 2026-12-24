// SPDX-License-Identifier: GPL-3.0-or-later
// The clock records on their way from audio to the windows (ADR-0003 item 7b). The relay takes them from audio's pipe
// and sends each one on, and the newest one again 20 times a second while the connection stands. So a new page soon has
// a record, and a page hears nothing more when audio has ended. Like the thread of shell A (shell/tauri/src/clock.rs) it
// tries again and again until audio serves the pipe, with one line in the log for each cause.
import type { Duplex } from "node:stream";
import { RECORD_BYTES } from "../../../../ui/src/generated/protocol/clock.ts";
import { CLOCK_REPEAT_HZ, IPC_FRAME_MALFORMED, IPC_PEER_GONE } from "../../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject } from "../../../../ui/src/generated/protocol/types.ts";
import { errorObject } from "./errors.ts";
import { Decoder } from "./framing.ts";
import type { Frame } from "./framing.ts";
import { isPermanent, pauseMs, STABLE_MS } from "./link.ts";
import type { EventName } from "./log.ts";
import type { PipeOpen } from "./pipeOpen.ts";

/** What audio is called in errors. */
const AUDIO = "audio";

export class ClockRelay {
  readonly #open: () => PipeOpen;
  readonly #send: (record: ArrayBuffer) => void;
  readonly #log: (event: EventName, fields: object) => void;
  /** The connection that counts. After stop() there is none, and what an earlier one still tells is passed over. */
  #stream: Duplex | undefined;
  #pause: NodeJS.Timeout | undefined;
  #repeat: NodeJS.Timeout | undefined;
  /** Since the last connection that brought a record. */
  #attempts = 0;
  /** Failed attempts and lost connections since a connection last stayed up. */
  #failures = 0;
  /**
   * The causes that the log has since the last connection that brought a record, by code and system number: the relay
   * tries every second, and must neither fill the log nor remember more and more.
   */
  readonly #reported = new Set<string>();

  /**
   * `open` makes one attempt to open the pipe. `send` gets an ArrayBuffer of its own for each record; the repeats have the
   * same one again. What the two throw is a fault of the shell.
   */
  constructor(
    open: () => PipeOpen,
    send: (record: ArrayBuffer) => void,
    log: (event: EventName, fields: object) => void,
  ) {
    this.#open = open;
    this.#send = send;
    this.#log = log;
  }

  start(): void {
    this.#attempt();
  }

  /** Ends the relay for good. Nothing is told or sent afterwards. */
  stop(): void {
    const stream = this.#stream;
    this.#stream = undefined;
    clearTimeout(this.#pause);
    clearInterval(this.#repeat);
    stream?.destroy();
  }

  #attempt(): void {
    this.#attempts += 1;
    const opened = this.#open();
    if ("error" in opened) this.#failed(opened.error);
    else this.#listen(opened.stream, opened.serverPid);
  }

  /**
   * Takes the records of a connection. It counts from its first good record on: another client may have the only place on
   * the pipe, and audio may have nothing to say yet. The shell never writes: audio drops a client that does.
   */
  #listen(stream: Duplex, serverPid: number): void {
    this.#stream = stream;
    const decoder = new Decoder(RECORD_BYTES);
    let newest: ArrayBuffer;
    let [records, frameErrors, since] = [0, 0, 0];
    let end = errorObject(IPC_PEER_GONE, { component: AUDIO }, "the pipe ended without a clock record");
    stream.on("data", (chunk: Buffer) => {
      for (const frame of decoder.feed(chunk)) {
        if (frame.kind === "clock") {
          newest = copyOf(frame.body);
          this.#send(newest);
          records += 1;
          if (records === 1) {
            since = performance.now();
            this.#repeat = setInterval(() => this.#send(newest), 1000 / CLOCK_REPEAT_HZ);
            this.#log("clock.connected", { attempts: this.#attempts, serverPid });
          }
          continue;
        }
        frameErrors += 1;
        const cause = fault(frame);
        if (records === 0) this.#report(cause);
        if (frame.kind === "error" && frame.fatal) {
          end = cause;
          stream.destroy();
        }
      }
    });
    stream.on("end", () => stream.destroy());
    // The message of such an error can have the path of the pipe in it, so only its code is used.
    stream.on("error", ({ code = "unknown error" }: NodeJS.ErrnoException) => {
      end = errorObject(IPC_PEER_GONE, { component: AUDIO }, `stream read failed: ${code}`);
    });
    stream.on("close", () => {
      if (this.#stream !== stream) return;
      this.#stream = undefined;
      clearInterval(this.#repeat);
      if (records === 0) return this.#failed(end);
      this.#log("clock.lost", { records, frameErrors });
      this.#attempts = 0;
      this.#reported.clear();
      if (performance.now() - since >= STABLE_MS) this.#failures = 0;
      this.#retry(false);
    });
  }

  #failed(error: ErrorObject): void {
    this.#report(error);
    this.#retry(isPermanent(error));
  }

  #retry(permanent: boolean): void {
    this.#pause = setTimeout(() => this.#attempt(), pauseMs(this.#failures, permanent));
    this.#failures += 1;
  }

  #report(cause: ErrorObject): void {
    const key = `${cause.code} ${String(cause.params.os_error)}`;
    if (this.#reported.has(key)) return;
    this.#reported.add(key);
    this.#log("clock.unreachable", { cause });
  }
}

/** The record in a buffer of its own: a Buffer is a view of a larger one, and a page would get it as such a view. */
function copyOf(body: Buffer): ArrayBuffer {
  const record = new ArrayBuffer(RECORD_BYTES);
  new Uint8Array(record).set(body);
  return record;
}

/** What is wrong with a frame that brings no record. */
function fault(frame: Frame): ErrorObject {
  if (frame.kind !== "error") {
    return errorObject(IPC_FRAME_MALFORMED, { component: AUDIO }, "a JSON message on the clock pipe");
  }
  const { code, bytes, detail } = frame;
  if (code === IPC_FRAME_MALFORMED) return errorObject(code, { component: AUDIO }, detail);
  return errorObject(code, { size_bytes: bytes, limit_bytes: RECORD_BYTES }, detail);
}
