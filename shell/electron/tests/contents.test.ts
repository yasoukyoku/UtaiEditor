// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { postText, sendRecord, setUpContents } from "../src/plain/contents.ts";
import type { ClockView, Contents, Loads, Reached } from "../src/plain/contents.ts";
import { windowAddress } from "../src/plain/files.ts";
import type { EventName } from "../src/plain/log.ts";

const ADDRESS = windowAddress({ number: 1, kind: "main", params: "{}" });
const PAGE = "5f0c6a52-2d4e-4f7b-9a43-0d2b8f61c7e9";

type Listener = (...args: never[]) => void;

/** Contents that write down what is done to them, in order, and keep what they are given. */
function recorded() {
  const done: string[] = [];
  const listeners = new Map<string, Listener>();
  let opening: Parameters<Contents["setWindowOpenHandler"]>[0] = () => assert.fail("no handler");
  const contents: Contents = {
    setAudioMuted: (muted) => void done.push(`setAudioMuted ${muted}`),
    setWebRTCIPHandlingPolicy: (policy) => void done.push(`setWebRTCIPHandlingPolicy ${policy}`),
    on: (event: string, listener: Listener) => {
      done.push(`on ${event}`);
      listeners.set(event, listener);
    },
    setWindowOpenHandler: (handler) => {
      done.push("setWindowOpenHandler");
      opening = handler;
    },
    loadURL: async (url) => void done.push(`loadURL ${url}`),
  };
  const lines: [EventName, object][] = [];
  const log = (event: EventName, fields: object) => void lines.push([event, fields]);
  const emit = (event: string, ...args: unknown[]) => listeners.get(event)?.(...(args as never[]));
  return { contents, done, emit, lines, log, open: (url: string) => opening({ url }) };
}
/** A window that writes down what its page does. */
const loads = (heard: string[]): Loads => ({
  loaded: () => void heard.push("loaded"),
  notLoaded: (why) => void heard.push(why),
  show: () => void heard.push("show"),
});

test("a window's contents are muted, kept off UDP and guarded before their first page loads", () => {
  const { contents, done, log } = recorded();
  setUpContents(contents, ADDRESS, loads([]), log);
  assert.equal(done.at(-1), `loadURL ${ADDRESS}`, "the first page is loaded last, and once");
  assert.deepEqual(done.slice(0, -1).sort(), [
    "on did-fail-load",
    "on did-finish-load",
    "on did-navigate",
    "on will-frame-navigate",
    "on will-prevent-unload",
    "on will-redirect",
    "setAudioMuted true",
    "setWebRTCIPHandlingPolicy disable_non_proxied_udp",
    "setWindowOpenHandler",
  ]);
});

test("a page cannot leave the UI, open a window of its own or keep its window open", () => {
  const { contents, emit, lines, log, open } = recorded();
  setUpContents(contents, ADDRESS, loads([]), log);
  const prevented: string[] = [];
  const event = (url: string) => ({ url, preventDefault: () => void prevented.push(url) });
  emit("will-frame-navigate", event(ADDRESS));
  emit("will-frame-navigate", event("https://example.com/"));
  emit("will-redirect", event("utai-ui://app/other.html"));
  emit("will-prevent-unload", event(""));
  assert.deepEqual(open("https://example.org/"), { action: "deny" });
  assert.deepEqual(prevented, ["https://example.com/", "utai-ui://app/other.html", ""]);
  assert.deepEqual(lines, [
    ["window.navigationBlocked", { url: "https://example.com/" }],
    ["window.navigationBlocked", { url: "utai-ui://app/other.html" }],
    ["window.popupBlocked", { url: "https://example.org/" }],
  ]);
});

