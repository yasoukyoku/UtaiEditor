// SPDX-License-Identifier: GPL-3.0-or-later
// The shell's link to core: it connects, checks that the peer is core, hands over what core sends, and connects again
// when core is gone. It sends nothing itself: who hears that the link is up gets the sender (docs/dev/protocol.md,
// "Relays"). An error of its own code stops it for good and is told as `failed`, as shell A's link thread ends on a
// panic; the windows stay.
import type { Duplex } from "node:stream";
import {
  IPC_CONNECTION_FAILED,
  IPC_FRAME_MALFORMED,
  IPC_PEER_GONE,
  PROTOCOL_CAPABILITY_MISSING,
  PROTOCOL_VERSION_MISMATCH,
} from "../../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject, Hello, HelloResult } from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "./clock.ts";
import { Connection } from "./connection.ts";
import type { ConnectionEvent, CoreSender, EndReason, Received, Sending } from "./connection.ts";
import { errorObject } from "./errors.ts";
import { panicFields } from "./log.ts";
import type { PipeOpen } from "./pipeOpen.ts";

/** What core is called in errors and log lines, and the role that it states in its hello. */
const CORE = "core";

/** What a message for core is told once the link has failed, in shell A's words. */
export const LINK_FAILED_NOT_SENT = "not sent: the shell's link to core failed";

