// SPDX-License-Identifier: GPL-3.0-or-later
// The shell's link to core: it connects, checks that the peer is core, hands over what core sends, and connects again
// when core is gone. It sends nothing itself: who hears that the link is up gets the sender (docs/dev/protocol.md,
// "Relays").
import {
  IPC_CONNECTION_FAILED,
  IPC_FRAME_MALFORMED,
  PROTOCOL_CAPABILITY_MISSING,
  PROTOCOL_VERSION_MISMATCH,
} from "../../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject, Hello, HelloResult } from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "./clock.ts";
import { Connection, CORE } from "./connection.ts";
import type { ConnectionEvent, CoreEvent, CoreSender, EndReason } from "./connection.ts";
import { errorObject } from "./errors.ts";
import type { PipeOpen } from "./pipeOpen.ts";

/** The pauses after failed attempts and lost connections; after these it is always the longest one. */
const PAUSES_MS = [100, 250, 500];
const LONGEST_PAUSE_MS = 1000;
/** The pause after a cause that the next attempt will meet again, such as another protocol version. */
const REFUSED_MS = 5000;
/** A connection that stayed up this long starts the pauses over. */
const STABLE_MS = 5000;
/** While the link is not up, the relay hears from it this often. */
const TICK_MS = 250;

/** `generation` counts the connections that came up, from 1. */
export type LinkEvent =
  /**
   * The sender may be used from now on. `peer` is what core says of itself, for the log, with the pid of the pipe's
   * server, which the handle gives, in place of the one that its hello claims; `attempts` counts the tries since the last
   * connection, with this one.
   */
  | {
      readonly kind: "up";
      readonly generation: number;
      readonly sender: CoreSender;
      readonly peer: object;
      readonly attempts: number;
    }
  | { readonly kind: "core"; readonly generation: number; readonly event: CoreEvent }
  /** What became of a message that had to wait; without an error it was sent after all. */
  | {
      readonly kind: "waited";
      readonly generation: number;
      readonly ticket: number;
      readonly error: ErrorObject | null;
    }
  /**
   * The connection ended by itself. `longestDelayMs` tells whether this thread stood still meanwhile: it is the greatest
   * lateness of a timer of 250 ms.
   */
  | {
      readonly kind: "down";
      readonly generation: number;
      readonly reason: EndReason["name"];
      readonly error: ErrorObject | null;
      readonly longestDelayMs: number;
    }
  /** An attempt failed; if `permanent`, the next one will meet the same cause. */
  | {
      readonly kind: "unreachable";
      readonly error: ErrorObject;
      readonly permanent: boolean;
      readonly attempts: number;
    }
  /** Time passes while the link is not up, so messages that wait for it may have waited long enough. */
  | { readonly kind: "tick" };

/** The connection that is up. All times are those of performance.now(). */
interface Up {
  readonly connection: Connection;
  readonly generation: number;
  readonly peer: HelloResult;
  readonly since: number;
  /** When the timer should run next. */
  due: number;
  longestDelay: number;
}

export class Link {
  readonly #open: () => PipeOpen;
  readonly #hello: Hello;
  readonly #run: string;
  readonly #clock: QpcClock;
  readonly #onEvent: (event: LinkEvent) => void;
  readonly #report: (stats: object) => void;

  #stopped = false;
  #attempts = 0;
  /** Failed attempts and lost connections since the link was last stable. */
  #failures = 0;
  #generation = 0;
  /** The connection of the last attempt, in whatever state it is. */
  #connection: Connection | undefined;
  #up: Up | undefined;
  /** Runs from the start to the stop: it gives the ticks, and while the link is up it measures how late it is. */
  #timer: NodeJS.Timeout | undefined;
  #pause: NodeJS.Timeout | undefined;

  /**
   * `open` makes one attempt to open the pipe of core: a new stream, as Connection takes it, with the pid of the pipe's
   * server, or the error with which the pipe could not be opened. An error is told as `unreachable` at once, from
   * `start()` or from the pause after which the attempt was made. `run` is the run that core must belong to. `report`
   * gets the fields of link.stats for each connection that came up, once, as soon as it is closed and before its end is
   * told.
   */
  constructor(
    open: () => PipeOpen,
    hello: Hello,
    run: string,
    clock: QpcClock,
    onEvent: (event: LinkEvent) => void,
    report: (stats: object) => void,
  ) {
    this.#open = open;
    this.#hello = hello;
    this.#run = run;
    this.#clock = clock;
    this.#onEvent = onEvent;
    this.#report = report;
  }

