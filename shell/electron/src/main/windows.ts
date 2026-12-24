// SPDX-License-Identifier: GPL-3.0-or-later
// The windows of the UI. What an event of a window means for its page is decided in src/plain/hop.ts.
import { app, BrowserWindow, screen } from "electron";
import path from "node:path";
import { HEARTBEAT_INTERVAL_MS } from "../../../../ui/src/generated/protocol/constants.ts";
import {
  SHELL_READY,
  SHELL_RENDERER_GONE,
  SHELL_UI_AUDIO_EMITTED,
  SHELL_WINDOWS,
} from "../../../../ui/src/generated/protocol/methods.ts";
import type {
  RendererGone,
  ShellWindows,
  ShellWindowState,
  WindowPlace,
} from "../../../../ui/src/generated/protocol/types.ts";
import { closedWindowFields } from "../plain/accessibility.ts";
import type { Channel } from "../plain/channel.ts";
import { loadPage, postText, sendRecord, setUpContents } from "../plain/contents.ts";
import { errorObject } from "../plain/errors.ts";
import { windowAddress, windowId } from "../plain/files.ts";
import type { WindowSpec } from "../plain/files.ts";
import type { Effect, Hop } from "../plain/hop.ts";
import { english } from "../plain/log.ts";
import { afterLoss, helperGone, RendererLosses, rendererUnresponsive } from "../plain/losses.ts";
import { windowRefusal } from "../plain/pins.ts";
import { fitting, isOnAScreen } from "../plain/places.ts";
import { guardian, later, log, logStep, refuse, start } from "./ending.ts";

export const CHANNEL: Channel = "utai";
const MAIN: WindowSpec = { number: 1, kind: "main", params: "{}" };
export const MAIN_ADDRESS = windowAddress(MAIN);

interface View {
  readonly window: BrowserWindow;
  readonly spec: WindowSpec;
  clockFails: boolean;
  /** Where the window was when it was asked last, or where it is to come up. */
  place: WindowPlace | undefined;
}

/** Where a window is or, while it fills the screen or is in the taskbar, where it goes back to. */
function placeOf({ window, place }: View): WindowPlace | undefined {
  // A hidden window has not come up yet.
  if (window.isDestroyed() || !(window.isVisible() || window.isMinimized())) return place;
  // Electron does not say of a window in the taskbar whether it goes back to filling the screen.
  const maximized = window.isMinimized() ? (place?.maximized ?? false) : window.isMaximized();
  return { ...screen.dipToScreenRect(null, window.getNormalBounds()), maximized };
}

/** A process of the engine ended or stopped: a line in the log, and the same for the guardian. */
function reportGone(gone: RendererGone): void {
  log(SHELL_RENDERER_GONE, gone);
  guardian.tell(SHELL_RENDERER_GONE, gone);
}

/**
 * Reports the loss of a helper process, such as the GPU process. main.ts calls it before the engine is ready, and not
 * with the windows, which are made only after the pipe module was checked, so that a loss while the module is read and
 * checked is reported too.
 */
export function watchHelpers(): void {
  app.on("child-process-gone", (_event, { type, reason, exitCode, serviceName, name }) => {
    const gone = helperGone(type, reason, exitCode, { serviceName, name });
    if (gone) reportGone(gone);
  });
}

export class Windows {
  readonly #hop: Hop;
  readonly #act: (effects: Effect[]) => void;
  readonly #userEnds: () => void;
  /** By the label that the log has for them. The number behind the id is that of the engine, as in shell A. */
  readonly #views = new Map<string, View>();
  /** What the shell before this one had open, the main window first, as far as this one has not opened it yet. */
  readonly #before: ShellWindowState[];
  /** The number of the window that was opened last. */
  #opened: number;
  /** What the guardian heard last of the windows, as JSON text. */
  #told = "";

  /** `act` carries out what the hop says; `userEnds` is called when the main window was closed or Windows signs out. */
  constructor(hop: Hop, act: (effects: Effect[]) => void, userEnds: () => void, before: ShellWindows | null) {
    this.#hop = hop;
    this.#act = act;
    this.#userEnds = userEnds;
    this.#before = [...(before?.windows ?? [])];
    this.#opened = Math.max((before?.next ?? 0) - 1, MAIN.number);
    // Without a listener Electron would end the process with the last window, before the link has written its counts.
    app.on("window-all-closed", () => {});
  }

