// SPDX-License-Identifier: GPL-3.0-or-later
// The link to the guardian. Over it the shell says that the thread that serves its windows runs, that the main window is
// on the screen, and that the user ended it. A timer of that thread sends the heartbeats, so they stop when the windows
// stop. The connection of this link is not made again: when it ends, nobody would look after the shell any more, and it
// ends too.
import {
  HEARTBEAT_INTERVAL_MS,
  IPC_FRAME_MALFORMED,
  IPC_TIMEOUT,
} from "../../../../ui/src/generated/protocol/constants.ts";
import { SESSION_HEARTBEAT } from "../../../../ui/src/generated/protocol/methods.ts";
import type { ErrorObject, Hello } from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "./clock.ts";
import { Connection } from "./connection.ts";
import type { ConnectionEvent } from "./connection.ts";
import { errorObject } from "./errors.ts";
import type { EventName } from "./log.ts";
import { windowRefusal } from "./pins.ts";
import type { Refusal } from "./pins.ts";
import type { PipeOpen } from "./pipeOpen.ts";

/** What the guardian is called in errors, and the role that it states in its hello. */
const GUARDIAN = "guardian";
/** How long the shell looks for the pipe, as the other processes do. */
const CONNECT_LIMIT_MS = 10_000;
const CONNECT_RETRY_MS = 20;

/** What the link needs to reach the guardian. */
export interface Way {
  /** One attempt to open the guardian's pipe of this run. */
  readonly open: () => PipeOpen;
  readonly hello: Hello;
  readonly run: string;
  readonly clock: QpcClock;
}

export class GuardianLink {
  readonly #log: (event: EventName, fields: object) => void;
  readonly #lost: () => void;
  #connection: Connection | undefined;
  /** What was told before the link was up, in its order; undefined when there is nobody to tell. */
  #untold: [method: string, params: object][] | undefined = [];
  /** The methods of the messages that wait for room, by their tickets. */
  readonly #waiting = new Map<number, string>();
  #isUp = false;
  #isEnding = false;
  #retry: NodeJS.Timeout | undefined;
  #beats: NodeJS.Timeout | undefined;

  /** `lost` is called when the link ended by itself after it was up. */
  constructor(log: (event: EventName, fields: object) => void, lost: () => void) {
    this.#log = log;
    this.#lost = lost;
  }

  /**
   * Connects to the guardian that started this process, and beats from then on; a shell that was started by hand has none,
   * and no way to it. Resolves to null once the guardian has answered, or to the reason why the shell cannot go on. When
   * the shell ends meanwhile it never resolves.
   */
  connect(way: Way | null): Promise<Refusal | null> {
    if (way === null) {
      this.#untold = undefined;
      return Promise.resolve(null);
    }
    const { open, hello, run, clock } = way;
    const until = performance.now() + CONNECT_LIMIT_MS;
    return new Promise((resolve) => {
      const failed = ({ code, englishDetail }: ErrorObject) =>
        resolve(windowRefusal(`the link to the guardian: ${code}: ${englishDetail}`));
      const attempt = () => {
        const opened = open();
        if ("error" in opened) {
          if (!mayComeSoon(opened.error) || performance.now() >= until) return failed(opened.error);
          this.#retry = setTimeout(attempt, CONNECT_RETRY_MS);
          return;
        }
        // Without a guard: a fault in this code is one of the shell, and ends it.
        const enter = (step: () => void) => step();
        const take = (event: ConnectionEvent) => {
          if (event.kind === "ready") {
            const { role, qpcFrequency } = event.peer;
            if (role !== GUARDIAN) {
              connection.close();
              const detail = "the pipe leads to another process";
              return failed(errorObject(IPC_FRAME_MALFORMED, { component: GUARDIAN }, detail));
            }
            this.#up(connection, clock, qpcFrequency);
            resolve(null);
          } else if (event.kind === "ended") {
            clearInterval(this.#beats);
            if (this.#isUp) this.#lost();
            else failed(event.reason.error);
          } else if (event.kind === "waited") {
            const method = this.#waiting.get(event.ticket);
            this.#waiting.delete(event.ticket);
            if (method !== undefined && event.error !== null) this.#notSent(method, event.error);
          }
          // The guardian asks nothing of a shell, so what it sends is not looked at.
        };
        const connection = new Connection(opened.stream, hello, GUARDIAN, run, clock, take, enter);
        this.#connection = connection;
      };
      attempt();
    });
  }

  /** Tells the guardian something, if there is one. What is told before the link is up goes out first once it is. */
  tell(method: string, params: object): void {
    if (this.#isEnding) return;
    if (!this.#isUp || this.#connection === undefined) {
      this.#untold?.push([method, params]);
      return;
    }
    const sending = this.#connection.notify(method, params);
    if (sending.kind === "waits") this.#waiting.set(sending.ticket, method);
    if (sending.kind === "refused") this.#notSent(method, sending.error);
  }

  /** Closes the link once all that was told has left, and calls `closed`, at once if there is no link. */
  end(closed: () => void): void {
    this.#isEnding = true;
    clearTimeout(this.#retry);
    clearInterval(this.#beats);
    if (this.#connection === undefined) closed();
    else this.#connection.drain(closed);
  }

  #up(connection: Connection, clock: QpcClock, qpcFrequency: number): void {
    // A number that is no frequency leaves the assumed one, as for core.
    if (qpcFrequency > 0) clock.frequency = qpcFrequency;
    this.#isUp = true;
    for (const [method, params] of this.#untold ?? []) this.tell(method, params);
    let seq = 0;
    this.#beats = setInterval(() => {
      seq += 1;
      // Without room for it the guardian takes nothing, and then a later one says as much.
      connection.notify(SESSION_HEARTBEAT, { seq, sentQpc: clock.now().qpc });
    }, HEARTBEAT_INTERVAL_MS);
  }

  #notSent(method: string, error: ErrorObject): void {
    this.#log("guardian.notSent", { method, error });
  }
}

/** There is no such pipe (Win32 2), or each of its instances is taken. */
function mayComeSoon({ code, params }: ErrorObject): boolean {
  return params.os_error === 2 || code === IPC_TIMEOUT;
}