test("a window is shown when its page has loaded for the first time, and one that cannot be shown is told", () => {
  for (const fails of [false, true]) {
    const { contents, lines, log, emit } = recorded();
    const heard: string[] = [];
    const show = () => {
      heard.push("show");
      if (fails) throw new Error("the window is gone");
    };
    setUpContents(contents, ADDRESS, { ...loads(heard), show }, log);
    // The first load fails, the second one brings an empty document, and the third one the page.
    emit("did-fail-load", {}, -9, "ERR_UNEXPECTED", ADDRESS, true);
    emit("did-navigate", {}, ADDRESS, 404);
    emit("did-finish-load");
    assert.deepEqual(heard.splice(0), ["ERR_UNEXPECTED (-9)", "HTTP status 404"]);
    // Neither is the fault of the page. Electron gives a load that was broken off without the name of its error.
    emit("did-fail-load", {}, -3, "", ADDRESS, true);
    emit("did-fail-load", {}, -2, "ERR_FAILED", "about:blank", false);
    for (let load = 0; load < 2; load++) {
      emit("did-navigate", {}, ADDRESS, load === 0 ? 200 : -1);
      emit("did-finish-load");
    }
    assert.deepEqual(heard, ["loaded", "show", "loaded"]);
    assert.deepEqual(lines, fails ? [["window.notShown", { error: "Error: the window is gone" }]] : []);
  }
});

test("a text reaches only contents that are still there, and one that cannot be handed over is told", () => {
  const sent: string[] = [];
  const lines: [EventName, object][] = [];
  const log = (event: EventName, fields: object) => void lines.push([event, fields]);
  const window = (destroyed: boolean, fault?: Error): { webContents: Reached } => ({
    webContents: {
      isDestroyed: () => destroyed,
      send: (channel, page, text) => {
        // As Electron's own, which throws for contents that are gone.
        if (destroyed) throw new TypeError("Object has been destroyed");
        if (fault) throw fault;
        sent.push(`${channel} ${page} ${text}`);
      },
    },
  });
  postText(window(false), "main:1", PAGE, "first", log);
  postText(window(true), "w2:1", PAGE, "to a window that is gone", log);
  postText(undefined, "w3:1", PAGE, "to a window that was closed", log);
  postText(window(false, new Error("Render frame was disposed")), "w4:1", PAGE, "lost", log);
  assert.deepEqual(sent, [`utai ${PAGE} first`]);
  assert.deepEqual(lines, [["page.notReached", { view: "w4:1", error: "Error: Render frame was disposed" }]]);
});

test("a clock record goes to a page that is there, and a window that it does not reach is told once", () => {
  const state = { destroyed: false, crashed: false, fails: false };
  const sent: [string, ArrayBuffer][] = [];
  const lines: [EventName, object][] = [];
  const view: ClockView = {
    clockFails: false,
    window: {
      webContents: {
        isDestroyed: () => state.destroyed,
        isCrashed: () => state.crashed,
        send: (channel, record) => {
          // As Electron's own, which throws or complains for contents without a renderer.
          if (state.destroyed || state.crashed || state.fails) throw new Error("Render frame was disposed");
          sent.push([channel, record]);
        },
      },
    },
  };
  const record = new ArrayBuffer(128);
  const send = (times: number) => {
    for (let i = 0; i < times; i++) sendRecord(view, "w2:1", record, (event, fields) => void lines.push([event, fields]));
  };
  send(1);
  assert.equal(sent[0]?.[1], record, "the ArrayBuffer itself, which arrives as one");
  assert.deepEqual(sent.map(([channel]) => channel), ["utai-clock"]);
  state.crashed = true;
  send(2);
  state.crashed = false;
  state.destroyed = true;
  send(2);
  state.destroyed = false;
  assert.deepEqual([sent.length, lines], [1, []], "nothing goes to a page that is gone");
  const line = ["page.notReached", { view: "w2:1", error: "Error: Render frame was disposed" }];
  state.fails = true;
  send(3);
  assert.deepEqual(lines, [line]);
  state.fails = false;
  send(1);
  state.fails = true;
  send(3);
  assert.deepEqual([sent.length, lines], [2, [line, line]], "again after a record that reached the page");
});