  /** The start is over when this window is on the screen. The windows of the shell before this one follow it. */
  openMain(): void {
    const show = (window: BrowserWindow) => {
      logStep("page.loaded", {}, "show");
      window.show();
      logStep("window.shown", {}, null);
      guardian.tell(SHELL_READY, {});
      this.#tell();
      later(() => this.#openAgain());
    };
    const { webContents } = this.#open(MAIN, show, this.#before.shift()?.place);
    setInterval(() => this.#tell(), HEARTBEAT_INTERVAL_MS);
    const failed = (_event: Electron.Event, code: number, name: string, _url: string, isMainFrame: boolean) => {
      // A page that loads itself again breaks off the load before, which is no failure.
      if (isMainFrame && name !== "ERR_ABORTED") refuse(windowRefusal(`page: ${name} (${code})`));
    };
    webContents.on("did-fail-load", failed);
    webContents.once("did-finish-load", () => webContents.off("did-fail-load", failed));
  }

  /** Opens another window and gives its id. */
  openNew(shows: Pick<WindowSpec, "kind" | "params">): string {
    const spec = { ...shows, number: ++this.#opened };
    this.#open(spec, (window) => window.show());
    return windowId(spec.number);
  }

  /** Opens the next window of the shell before this one. One that does not open is lost; the others come all the same. */
  #openAgain(): void {
    const next = this.#before.shift();
    if (next === undefined) return;
    const { number, kind, params, place } = next;
    try {
      this.#open({ number, kind, params: JSON.stringify(params) }, (window) => window.show(), place);
    } catch (error) {
      log("window.notOpened", { window: windowId(number), error: windowRefusal(`window: ${english(error)}`).error });
    }
    later(() => this.#openAgain());
  }

  /**
   * Tells the guardian which windows are open and where, if that is not what it heard last. It takes no word of them
   * before `shell.ready`.
   */
  #tell(): void {
    if (start.open !== null) return;
    const windows = [...this.#views.values()].map((view): ShellWindowState => {
      view.place = placeOf(view);
      const { number, kind, params } = view.spec;
      return { number, kind, params: JSON.parse(params), ...(view.place && { place: view.place }) };
    });
    // The main window is the first one. Once it is closed, the program ends.
    if (windows[0]?.number !== MAIN.number) return;
    const { told, without } = fitting({ windows: [...windows, ...this.#before], next: this.#opened + 1 });
    const text = JSON.stringify(told);
    if (text === this.#told) return;
    this.#told = text;
    if (without > 0) log("window.paramsLeftOut", { count: without });
    guardian.tell(SHELL_WINDOWS, told, () => (this.#told = ""));
  }

  /** Hands a text to a window, for this page of it. */
  post(label: string, page: string, text: string): void {
    postText(this.#views.get(label)?.window, label, page, text, log);
  }

  /** Hands a clock record to the page of every window. */
  sendRecord(record: ArrayBuffer): void {
    for (const [label, view] of this.#views) sendRecord(view, label, record, log);
  }

  /** Loads the window's own address, also after its renderer was lost or it has shown something else. */
  load(label: string): void {
    const view = this.#views.get(label);
    if (view !== undefined) loadPage(view.window, windowAddress(view.spec));
  }

  labelOf(contents: Electron.WebContents): string | undefined {
    for (const [label, { window }] of this.#views) if (window.webContents === contents) return label;
    return undefined;
  }

  /**
   * `show` is called when the page has loaded for the first time. `before` is where the window comes up, unless that
   * screen is gone.
   */
  #open(spec: WindowSpec, show: (window: BrowserWindow) => void, before?: WindowPlace): BrowserWindow {
    const id = windowId(spec.number);
    const label = `${id}:1`;
    const window = new BrowserWindow({
      title: "UtaiEditor",
      width: 1280,
      height: 800,
      useContentSize: true,
      show: false,
      webPreferences: {
        preload: path.join(app.getAppPath(), "preload.cjs"),
        sandbox: true,
        contextIsolation: true,
        nodeIntegration: false,
        devTools: false,
        spellcheck: false,
        disableDialogs: true,
      },
    });
    const area = before && screen.screenToDipRect(null, before);
    const screens = screen.getAllDisplays().map(({ bounds }) => bounds);
    const place = area && isOnAScreen(area, screens) ? before : undefined;
    if (area && place) window.setBounds(area);
    this.#views.set(label, { window, spec, clockFails: false, place });
    this.#hop.opened(label);
    window.on("closed", () => this.#closed(label));
    // Windows signs out or shuts down. It may end the process once this has returned, so nothing here is put off.
    window.on("session-end", () => this.#userEnds());
    this.#connect(window, label, id);
    // Last, because it loads the first page.
    const comeUp = () => {
      // This shows a hidden window, so it cannot be done before.
      if (place?.maximized) window.maximize();
      show(window);
    };
    setUpContents(window.webContents, windowAddress(spec), comeUp, log);
    const muted = window.webContents.isAudioMuted();
    logStep("window.opened", { window: id, kind: spec.kind, engine: 1, muted }, "page");
    return window;
  }

  #connect(window: BrowserWindow, label: string, id: string): void {
    const contents = window.webContents;
    // The windows are found by this title.
    window.on("page-title-updated", (event) => event.preventDefault());

    contents.on("did-start-navigation", (event) => this.#act(this.#hop.navigationStarted(label, event)));
    contents.on("did-navigate", (_event, url) => this.#act(this.#hop.navigated(label, url)));

    contents.on("audio-state-changed", ({ audible }) => {
      const error = errorObject("UI_AUDIO_EMITTED", {}, "a page of the UI plays audio");
      if (audible) log(SHELL_UI_AUDIO_EMITTED, { windowId: id, error });
    });
    contents.on("preload-error", (_event, _path, error) => refuse(windowRefusal(`preload: ${english(error)}`)));
    const losses = new RendererLosses(id);
    contents.on("render-process-gone", (_event, { reason, exitCode }) => {
      this.#act(this.#hop.rendererGone(label));
      const gone = losses.add(reason, exitCode, performance.now());
      reportGone(gone);
      switch (afterLoss(gone)) {
        case "load":
          later(() => this.load(label));
          break;
        case "close":
          // Its page can say nothing against it any more.
          later(() => window.destroy());
          break;
        case "end":
          refuse(windowRefusal("the renderer of the main window ended again and again"));
          break;
      }
    });
    window.on("unresponsive", () => reportGone(rendererUnresponsive(id)));
  }

  /** The other windows end with the main one. */
  #closed(label: string): void {
    const view = this.#views.get(label);
    if (view === undefined) return;
    const main = view.spec.number === MAIN.number;
    const gone = main ? [...this.#views] : [[label, view] as const];
    for (const [at, { spec }] of gone) {
      this.#views.delete(at);
      const { effects, ...counts } = this.#hop.closed(at);
      this.#act(effects);
      const features = app.getAccessibilitySupportFeatures();
      log("window.closed", closedWindowFields(windowId(spec.number), counts, features));
    }
    if (main) this.#userEnds();
  }
}
