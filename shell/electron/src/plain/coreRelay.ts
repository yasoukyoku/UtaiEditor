// SPDX-License-Identifier: GPL-3.0-or-later
// What the shell does with the messages between its pages and core, without windows or a pipe: the state of the link to
// core, the messages that wait for the link, and the requests that wait for core's answer. Every method returns what is
// to be done, in order, and does none of it itself (docs/dev/protocol.md, "Relays").
import { isDeepStrictEqual } from "node:util";
import { APPLICATION_ERROR, IPC_PEER_GONE, IPC_TIMEOUT } from "../../../../ui/src/generated/protocol/constants.ts";
import { SESSION_PROTOCOL_ERROR } from "../../../../ui/src/generated/protocol/methods.ts";
import type { ErrorObject, ProtocolError } from "../../../../ui/src/generated/protocol/types.ts";
import type { CoreSender, Sending } from "./connection.ts";
import type { EndpointEvent, Reply } from "./endpoint.ts";
import { rpcError, unknownRequest } from "./envelope.ts";
import type { Envelope, Id } from "./envelope.ts";
import { errorObject } from "./errors.ts";
import { FROM_CORE } from "./hop.ts";
import { LINK_FAILED_NOT_SENT } from "./link.ts";
import type { LinkEvent } from "./link.ts";
import type { EventName } from "./log.ts";
import { SHELL } from "./settings.ts";

/** What core is called in errors. */
const CORE = "core";
/** What a request that went out is told when the link fails, in shell A's words. */
const LINK_FAILED = "the shell's link to core failed";
/** How long a page's message for core waits for the link while core is starting or being restarted. */
const HOLD_MS = 5000;
/** Requests that may wait for core's answers at once; beyond it the oldest is given up. */
const PENDING_MAX = 1024;
/** While the cause stays the same, core.unreachable is logged at most this often. */
const UNREACHABLE_LOG_MS = 10_000;

export type Action =
  /** Send to this page of this window, unless another page has taken its place. */
  | { readonly kind: "answer"; readonly label: string; readonly page: string; readonly message: Reply }
  /** Send to the current page of every window. */
  | { readonly kind: "fanOut"; readonly message: Envelope & { kind: "notification" } }
  | { readonly kind: "log"; readonly event: EventName; readonly fields: object };

type Link =
  | { readonly kind: "off"; readonly reason: string }
  | { readonly kind: "connecting"; readonly last: ErrorObject | null; readonly permanent: false }
  /** The next attempt will meet the same cause, so nothing waits for it. */
  | { readonly kind: "connecting"; readonly last: ErrorObject; readonly permanent: true }
  | { readonly kind: "up"; readonly generation: number; readonly sender: CoreSender }
  /** The link's own code failed, and the link stays down for good. */
  | { readonly kind: "failed" };

/** A page's request, by the window, the page and the page's own id. `since` is when it came. */
interface Waiting {
  readonly label: string;
  readonly page: string;
  readonly id: Id;
  readonly method: string;
  readonly since: number;
}
/** A page's message for core: a request or, without an id, a notification. */
type Asked = Waiting | (Omit<Waiting, "id"> & { readonly id: null });
type Held = Asked & { readonly params: unknown };

/** What follows once it is known whether a message went out; null means that it did. */
type Settle = (error: ErrorObject | null, now: number) => Action[];

export class CoreRelay {
  #link: Link;
  /** Requests at core by core's id, oldest first. All of them belong to the connection that is up. */
  readonly #pending = new Map<Id, Waiting>();
  /**
   * Messages that wait for the link, oldest first. Requests and notifications wait in one queue, so that they reach core
   * in the order in which the page sent them: a request must not go after a notification that was meant to undo it.
   */
  #held: Held[] = [];
  /** Messages that wait for room in the queue to core, by their tickets. */
  readonly #tickets = new Map<number, Settle>();
  #counts = { orphanReplies: 0, protocolErrors: 0, evicted: 0 };
  readonly #droppedMethods = new Set<string>();
  #clockLogged = false;
  /** When core.unreachable was last logged, and for which cause. */
  #unreachableLogged: { at: number; error: ErrorObject; permanent: boolean } | null = null;

  /** A relay whose link is about to start, or switched off for the reason given. */
  constructor(off: string | null) {
    this.#link = off === null ? { kind: "connecting", last: null, permanent: false } : { kind: "off", reason: off };
  }

