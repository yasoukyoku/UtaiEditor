// SPDX-License-Identifier: GPL-3.0-or-later
// The windows of the UI. What an event of a window means for its page is decided in src/plain/hop.ts.
import { app, BrowserWindow } from "electron";
import path from "node:path";
import {
  SHELL_READY,
  SHELL_RENDERER_GONE,
  SHELL_UI_AUDIO_EMITTED,
} from "../../../../ui/src/generated/protocol/methods.ts";
import type { RendererGone } from "../../../../ui/src/generated/protocol/types.ts";
import { closedWindowFields } from "../plain/accessibility.ts";
import type { Channel } from "../plain/channel.ts";
import { loadPage, postText, sendRecord, setUpContents } from "../plain/contents.ts";
import { errorObject } from "../plain/errors.ts";
import { windowAddress, windowId } from "../plain/files.ts";
import type { WindowSpec } from "../plain/files.ts";
import type { Effect, Hop } from "../plain/hop.ts";
import { english } from "../plain/log.ts";
import { helperGone, RendererLosses, rendererUnresponsive } from "../plain/losses.ts";
import { windowRefusal } from "../plain/pins.ts";
import { guardian, later, log, logStep, refuse, start } from "./ending.ts";

export const CHANNEL: Channel = "utai";
const MAIN: WindowSpec = { number: 1, kind: "main", params: "{}" };
export const MAIN_ADDRESS = windowAddress(MAIN);

interface View {
  readonly window: BrowserWindow;
  readonly spec: WindowSpec;
  clockFails: boolean;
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
  #opened = MAIN.number;

  /** `act` carries out what the hop says; `userEnds` is called when the main window was closed or Windows signs out. */
  constructor(hop: Hop, act: (effects: Effect[]) => void, userEnds: () => void) {
    this.#hop = hop;
    this.#act = act;
    this.#userEnds = userEnds;
    // Without a listener Electron would end the process with the last window, before the link has written its counts.
    app.on("window-all-closed", () => {});
  }

  /** The start is over when this window is on the screen. */
  openMain(): void {
    const { webContents } = this.#open(MAIN, (window) => {
      logStep("page.loaded", {}, "show");
      window.show();
      logStep("window.shown", {}, null);
      guardian.tell(SHELL_READY, {});
    });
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

  /** `show` is called when the page has loaded for the first time. */
  #open(spec: WindowSpec, show: (window: BrowserWindow) => void): BrowserWindow {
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
    this.#views.set(label, { window, spec, clockFails: false });
    this.#hop.opened(label);
    window.on("closed", () => this.#closed(label));
    // Windows signs out or shuts down. It may end the process once this has returned, so nothing here is put off.
    window.on("session-end", () => this.#userEnds());
    this.#connect(window, label, id);
    // Last, because it loads the first page.
    setUpContents(window.webContents, windowAddress(spec), () => show(window), log);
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
      if (gone.action === "reload") {
        later(() => this.load(label));
      } else if (id === windowId(MAIN.number) && start.open !== null) {
        // The main window would never come on the screen. One that is there stays, without a page, and the user can
        // close it.
        refuse(windowRefusal("the renderer of the first page ended again and again"));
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
