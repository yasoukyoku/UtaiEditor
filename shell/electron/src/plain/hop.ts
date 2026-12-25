// SPDX-License-Identifier: GPL-3.0-or-later
// The messages of the pages: which page a window shows, what a page may send and where it goes, and what a page gets.
// Every method returns what is to be done, in order, and does none of it itself (docs/dev/protocol.md).
import {
  APPLICATION_ERROR,
  IPC_FRAME_MALFORMED,
  MAX_MESSAGE_BYTES,
} from "../../../../ui/src/generated/protocol/constants.ts";
import {
  AUDITION_START,
  AUDITION_STOP,
  DEVICE_CHANGED,
  DEVICE_LIST,
  DEVICE_SELECT,
  DOC_APPLY,
  DOC_CHANGED,
  DOC_GET_RANGE,
  DOC_GET_SNAPSHOT,
  DOC_RECOVER,
  ENGINE_COUNTERS,
  ENGINE_GLITCHES,
  ENGINE_GLITCH_EVENTS,
  ENGINE_START_AGAIN,
  ENGINE_STATUS,
  EXPORT_START,
  GPU_FALLBACK,
  HW_SUBSCRIBE,
  HW_UNSUBSCRIBE,
  HW_USAGE,
  LOG_READ,
  LOG_SOURCES,
  PEAKS_READY,
  PREVIEW_START,
  PREVIEW_STOP,
  PRODUCT_READY,
  RENDER_PHRASE_STATE,
  SESSION_PROTOCOL_ERROR,
  SETTINGS_CHANGED,
  SETTINGS_GET,
  SETTINGS_SET,
  SHELL_CORE_LINK,
  SHELL_OPEN_WINDOW,
  SHELL_QPC_SYNC,
  SHELL_WINDOW_LOST,
  TASK_CANCEL,
  TASK_LIST,
  TASK_UPDATED,
  TRANSPORT_COMMAND,
  TRANSPORT_STATE_CHANGED,
} from "../../../../ui/src/generated/protocol/methods.ts";
import type {
  ErrorObject,
  SessionStatsResult,
  WindowLost,
  WindowOpen,
} from "../../../../ui/src/generated/protocol/types.ts";
import type { QpcClock } from "./clock.ts";
import type { Action, CoreRelay } from "./coreRelay.ts";
import { Endpoint } from "./endpoint.ts";
import type { EndpointEvent, Reply } from "./endpoint.ts";
import { rpcError, unknownRequest } from "./envelope.ts";
import type { Envelope, Id } from "./envelope.ts";
import { errorObject } from "./errors.ts";
import { isOurs, mayShow } from "./files.ts";
import type { WindowSpec } from "./files.ts";
import type { LinkEvent } from "./link.ts";
import type { EventName } from "./log.ts";
import { SHELL } from "./settings.ts";

/** What a page is called in protocol errors. */
const PAGE = "ui";
const MAX_PAGE_ID_LENGTH = 64;
const REMEMBERED_PAGES = 8;
/** Passed on in the address of the new window, so not for large data. In UTF-8 bytes. */
const MAX_PARAMS_BYTES = 16 * 1024;

/**
 * Requests and notifications of a page that the shell passes on to core. Everything else is refused: a page has no
 * business with the messages between the processes. The one exception is session.stats, which the endpoint of the page
 * answers itself with the counters of that page.
 */
const TO_CORE: ReadonlySet<string> = new Set([
  TASK_CANCEL,
  TASK_LIST,
  DOC_GET_SNAPSHOT,
  DOC_GET_RANGE,
  DOC_APPLY,
  DOC_RECOVER,
  SETTINGS_GET,
  SETTINGS_SET,
  LOG_SOURCES,
  LOG_READ,
  EXPORT_START,
  ENGINE_START_AGAIN,
  HW_SUBSCRIBE,
  HW_UNSUBSCRIBE,
  // Routed to audio; the shell sends them to core until a direct connection is decided (ADR-0003, open questions). Core
  // relays only transport.command for now and answers or ignores the rest (docs/dev/core.md).
  TRANSPORT_COMMAND,
  AUDITION_START,
  AUDITION_STOP,
  PREVIEW_START,
  PREVIEW_STOP,
  DEVICE_LIST,
  DEVICE_SELECT,
  ENGINE_COUNTERS,
]);