/** The pauses after failed attempts and lost connections; after these it is always the longest one. */
const PAUSES_MS = [100, 250, 500];
const LONGEST_PAUSE_MS = 1000;
/** The pause after a cause that the next attempt will meet again, such as another protocol version. */
const REFUSED_MS = 5000;
/** A connection that stayed up this long starts the pauses over. */
export const STABLE_MS = 5000;
/** The pause before the next attempt after so many failed attempts and lost connections before this one. */
export const pauseMs = (failures: number, permanent: boolean): number =>
  permanent ? REFUSED_MS : (PAUSES_MS[failures] ?? LONGEST_PAUSE_MS);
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
  | { readonly kind: "core"; readonly generation: number; readonly event: Received }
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
  | { readonly kind: "tick" }
  /**
   * The link's own code threw, so the link has stopped for good: the last event, told once, on a later turn than the
   * fault. `message` and `location` are what shell.panic would say of it.
   */
  | { readonly kind: "failed"; readonly message: string; readonly location: string | null };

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
  /** The relay's handler and the log, each called through #outside. */
  readonly #onEvent: (event: LinkEvent) => void;
  readonly #report: (stats: object) => void;
  /**
   * What those two threw, which is no fault of the link: each object, and the last value that is none. A mark on the
   * object itself would change it, and a frozen one cannot take it.
   */
  readonly #thrownObjects = new WeakSet<object>();
  #thrownValue: { readonly value: unknown } | undefined;

  #stopped = false;
  /** Set by a fault of the link's own code. The fault stops the link but, unlike stop(), still tells it. */
  #failed = false;
  /** The turn that tells `failed`, until it has run. */
  #failure: NodeJS.Immediate | undefined;
  #attempts = 0;
  /** Failed attempts and lost connections since the link was last stable. */
  #failures = 0;
  #generation = 0;
  /** The stream of an attempt, from the open until a connection holds it. */
  #opening: Duplex | undefined;
  /** The connection of the last attempt, in whatever state it is. */
  #connection: Connection | undefined;
  #up: Up | undefined;
  /** Runs from the start to the stop: it gives the ticks, and while the link is up it measures how late it is. */
  #timer: NodeJS.Timeout | undefined;
  #pause: NodeJS.Timeout | undefined;
  /** How a connection enters its own code from outside: its stream's events, its write callbacks and its timers. */
  readonly #enter = (run: () => void): void => this.#guard(run, undefined);

  /**
   * `open` makes one attempt to open the pipe of core: a new stream, as Connection takes it, with the pid of the pipe's
   * server, or the error with which the pipe could not be opened. An error is told as `unreachable` at once, from
   * `start()` or from the pause after which the attempt was made; what `open` throws is a fault of the link, as anything
   * else that the link's own code throws. `run` is the run that core must belong to. `report` gets the fields of
   * link.stats for each connection that came up, once, as soon as it is closed and before its end is told. What
   * `onEvent` and `report` throw is no fault of the link: it goes on unchanged to whoever called into the link.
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
    this.#onEvent = (event) => this.#outside(() => onEvent(event));
    this.#report = (stats) => this.#outside(() => report(stats));
  }

  /** Does nothing once the link has been stopped or has failed: either is for good. */
  start(): void {
    this.#guard(() => {
      if (this.#stopped || this.#failed) return;
      this.#timer = this.#after(TICK_MS, () => this.#tick());
      this.#attempt();
    }, undefined);
  }

  /**
   * Stops the link for good; nothing is told afterwards, also not a failure that waits for its turn. True if this has
   * closed a connection that was up, whose counts have then been reported. It runs outside the guard: the shell calls it
   * only as it ends, and src/plain/finish.ts runs the next step of the end whatever this throws.
   */
  stop(): boolean {
    this.#stopped = true;
    clearTimeout(this.#timer);
    clearTimeout(this.#pause);
    clearImmediate(this.#failure);
    this.#connection?.close();
    return this.#reportClosed() !== undefined;
  }

  #tick(): void {
    // Set before the tick is told, so that a stop from its handler clears it. A chain and not an interval: after a
    // blocked thread Node plans either from the late run, but the made-up timers of the tests let an interval catch up.
    this.#timer = this.#after(TICK_MS, () => this.#tick());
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
    // Until a connection holds the stream, a fault closes it from here.
    this.#opening = stream;
    // Once core has told the real frequency of the counter, our hello states that one too.
    const hello = { ...this.#hello, qpcFrequency: this.#clock.frequency };
    const connection = new Connection(
      stream,
      hello,
      CORE,
      this.#run,
      this.#clock,
      (event) => this.#take(connection, serverPid, event),
      this.#enter,
    );
    this.#connection = connection;
    this.#opening = undefined;
  }

  #take(connection: Connection, serverPid: number, event: ConnectionEvent): void {
    switch (event.kind) {
      case "ready":
        this.#ready(connection, serverPid, event.peer);
        break;
      case "received":
        // What is wrong with the messages of a peer that never came up is told by the end of the attempt.
        if (this.#up) this.#onEvent({ kind: "core", generation: this.#up.generation, event: event.event });
        break;
      case "waited":
        if (this.#up) this.#onEvent({ ...event, generation: this.#up.generation });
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
    this.#onEvent({ kind: "up", generation, sender: this.#sender(connection), peer: said, attempts });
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
    this.#report(stats(up));
    return up;
  }

  #unreachable(error: ErrorObject): void {
    const permanent = isPermanent(error);
    this.#retry({ kind: "unreachable", error, permanent, attempts: this.#attempts }, permanent);
  }

  /** Tells what has happened and tries again after a pause. */
  #retry(event: LinkEvent, permanent: boolean): void {
    // Whoever got the report may have stopped the link.
    if (this.#stopped || this.#failed) return;
    const pause = pauseMs(this.#failures, permanent);
    this.#failures += 1;
    // Set before the event is told, so that a stop from its handler finds it.
    this.#pause = this.#after(pause, () => this.#attempt());
    this.#onEvent(event);
  }

  /** A timer of the link, whose run is an entry into its code. */
  #after(ms: number, run: () => void): NodeJS.Timeout {
    return setTimeout(() => this.#guard(run, undefined), ms);
  }

  /**
   * What the relay sends with. Each call is an entry into the link's code of its own, also when it comes from the
   * relay's handler while another entry runs: a fault in it fails the link, and the call is refused. Once the link has
   * failed, every call is refused at once; a request still takes its id from the connection's count.
   */
  #sender(connection: Connection): CoreSender {
    return {
      request: (method, params) => {
        const id = connection.takeId();
        return { id, sending: this.#send(() => connection.requestAs(id, method, params)) };
      },
      notify: (method, params) => this.#send(() => connection.notify(method, params)),
      refuse: (id, error) => this.#send(() => connection.refuse(id, error)),
    };
  }

  #send(send: () => Sending): Sending {
    return this.#failed ? failedSending() : this.#guard(send, failedSending());
  }

  /**
   * Runs an entry into the link's own code. What that code throws fails the link, unless the link has stopped or failed
   * before, and the entry gives `otherwise`. What the relay's handler or the log threw is looked for first and goes on
   * unchanged, from every guard on the way and also once the link has failed: it is a fault of the shell, which ends it.
   */
  #guard<T>(run: () => T, otherwise: T): T {
    try {
      return run();
    } catch (thrown) {
      if (this.#isOutside(thrown)) throw thrown;
      if (!this.#stopped && !this.#failed) this.#fail(thrown);
      return otherwise;
    }
  }

  /**
   * A fault of the link's own code. The link stops for good without waiting for anything: no further attempt, no timer,
   * the stream of the attempt closed. A connection that was up is reported, as on any close; `failed` is told on a later
   * turn, so that the relay is never entered again in the middle of the call that failed. What a step here throws is a
   * further fault, which adds nothing.
   */
  #fail(thrown: unknown): void {
    this.#failed = true;
    clearTimeout(this.#timer);
    clearTimeout(this.#pause);
    const opening = this.#opening;
    const connection = this.#connection;
    const up = this.#up;
    this.#opening = undefined;
    this.#connection = undefined;
    this.#up = undefined;
    const fields = this.#despite(() => panicFields(thrown), panicFields(undefined));
    this.#despite(() => opening?.destroy(), undefined);
    this.#despite(() => connection?.close(), undefined);
    const counts = up === undefined ? undefined : this.#despite(() => stats(up), undefined);
    this.#failure = setImmediate(() =>
      this.#guard(() => {
        this.#failure = undefined;
        this.#onEvent({ kind: "failed", ...fields });
      }, undefined),
    );
    if (counts !== undefined) this.#report(counts);
  }

  /** A step on the way out of a fault. What it throws is passed over, but for what the relay or the log threw. */
  #despite<T>(step: () => T, otherwise: T): T {
    try {
      return step();
    } catch (thrown) {
      if (this.#isOutside(thrown)) throw thrown;
      return otherwise;
    }
  }

  /** Calls the relay's handler or the log, and keeps what it throws, so that every guard lets it through. */
  #outside(call: () => void): void {
    try {
      call();
    } catch (thrown) {
      if (isReference(thrown)) this.#thrownObjects.add(thrown);
      else this.#thrownValue = { value: thrown };
      throw thrown;
    }
  }

  /** Whether this was thrown by the relay's handler or the log. Object.is, unlike ===, also finds a thrown NaN. */
  #isOutside(thrown: unknown): boolean {
    if (isReference(thrown)) return this.#thrownObjects.has(thrown);
    return this.#thrownValue !== undefined && Object.is(this.#thrownValue.value, thrown);
  }
}

/** The fields of link.stats of a connection that was up and has been closed. */
function stats({ connection, generation, peer }: Up): object {
  return { ...connection.report(), peer: peer.role, peerPid: peer.pid, generation };
}

/** What the sender gives once the link has failed. */
function failedSending(): Sending {
  return { kind: "refused", error: errorObject(IPC_PEER_GONE, { component: CORE }, LINK_FAILED_NOT_SENT) };
}

/** A value that a WeakSet takes: an object or a function. */
const isReference = (value: unknown): value is object =>
  (typeof value === "object" && value !== null) || typeof value === "function";

/**
 * A cause that the next attempt will meet again: another protocol version or a missing capability, a peer that says it is
 * not core or belongs to another run, a malformed handshake or run id, or a pipe that this user may not open or that
 * utai-ipc refuses for its owner or its integrity label (Win32 5). A busy pipe (`IPC_TIMEOUT`) and a missing one are not.
 */
export function isPermanent({ code, params }: ErrorObject): boolean {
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
