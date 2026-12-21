// SPDX-License-Identifier: GPL-3.0-or-later
// The windows of the UI. What an event of a window means for its page is decided in src/plain/hop.ts.
import { app, BrowserWindow } from "electron";
import path from "node:path";
import {
  SHELL_RENDERER_GONE,
  SHELL_UI_AUDIO_EMITTED,
} from "../../../../ui/src/generated/protocol/methods.ts";
import { closedWindowFields } from "../plain/accessibility.ts";
import type { Channel } from "../plain/channel.ts";
import { loadPage, postText, setUpContents } from "../plain/contents.ts";
import { errorObject } from "../plain/errors.ts";
import { windowAddress, windowId } from "../plain/files.ts";
import type { WindowSpec } from "../plain/files.ts";
import type { Effect, Hop } from "../plain/hop.ts";
import { english } from "../plain/log.ts";
import { helperGone, RendererLosses, rendererUnresponsive } from "../plain/losses.ts";
import { windowRefusal } from "../plain/pins.ts";
import { later, log, refuse } from "./ending.ts";

export const CHANNEL: Channel = "utai";
const MAIN: WindowSpec = { number: 1, kind: "main", params: "{}" };
export const MAIN_ADDRESS = windowAddress(MAIN);

interface View {
  readonly window: BrowserWindow;
  readonly spec: WindowSpec;
}

/**
 * Logs the loss of a helper process, such as the GPU process. main.ts calls it before the engine is ready, and not with
 * the windows, which are made only after the pipe module was checked, so that a loss while the module is read and
 * checked is logged too.
 */
export function watchHelpers(): void {
  app.on("child-process-gone", (_event, { type, reason, exitCode, serviceName, name }) => {
    const gone = helperGone(type, reason, exitCode, { serviceName, name });
    if (gone) log(SHELL_RENDERER_GONE, gone);
  });
}

export class Windows {
  readonly #hop: Hop;
  readonly #act: (effects: Effect[]) => void;
  readonly #mainClosed: () => void;
  /** By the label that the log has for them. The number behind the id is that of the engine, as in shell A. */
  readonly #views = new Map<string, View>();
  #opened = MAIN.number;

  /** `act` carries out what the hop says; `mainClosed` is called when no window is left. */
  constructor(hop: Hop, act: (effects: Effect[]) => void, mainClosed: () => void) {
    this.#hop = hop;
    this.#act = act;
    this.#mainClosed = mainClosed;
    // Without a listener Electron would end the process with the last window, before the link has written its counts.
    app.on("window-all-closed", () => {});
  }

  /** `shown` is called when the page has loaded for the first time. */
  openMain(shown: () => void): void {
    const { webContents } = this.#open(MAIN);
    const failed = (_event: Electron.Event, code: number, name: string, _url: string, isMainFrame: boolean) => {
      // A page that loads itself again breaks off the load before, which is no failure.
      if (isMainFrame && name !== "ERR_ABORTED") refuse(windowRefusal(`page: ${name} (${code})`));
    };
    webContents.on("did-fail-load", failed);
    webContents.once("did-finish-load", () => {
      webContents.off("did-fail-load", failed);
      shown();
    });
  }

  /** Opens another window and gives its id. */
  openNew(shows: Pick<WindowSpec, "kind" | "params">): string {
    const spec = { ...shows, number: ++this.#opened };
    this.#open(spec);
    return windowId(spec.number);
  }

  /** Hands a text to a window, for this page of it. */
  post(label: string, page: string, text: string): void {
    postText(this.#views.get(label)?.window, label, page, text, log);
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

  #open(spec: WindowSpec): BrowserWindow {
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
    this.#views.set(label, { window, spec });
    this.#hop.opened(label);
    window.on("closed", () => this.#closed(label));
    this.#connect(window, label, id);
    // Last, because it loads the first page.
    setUpContents(window.webContents, windowAddress(spec), () => window.show(), log);
    log("window.opened", { window: id, kind: spec.kind, engine: 1 });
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
      log(SHELL_RENDERER_GONE, gone);
      if (gone.action === "reload") later(() => this.load(label));
    });
    window.on("unresponsive", () => log(SHELL_RENDERER_GONE, rendererUnresponsive(id)));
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
    if (main) this.#mainClosed();
  }
}