  /** A request or notification of a page for core. All times are in milliseconds. */
  onPage(
    now: number,
    label: string,
    page: string,
    message: Envelope & { kind: "request" | "notification" },
  ): Action[] {
    const id = message.kind === "request" ? message.id : null;
    const { method, params } = message;
    return [...this.#expire(now), ...this.#pass({ label, page, id, method, params, since: now }, now)];
  }

  onLink(now: number, event: LinkEvent): Action[] {
    // After a stop or a failure nothing that the link still reports counts.
    if (this.#link.kind === "off" || this.#link.kind === "failed") return [];
    return [...this.#expire(now), ...this.#take(now, event)];
  }

  /** A page has ended: its messages that wait for the link are given up, since no page would take their answers. */
  pageEnded(label: string, page: string): Action[] {
    const kept = this.#held.filter((held) => held.label !== label || held.page !== page);
    const count = this.#held.length - kept.length;
    this.#held = kept;
    return count === 0 ? [] : [log("page.heldDropped", { view: label, count })];
  }

  /**
   * The shell is closing: nothing the link reports from now on counts, and no request is answered any more. Gives the
   * generation of the connection that was up, for the log.
   */
  stop(): number | null {
    const generation = this.#link.kind === "up" ? this.#link.generation : null;
    this.#link = { kind: "off", reason: "the shell is closing" };
    this.#held = [];
    return generation;
  }

  /** Sends a message while the link is up, holds it while core is starting, and gives it up otherwise. */
  #pass(held: Held, now: number): Action[] {
    const link = this.#link;
    if (link.kind === "up") return this.#send(link.sender, held, now);
    if (link.kind === "off") return [fail(held, peerGone(`not sent: no core is configured (${link.reason})`))];
    if (link.kind === "failed") return [fail(held, peerGone(LINK_FAILED_NOT_SENT))];
    if (link.permanent) return [fail(held, link.last)];
    this.#held.push(held);
    return [];
  }

  #send(sender: CoreSender, { params, ...asked }: Held, now: number): Action[] {
    if (asked.id === null) {
      const { label: view, method } = asked;
      return this.#settle(sender.notify(method, params), now, notSent({ view, method }));
    }
    const { id, sending } = sender.request(asked.method, params);
    return this.#settle(sending, now, (error, now) => {
      if (error !== null) return [fail(asked, error)];
      // Only a request that went out takes a place, so only then is the oldest given up for it.
      const evicted = this.#pending.size < PENDING_MAX ? [] : this.#evictOldest(now);
      this.#pending.set(id, asked);
      return evicted;
    });
  }

  #settle(sending: Sending, now: number, settle: Settle): Action[] {
    if (sending.kind !== "waits") return settle(sending.kind === "sent" ? null : sending.error, now);
    this.#tickets.set(sending.ticket, settle);
    return [];
  }

  #evictOldest(now: number): Action[] {
    const [first] = this.#pending;
    if (first === undefined) return [];
    const [id, oldest] = first;
    this.#pending.delete(id);
    this.#counts.evicted += 1;
    const age = Math.floor(now - oldest.since);
    const detail = `core did not answer within ${age} ms; the shell gave the request up to make room`;
    return [
      log("core.evicted", { method: oldest.method, ageMs: age }),
      fail(oldest, errorObject(IPC_TIMEOUT, { component: CORE, timeout_ms: age }, detail)),
    ];
  }

  /** Gives up the messages that have waited for the link longer than HOLD_MS. */
  #expire(now: number): Action[] {
    const cause = this.#link.kind === "connecting" && this.#link.last ? `: ${this.#link.last.englishDetail}` : "";
    const young = this.#held.findIndex((held) => now - held.since < HOLD_MS);
    const expired = this.#held.splice(0, young === -1 ? this.#held.length : young);
    return expired.map((held) => {
      const age = Math.floor(now - held.since);
      return fail(held, peerGone(`not sent: core was not reachable for ${age} ms${cause}`));
    });
  }

  #take(now: number, event: LinkEvent): Action[] {
    if (event.kind === "tick") return [];
    if (event.kind === "up") return this.#up(now, event);
    if (event.kind === "unreachable") return this.#unreachable(now, event);
    if (event.kind === "failed") return this.#failed(now, event);
    const link = this.#link;
    if (link.kind !== "up" || link.generation !== event.generation) return [];
    if (event.kind === "core") return this.#core(now, link.sender, event.event);
    if (event.kind === "down") return this.#down(event);
    const settle = this.#tickets.get(event.ticket);
    this.#tickets.delete(event.ticket);
    return settle?.(event.error, now) ?? [];
  }

  #up(now: number, { generation, sender, peer, attempts }: LinkEvent & { kind: "up" }): Action[] {
    this.#link = { kind: "up", generation, sender };
    this.#unreachableLogged = null;
    const held = this.#held;
    this.#held = [];
    return [
      log("core.connected", { generation, attempts, peer }),
      ...held.flatMap((message) => this.#send(sender, message, now)),
    ];
  }

  #down({ generation, reason, error, longestDelayMs }: LinkEvent & { kind: "down" }): Action[] {
    const ended = [...this.#pending.values()];
    const counts = { failedRequests: ended.length, ...this.#counts, longestDelayMs };
    this.#pending.clear();
    this.#counts = { orphanReplies: 0, protocolErrors: 0, evicted: 0 };
    this.#link = { kind: "connecting", last: error, permanent: false };
    const told = peerGone(`sent; core ended before answering (${reason}); it may have been carried out`);
    return [log("core.lost", { generation, reason, error, ...counts }), ...ended.map((request) => fail(request, told))];
  }

  /**
   * The link has failed for good, as shell A's link thread ends on a panic. Requests at core are answered, oldest
   * first; then what waits for room ends as not sent, in the order of its tickets, which the connection hands out in
   * turn, or else what waits for the link, which only waits while the link is not up. From now on every message for
   * core ends at once, and nothing of the link counts.
   */
  #failed(now: number, { message, location }: LinkEvent & { kind: "failed" }): Action[] {
    const requests = [...this.#pending.values()];
    const tickets = [...this.#tickets.values()];
    const held = this.#held;
    this.#pending.clear();
    this.#tickets.clear();
    this.#held = [];
    this.#link = { kind: "failed" };
    const notSent = peerGone(LINK_FAILED_NOT_SENT);
    return [
      log("core.linkFailed", { message, location }),
      ...requests.map((request) => fail(request, peerGone(LINK_FAILED))),
      ...tickets.flatMap((settle) => settle(notSent, now)),
      ...held.map((message) => fail(message, notSent)),
    ];
  }

  #unreachable(now: number, { error, permanent, attempts }: LinkEvent & { kind: "unreachable" }): Action[] {
    const last = this.#unreachableLogged;
    const isNew = last === null || last.permanent !== permanent || !isDeepStrictEqual(last.error, error);
    const lines: Action[] = [];
    if (isNew || now - last.at >= UNREACHABLE_LOG_MS) {
      this.#unreachableLogged = { at: now, error, permanent };
      lines.push(log("core.unreachable", { error, permanent, attempts }));
    }
    this.#link = { kind: "connecting", last: error, permanent };
    if (!permanent) return lines;
    const held = this.#held;
    this.#held = [];
    return [...lines, ...held.map((message) => fail(message, error))];
  }

  #core(now: number, sender: CoreSender, event: Exclude<EndpointEvent, { kind: "reply" }>): Action[] {
    switch (event.kind) {
      case "message":
        return this.#message(now, sender, event.message);
      case "protocolError":
        return this.#protocolError(event.error);
      case "unknownNotification":
        return event.first ? [log("core.notificationDropped", { method: event.method, known: false })] : [];
      case "clock": {
        const isFirst = !this.#clockLogged;
        this.#clockLogged = true;
        return isFirst ? [log("core.clockDropped", {})] : [];
      }
    }
  }

  #message(now: number, sender: CoreSender, message: Envelope): Action[] {
    switch (message.kind) {
      case "response":
        return this.#reply(message.id, (id) => ({ ...message, id }));
      case "error":
        if (message.id === null) return this.#protocolError(message.error.data);
        return this.#reply(message.id, (id) => ({ ...message, id }));
      case "request": {
        const { id, method } = message;
        const sending = sender.refuse(id, unknownRequest(id, method, SHELL).error);
        return [log("core.requestRefused", { method }), ...this.#settle(sending, now, notSent({ method }))];
      }
      case "notification": {
        const { method, params } = message;
        if (FROM_CORE.has(method)) return [{ kind: "fanOut", message }];
        // Core could not take one of the shell's messages; the request it belonged to waits on.
        if (method === SESSION_PROTOCOL_ERROR) return this.#protocolError((params as ProtocolError).error);
        if (this.#droppedMethods.has(method)) return [];
        this.#droppedMethods.add(method);
        return [log("core.notificationDropped", { method })];
      }
    }
  }

  #reply(id: Id, rewrite: (id: Id) => Reply): Action[] {
    const waiting = this.#pending.get(id);
    if (waiting === undefined) {
      this.#counts.orphanReplies += 1;
      return [];
    }
    this.#pending.delete(id);
    return [{ kind: "answer", label: waiting.label, page: waiting.page, message: rewrite(waiting.id) }];
  }

  #protocolError(error: ErrorObject): Action[] {
    this.#counts.protocolErrors += 1;
    return [log("core.protocolError", { error })];
  }
}

function log(event: EventName, fields: object): Action {
  return { kind: "log", event, fields };
}

function peerGone(detail: string): ErrorObject {
  return errorObject(IPC_PEER_GONE, { component: CORE }, detail);
}

/** Gives a message up: a request is answered with the error; a notification has no answer, so it gets a line. */
function fail({ label, page, id, method }: Asked, error: ErrorObject): Action {
  if (id === null) return log("page.messageDropped", { view: label, method, error });
  return { kind: "answer", label, page, message: { kind: "error", id, error: rpcError(APPLICATION_ERROR, error) } };
}

/** The line about a message without an answer that could not be sent while the link was up. */
function notSent(fields: { view?: string; method: string }): Settle {
  return (error) => (error === null ? [] : [log("core.notSent", { ...fields, error })]);
}
