// SPDX-License-Identifier: GPL-3.0-or-later
// What the contents of a window get before their first page loads, and how a text or a clock record reaches their page.
// It works on the parts of a WebContents that it names, so the tests need no web engine; src/main/windows.ts passes
// Electron's own.
import type { Channel, ClockChannel } from "./channel.ts";
import { mayShow } from "./files.ts";
import { english } from "./log.ts";
import type { EventName } from "./log.ts";

const CHANNEL: Channel = "utai";
const CLOCK_CHANNEL: ClockChannel = "utai-clock";
/** The network error of a load that was broken off. */
const ERR_ABORTED = -3;

type Log = (event: EventName, fields: object) => void;

/** An event whose default a listener can prevent. */
interface Cancelable {
  preventDefault(): void;
}

/** A navigation or a redirect, to this address. */
interface Leaving extends Cancelable {
  readonly url: string;
}

/** What the set-up uses of a window's contents. */
export interface Contents {
  setAudioMuted(muted: boolean): void;
  setWebRTCIPHandlingPolicy(policy: "disable_non_proxied_udp"): void;
  on(event: "did-finish-load", listener: () => void): unknown;
  on(event: "did-navigate", listener: (event: unknown, url: string, status: number) => void): unknown;
  on(
    event: "did-fail-load",
    listener: (event: unknown, code: number, name: string, url: string, isMainFrame: boolean) => void,
  ): unknown;
  on(event: "will-frame-navigate" | "will-redirect", listener: (event: Leaving) => void): unknown;
  on(event: "will-prevent-unload", listener: (event: Cancelable) => void): unknown;
  setWindowOpenHandler(handler: (details: { readonly url: string }) => { action: "deny" }): void;
  loadURL(url: string): Promise<void>;
}

/** What a window does with the loads of its page. */
export interface Loads {
  /** The page has loaded, for the first time or again. */
  loaded(): void;
  notLoaded(why: string): void;
  /** Shows the window. It comes after the first `loaded`. */
  show(): void;
}

/**
 * Sets up the contents of a new window and then loads its first page, so that nothing of a page plays or leaves before
 * all of this stands.
 */
export function setUpContents(contents: Contents, address: string, page: Loads, log: Log): void {
  contents.setAudioMuted(true);
  // The switches that keep the engine off the network do not cover UDP.
  contents.setWebRTCIPHandlingPolicy("disable_non_proxied_udp");
  let isMissing = false;
  let isShown = false;
  contents.on("did-navigate", (_event, _url, status) => {
    // An answer without our page is a document too, an empty one.
    isMissing = status >= 400;
    if (isMissing) page.notLoaded(`HTTP status ${status}`);
  });
  contents.on("did-fail-load", (_event, code, name, _url, isMainFrame) => {
    // A page that loads itself again breaks off the load before, which is no failure. Electron gives most of these loads
    // without a name, so the code tells them.
    if (isMainFrame && code !== ERR_ABORTED) page.notLoaded(`${name} (${code})`);
  });
  contents.on("did-finish-load", () => {
    if (isMissing) return;
    page.loaded();
    if (isShown) return;
    isShown = true;
    // As in shell A, a window that cannot be shown is told, and the shell goes on.
    try {
      page.show();
    } catch (error) {
      log("window.notShown", { error: english(error) });
    }
  });
  const keepOnOurPage = (event: Leaving) => {
    if (mayShow(event.url)) return;
    event.preventDefault();
    log("window.navigationBlocked", { url: event.url });
  };
  contents.on("will-frame-navigate", keepOnOurPage);
  contents.on("will-redirect", keepOnOurPage);
  contents.setWindowOpenHandler(({ url }) => {
    log("window.popupBlocked", { url });
    return { action: "deny" };
  });
  // A page cannot keep its window open.
  contents.on("will-prevent-unload", (event) => event.preventDefault());
  loadPage(contents, address);
}

/** Loads a window's own address, also again. */
export function loadPage(contents: Pick<Contents, "loadURL">, address: string): void {
  // The promise says what did-fail-load says.
  contents.loadURL(address).catch(() => {});
}

/** What a text for a page goes through. */
export interface Reached {
  isDestroyed(): boolean;
  send(channel: Channel, page: string, text: string): void;
}

/** Hands a text to a window for one of its pages, unless its contents are gone. `label` names the window in the log. */
export function postText(
  window: { readonly webContents: Reached } | undefined,
  label: string,
  page: string,
  text: string,
  log: Log,
): void {
  try {
    const contents = window?.webContents;
    if (contents === undefined || contents.isDestroyed()) return;
    contents.send(CHANNEL, page, text);
  } catch (error) {
    log("page.notReached", { view: label, error: english(error) });
  }
}

/** A window as the clock records find it. */
export interface ClockView {
  readonly window: {
    readonly webContents: {
      isDestroyed(): boolean;
      isCrashed(): boolean;
      send(channel: ClockChannel, record: ArrayBuffer): void;
    };
  };
  /** Whether the last record could not be sent. */
  clockFails: boolean;
}

/**
 * Hands a clock record to a window, unless its contents or its renderer are gone; the next page gets the next one. They
 * come a hundred times a second, so a window that they do not reach has one line in the log until one has reached it.
 */
export function sendRecord(view: ClockView, label: string, record: ArrayBuffer, log: Log): void {
  try {
    const contents = view.window.webContents;
    if (contents.isDestroyed() || contents.isCrashed()) return;
    contents.send(CLOCK_CHANNEL, record);
    view.clockFails = false;
  } catch (error) {
    if (!view.clockFails) log("page.notReached", { view: label, error: english(error) });
    view.clockFails = true;
  }
}