  /** Does nothing once the link has been stopped: a stop is for good. */
  start(): void {
    if (this.#stopped) return;
    this.#timer = setTimeout(() => this.#tick(), TICK_MS);
    this.#attempt();
  }

  /**
   * Stops the link for good; nothing is told afterwards. True if this has closed a connection that was up, whose counts
   * have then been reported.
   */
  stop(): boolean {
    this.#stopped = true;
    clearTimeout(this.#timer);
    clearTimeout(this.#pause);
    this.#connection?.close();
    return this.#reportClosed() !== undefined;
  }

  #tick(): void {
    // Set before the tick is told, so that a stop from its handler clears it. A chain and not an interval: after a
    // blocked thread Node plans either from the late run, but the made-up timers of the tests let an interval catch up.
    this.#timer = setTimeout(() => this.#tick(), TICK_MS);
    const up = this.#up;
    if (up === undefined) {
      this.#onEvent({ kind: "tick" });
      return;
    }
    const now = performance.now();
    up.longestDelay = Math.max(up.longestDelay, now - up.due);
    up.due = now + TICK_MS;
  }

  #attempt(): void {
    this.#attempts += 1;
    const opened = this.#open();
    if ("error" in opened) {
      // No connection: the error is told as the pipe's opener gave it, so that its cause decides the pause.
      this.#connection = undefined;
      this.#unreachable(opened.error);
      return;
    }
    const { stream, serverPid } = opened;
    // Once core has told the real frequency of the counter, our hello states that one too.
    const hello = { ...this.#hello, qpcFrequency: this.#clock.frequency };
    const connection = new Connection(stream, hello, this.#run, this.#clock, (event) =>
      this.#take(connection, serverPid, event),
    );
    this.#connection = connection;
  }

  #take(connection: Connection, serverPid: number, event: ConnectionEvent): void {
    switch (event.kind) {
      case "ready":
        this.#ready(connection, serverPid, event.peer);
        break;
      case "core":
      case "waited":
        // What is wrong with the messages of a peer that never came up is told by the end of the attempt.
        if (this.#up !== undefined) this.#onEvent({ ...event, generation: this.#up.generation });
        break;
      case "ended":
        this.#ended(event.reason);
        break;
    }
  }

  #ready(connection: Connection, serverPid: number, peer: HelloResult): void {
    const { role, instance, buildId, protocol } = peer;
    const generation = this.#generation + 1;
    const now = performance.now();
    this.#up = { connection, generation, peer, since: now, due: now + TICK_MS, longestDelay: 0 };
    if (role !== CORE) {
      // It has its counts too, under the number that the next connection gets.
      connection.close();
      this.#reportClosed();
      const detail = `the peer of the core pipe says that it is ${role}`;
      this.#unreachable(errorObject(IPC_FRAME_MALFORMED, { component: role }, detail));
      return;
    }
    // Shell A does not look at this number, so the peer is taken; a number that is no frequency leaves the assumed one.
    if (peer.qpcFrequency > 0) this.#clock.frequency = peer.qpcFrequency;
    const attempts = this.#attempts;
    this.#attempts = 0;
    this.#generation = generation;
    // As in shell A, the log names the process that serves the pipe; the hello's pid is not compared with it and stays
    // the peer's pid of link.stats.
    const said = { role, instance, buildId, protocol, pid: serverPid };
    this.#onEvent({ kind: "up", generation, sender: connection, peer: said, attempts });
  }

  #ended({ name: reason, error }: EndReason): void {
    const now = performance.now();
    const up = this.#reportClosed();
    if (up === undefined) {
      this.#unreachable(error);
      return;
    }
    if (now - up.since >= STABLE_MS) this.#failures = 0;
    // After a blocked loop the end can come before the timer, which is then late already.
    const longestDelayMs = Math.floor(Math.max(up.longestDelay, now - up.due));
    this.#retry({ kind: "down", generation: up.generation, reason, error, longestDelayMs }, false);
  }

  /** Reports the counts of the connection that was up and has been closed; undefined if none was up. */
  #reportClosed(): Up | undefined {
    const up = this.#up;
    if (up === undefined) return undefined;
    this.#up = undefined;
    const { connection, generation, peer } = up;
    this.#report({ ...connection.report(), peer: peer.role, peerPid: peer.pid, generation });
    return up;
  }

  #unreachable(error: ErrorObject): void {
    const permanent = isPermanent(error);
    this.#retry({ kind: "unreachable", error, permanent, attempts: this.#attempts }, permanent);
  }

  /** Tells what has happened and tries again after a pause. */
  #retry(event: LinkEvent, permanent: boolean): void {
    // Whoever got the report may have stopped the link.
    if (this.#stopped) return;
    const pause = permanent ? REFUSED_MS : (PAUSES_MS[this.#failures] ?? LONGEST_PAUSE_MS);
    this.#failures += 1;
    // Set before the event is told, so that a stop from its handler finds it.
    this.#pause = setTimeout(() => this.#attempt(), pause);
    this.#onEvent(event);
  }
}

/**
 * A cause that the next attempt will meet again: another protocol version or a missing capability, a peer that says it is
 * not core or belongs to another run, a malformed handshake or run id, or a pipe that this user may not open or that
 * utai-ipc refuses for its owner or its integrity label (Win32 5). A busy pipe (`IPC_TIMEOUT`) and a missing one are not.
 */
function isPermanent({ code, params }: ErrorObject): boolean {
  switch (code) {
    case PROTOCOL_VERSION_MISMATCH:
    case PROTOCOL_CAPABILITY_MISSING:
    case IPC_FRAME_MALFORMED:
      return true;
    case IPC_CONNECTION_FAILED:
      return params.os_error === 5;
    default:
      return false;
  }
}