/**
 * Notifications of core that the shell gives to the current page of every window: those whose route ends at the UI, and
 * task.updated, whose route is not written as one.
 */
export const FROM_CORE: ReadonlySet<string> = new Set([
  DOC_CHANGED,
  SETTINGS_CHANGED,
  ENGINE_STATUS,
  RENDER_PHRASE_STATE,
  PRODUCT_READY,
  TRANSPORT_STATE_CHANGED,
  ENGINE_GLITCHES,
  ENGINE_GLITCH_EVENTS,
  DEVICE_CHANGED,
  PEAKS_READY,
  GPU_FALLBACK,
  HW_USAGE,
  TASK_UPDATED,
]);

/** What the next page gets at its start (`CoreRelay.atStart`), so that a window without a page misses nothing of it. */
export const AT_START: ReadonlySet<string> = new Set([SHELL_CORE_LINK, ENGINE_STATUS, TRANSPORT_STATE_CHANGED]);

/** Who handles a page's message. */
export function target(method: string): "shell" | "core" | "refused" {
  if (method === SHELL_QPC_SYNC || method === SHELL_OPEN_WINDOW) return "shell";
  return TO_CORE.has(method) ? "core" : "refused";
}

/** What src/main does for the pages. */
export type Effect =
  /** Hand the text to the window, for this page of it. */
  | { readonly kind: "post"; readonly label: string; readonly page: string; readonly text: string }
  /** Open a window; the result or the error goes to the page through `answer`. */
  | {
      readonly kind: "openWindow";
      readonly label: string;
      readonly page: string;
      readonly id: Id;
      readonly window: Pick<WindowSpec, "kind" | "params">;
    }
  /** Load the window's own address again. */
  | { readonly kind: "load"; readonly label: string }
  | Extract<Action, { kind: "log" }>;

/** What Electron tells of the frame that sent a message (WebFrameMain). */
export interface SenderFrame {
  readonly detached: boolean;
  readonly parent: object | null;
  readonly url: string;
}

type Notification = Extract<Envelope, { kind: "notification" }>;

/** One page load: its messages are counted and its requests answered on their own. */
interface Page {
  readonly id: string;
  readonly endpoint: Endpoint;
}
/** The pages of one window: the one that is loaded, and the names of those before it. */
interface Pages {
  current: Page | null;
  readonly former: string[];
  /** Notifications for this window since its last page ended. */
  missed: number;
}

export class Hop {
  readonly #relay: CoreRelay;
  readonly #clock: QpcClock;
  /** By the label of the window, which is what the log calls it. */
  readonly #windows = new Map<string, Pages>();
  /** What no page of the main window has heard yet: the windows that are gone although the user did not close them. */
  readonly #lost: Notification[] = [];

  constructor(relay: CoreRelay, clock: QpcClock) {
    this.#relay = relay;
    this.#clock = clock;
  }

  /** A window was made. Its first message gives it a page. */
  opened(label: string): void {
    this.#windows.set(label, { current: null, former: [], missed: 0 });
  }

  /** A window is gone. Gives the counts for its last line, which comes after the effects. */
  closed(label: string): { effects: Effect[]; stats: SessionStatsResult | null; missedNotifications: number } {
    const pages = this.#windows.get(label);
    this.#windows.delete(label);
    const page = pages?.current;
    return {
      effects: page ? this.#act(this.#relay.pageEnded(label, page.id)) : [],
      stats: page?.endpoint.stats() ?? null,
      missedNotifications: pages?.missed ?? 0,
    };
  }

