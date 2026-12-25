// SPDX-License-Identifier: GPL-3.0-or-later
// The link to the guardian. Over it the shell says that the thread that serves its windows runs, that the main window is
// on the screen, which windows are open, and that the user ended it. At its start it asks which windows were open before,
// and it hears why core stays off. A timer of that thread sends the heartbeats, so they stop when the windows stop. They
// also stop while the main window has lost its page: the thread runs then, but the user can do nothing. The connection of
// this link is not made again: when it ends, nobody would look after the shell any more, and it ends too.
import {
  HEARTBEAT_INTERVAL_MS,
  IPC_FRAME_MALFORMED,
  IPC_TIMEOUT,
  READINESS_TIMEOUT_MS,
} from "../../../../ui/src/generated/protocol/constants.ts";
import { PROC_ENDED, SESSION_HEARTBEAT, SHELL_WINDOWS_BEFORE } from "../../../../ui/src/generated/protocol/methods.ts";
import type { ErrorObject, Hello, ProcEnded, ShellWindows } from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "./clock.ts";
import { Connection } from "./connection.ts";
import type { ConnectionEvent, Received, Sending } from "./connection.ts";
import type { Id } from "./envelope.ts";
import { errorObject } from "./errors.ts";
import type { EventName } from "./log.ts";
import { windowRefusal } from "./pins.ts";
import type { Refusal } from "./pins.ts";
import type { PipeOpen } from "./pipeOpen.ts";

/** What the guardian is called in errors, and the role that it states in its hello. */
const GUARDIAN = "guardian";
/** The role of core. */
const CORE = "core";
/** How long the shell looks for the pipe, as the other processes do. */
const CONNECT_LIMIT_MS = 10_000;
const CONNECT_RETRY_MS = 20;
/** How long the main window may need for a new page before its silence counts. The guardian grants no more. */
const PATIENCE_SEC = READINESS_TIMEOUT_MS / 1000;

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
  /** What to do when a message that waits for room is not sent, by the tickets. */
  readonly #waiting = new Map<number, (error: ErrorObject) => void>();
  /** The one request of the shell, while it has no answer. */
  #asked: { readonly id: Id; readonly answered: (windows: ShellWindows | ErrorObject) => void } | undefined;
  /** Why core stays off, once the guardian has said so, and who hears it. */
  #coreError: ErrorObject | undefined;
  #onCoreOff: (error: ErrorObject) => void = () => {};
  #isUp = false;
  #isEnding = false;
  /** The main window has no page, so no heartbeat is sent. */
  #isStanding = false;
  /** Sends a heartbeat, which can ask for patience and says why. Nothing before the link is up. */
  #beat: (busy?: { reason: string }) => void = () => {};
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
            const notSent = this.#waiting.get(event.ticket);
            this.#waiting.delete(event.ticket);
            if (event.error !== null) notSent?.(event.error);
          } else {
            this.#take(event.event);
          }
        };
        const connection = new Connection(opened.stream, hello, GUARDIAN, run, clock, take, enter);
        this.#connection = connection;
      };
      attempt();
    });
  }

  /**
   * Tells the guardian something, if there is one. What is told before the link is up goes out first once it is. `notSent`
   * is called if a message does not leave while the link is up.
   */
  tell(method: string, params: object, notSent?: () => void): void {
    if (this.#isEnding) return;
    if (!this.#isUp || this.#connection === undefined) {
      this.#untold?.push([method, params]);
      return;
    }
    this.#follow(this.#connection.notify(method, params), (error) => {
      this.#log("guardian.notSent", { method, error });
      notSent?.();
    });
  }

  /**
   * Asks which windows the shell before this one had open. Resolves to null without a guardian, and if it does not say,
   * which the log then has. When the link or the shell ends meanwhile it never resolves.
   */
  windowsBefore(): Promise<ShellWindows | null> {
    const connection = this.#connection;
    if (!this.#isUp || connection === undefined) return Promise.resolve(null);
    return new Promise((resolve) => {
      const answered = (answer: ShellWindows | ErrorObject) => {
        this.#asked = undefined;
        if ("windows" in answer) return resolve(answer);
        this.#log("guardian.notAnswered", { method: SHELL_WINDOWS_BEFORE, error: answer });
        resolve(null);
      };
      const { id, sending } = connection.request(SHELL_WINDOWS_BEFORE, {});
      this.#asked = { id, answered };
      this.#follow(sending, answered);
    });
  }

  /** `heard` is called with the reason when the guardian says that core stays off, and at once if it has said so already. */
  onCoreOff(heard: (error: ErrorObject) => void): void {
    this.#onCoreOff = heard;
    if (this.#coreError !== undefined) heard(this.#coreError);
  }

  /**
   * The main window has lost its page, or has one again. The shell sets no limit for the page to come back. It asks the
   * guardian for patience once and is silent until the page is there: so the user hears that the window does not respond,
   * and a page that never comes back ends this shell like any other one that hangs.
   */
  setStanding(isStanding: boolean): void {
    if (isStanding && !this.#isStanding && !this.#isEnding) this.#beat({ reason: "mainPageLost" });
    this.#isStanding = isStanding;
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
    this.#beat = (busy) => {
      seq += 1;
      const { qpc: sentQpc, qpcFrequency: ticks } = clock.now();
      const beat = { seq, sentQpc, ...(busy && { busy: { ...busy, untilQpc: sentQpc + ticks * PATIENCE_SEC } }) };
      // Without room for it the guardian takes nothing, and then a later one says as much.
      connection.notify(SESSION_HEARTBEAT, beat);
    };
    this.#beats = setInterval(() => {
      if (!this.#isStanding) this.#beat();
    }, HEARTBEAT_INTERVAL_MS);
  }

  /** Calls `notSent` once it is known that the message does not leave. */
  #follow(sending: Sending, notSent: (error: ErrorObject) => void): void {
    if (sending.kind === "waits") this.#waiting.set(sending.ticket, notSent);
    if (sending.kind === "refused") notSent(sending.error);
  }

  /**
   * The guardian asks nothing of a shell. What matters is the answer to the shell's own question, and why core stays off,
   * which is all that the guardian tells a shell by itself.
   */
  #take(event: Received): void {
    if (event.kind !== "message" || this.#isEnding) return;
    const { message } = event;
    if (message.kind === "notification") {
      if (message.method !== PROC_ENDED) return;
      const { role, error } = message.params as ProcEnded;
      if (role !== CORE || error === undefined) return;
      this.#coreError = error;
      this.#onCoreOff(error);
    } else if (message.kind !== "request" && message.id === this.#asked?.id) {
      this.#asked?.answered(message.kind === "response" ? (message.result as ShellWindows) : message.error.data);
    }
  }
}

/** There is no such pipe (Win32 2), or each of its instances is taken. */
function mayComeSoon({ code, params }: ErrorObject): boolean {
  return params.os_error === 2 || code === IPC_TIMEOUT;
}