  /**
   * A message from a window, with the id that the preload gave to its page load. `now` is in milliseconds. A late message
   * of a former page is ignored; the first one with a new id makes a new page, which ends the one before it.
   */
  receive(now: number, label: string, frame: SenderFrame | null, page: unknown, text: unknown): Effect[] {
    const pages = this.#windows.get(label);
    if (pages === undefined || pages.former.some((former) => former === page)) return [];
    if (typeof page !== "string" || page === "" || page.length > MAX_PAGE_ID_LENGTH || typeof text !== "string") {
      return [dropped(label, malformed("a message without a valid page id or without a text"))];
    }
    if (frame === null || frame.detached || frame.parent !== null || !isOurs(frame.url)) {
      return [dropped(label, malformed("a message that is not from the page of the window"))];
    }
    let effects: Effect[] = [];
    if (pages.current?.id !== page) {
      effects = this.#end(label, {});
      pages.current = { id: page, endpoint: new Endpoint(MAX_MESSAGE_BYTES, this.#clock.since(), SHELL, PAGE) };
      if (pages.missed > 0) effects.push(log("page.notificationsMissed", { view: label, count: pages.missed }));
      pages.missed = 0;
      effects.push(...this.#relay.atStart().flatMap((message) => this.answer(label, page, message)));
      effects.push(...this.#tellLost());
    }
    const events = pages.current.endpoint.receive(text);
    return [...effects, ...events.flatMap((event) => this.#take(now, label, page, event))];
  }

  onLink(now: number, event: LinkEvent): Effect[] {
    return this.#act(this.#relay.onLink(now, event));
  }

  /** The guardian says that no core comes any more, and why. */
  coreStaysOff(error: ErrorObject): Effect[] {
    return this.#act(this.#relay.coreStaysOff(error));
  }

  /** Sends an answer to a page, unless another page has taken its place; then it is dropped, with a line in the log. */
  answer(label: string, page: string, message: Reply): Effect[] {
    const current = this.#windows.get(label)?.current;
    if (current?.id !== page) {
      return [log("page.answerDropped", { view: label, page, id: "id" in message ? message.id : null })];
    }
    const { sent, error } = current.endpoint.sendReply(message);
    const effects: Effect[] = error ? [dropped(label, error)] : [];
    if (sent) effects.push({ kind: "post", label, page, text: sent.text });
    return effects;
  }

  /**
   * `did-start-navigation`. The page ends here and not when the navigation commits: from now on an answer for it might
   * reach the next document. The event also comes for an address that the window may not show; that navigation is
   * cancelled, and the page stays.
   */
  navigationStarted(
    label: string,
    { url, isMainFrame, isSameDocument }: { url: string; isMainFrame: boolean; isSameDocument: boolean },
  ): Effect[] {
    return isMainFrame && !isSameDocument && mayShow(url) ? this.#end(label, { reason: "navigation" }) : [];
  }

  /** `did-navigate`. Electron lets a window go to about:blank without asking us; its page is lost then. */
  navigated(label: string, url: string): Effect[] {
    if (!this.#windows.has(label) || mayShow(url)) return [];
    return [
      ...this.#end(label, { reason: "navigation" }),
      log("window.navigationBlocked", { url }),
      { kind: "load", label },
    ];
  }

  /** A window that a page has asked for did not open. If that page is gone, the page of the main window hears it. */
  windowNotOpened({ label, page, id }: Extract<Effect, { kind: "openWindow" }>, lost: WindowLost): Effect[] {
    const isHeard = this.#windows.get(label)?.current?.id === page;
    const { windowId: window, error } = lost;
    const answered = this.answer(label, page, { kind: "error", id, error: rpcError(APPLICATION_ERROR, error) });
    return [...answered, ...(isHeard ? [log("window.lost", { window, error })] : this.windowLost(lost))];
  }

  /**
   * The user has lost a window, which is not the main one, and hears it from the page of the main window. Without a page
   * now, the next one hears it.
   */
  windowLost(lost: WindowLost): Effect[] {
    const { windowId: window, error } = lost;
    this.#lost.push({ kind: "notification", method: SHELL_WINDOW_LOST, params: { ...lost } });
    return [log("window.lost", { window, error }), ...this.#tellLost()];
  }
  #tellLost(): Effect[] {
    const main = [...this.#windows].find(([label, { current }]) => label.startsWith("main:") && current !== null);
    if (main === undefined) return [];
    const [label, pages] = main;
    return this.#lost.splice(0).flatMap((message) => this.#deliver(label, pages, message));
  }

  /** The window has lost its renderer, and with it its page. */
  rendererGone(label: string): Effect[] {
    return this.#end(label, { reason: "rendererGone" });
  }

  /** Ends the current page: answers for it are dropped from now on, and what it left waiting for the link is given up. */
  #end(label: string, cause: { reason?: "navigation" | "rendererGone" }): Effect[] {
    const pages = this.#windows.get(label);
    const page = pages?.current;
    if (!pages || !page) return [];
    pages.current = null;
    pages.former.push(page.id);
    if (pages.former.length > REMEMBERED_PAGES) pages.former.shift();
    return [
      log("page.replaced", { view: label, ...cause, stats: page.endpoint.stats() }),
      ...this.#act(this.#relay.pageEnded(label, page.id)),
    ];
  }

  #take(now: number, label: string, page: string, event: EndpointEvent): Effect[] {
    switch (event.kind) {
      case "message":
        return this.#handle(now, label, page, event.message);
      case "reply":
        return this.answer(label, page, event.reply);
      case "protocolError":
        return [dropped(label, event.error)];
      case "unknownNotification":
        return event.first ? [dropped(label, malformed(`unknown notification ${event.method}`))] : [];
      case "clock":
        // Only frames carry clock records, and a page sends texts.
        return [];
    }
  }

  #handle(now: number, label: string, page: string, message: Envelope): Effect[] {
    // The shell sends no requests to a page, so this can only be an error that belongs to none.
    if (message.kind === "response" || message.kind === "error") return [];
    const { method } = message;
    const to = target(method);
    if (to === "core") return this.#act(this.#relay.onPage(now, label, page, message));
    if (message.kind === "notification") {
      return [dropped(label, malformed(`${method} is not a notification for the shell`))];
    }
    if (to === "refused") return this.answer(label, page, unknownRequest(message.id, method, SHELL));
    if (method === SHELL_OPEN_WINDOW) return this.#openWindow(label, page, message.id, message.params as WindowOpen);
    return this.answer(label, page, { kind: "response", id: message.id, result: this.#clock.now() });
  }

  #openWindow(label: string, page: string, id: Id, asked: WindowOpen): Effect[] {
    const params = JSON.stringify(asked.params);
    const refuse = (detail: string) =>
      this.answer(label, page, { kind: "error", id, error: rpcError(APPLICATION_ERROR, malformed(detail)) });
    if (!/^[0-9A-Za-z-]{1,64}$/.test(asked.kind)) return refuse("invalid window kind");
    if (Buffer.byteLength(params) > MAX_PARAMS_BYTES) return refuse("window parameters are too large");
    return [{ kind: "openWindow", label, page, id, window: { kind: asked.kind, params } }];
  }

  #act(actions: Action[]): Effect[] {
    return actions.flatMap((action) => {
      if (action.kind === "log") return action;
      if (action.kind === "answer") return this.answer(action.label, action.page, action.message);
      return Array.from(this.#windows, ([label, pages]) => this.#deliver(label, pages, action.message)).flat();
    });
  }

  /** Gives a notification to the current page of a window; without one, it is counted as missed. */
  #deliver(label: string, pages: Pages, message: Notification): Effect[] {
    if (pages.current === null) {
      if (!AT_START.has(message.method)) pages.missed += 1;
      return [];
    }
    const { id, endpoint } = pages.current;
    const sent = endpoint.send(message);
    if (!("error" in sent)) return [{ kind: "post", label, page: id, text: sent.text }];
    const { error } = sent;
    // The page learns that something for it did not fit.
    const notice = { kind: "notification", method: SESSION_PROTOCOL_ERROR, params: { error } } as const;
    return [dropped(label, error), ...this.answer(label, id, notice)];
  }
}

/** A fault of a page. */
function malformed(detail: string): ErrorObject {
  return errorObject(IPC_FRAME_MALFORMED, { component: PAGE }, detail);
}

function log(event: EventName, fields: object): Effect {
  return { kind: "log", event, fields };
}

/** The line about a message from or for a page that got no further. */
function dropped(label: string, error: ErrorObject): Effect {
  return log("page.messageDropped", { view: label, error });
}
