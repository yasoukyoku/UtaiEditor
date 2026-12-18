// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { postText, setUpContents } from "../src/plain/contents.ts";
import type { Contents, Reached } from "../src/plain/contents.ts";
import { windowAddress } from "../src/plain/files.ts";
import type { EventName } from "../src/plain/log.ts";

const ADDRESS = windowAddress({ number: 1, kind: "main", params: "{}" });
const PAGE = "5f0c6a52-2d4e-4f7b-9a43-0d2b8f61c7e9";

type Listener = (event: { readonly url: string; preventDefault(): void }) => void;

/** Contents that write down what is done to them, in order, and keep what they are given. */
function recorded() {
  const done: string[] = [];
  const listeners = new Map<string, Listener>();
  let finished = () => {};
  let opening: Parameters<Contents["setWindowOpenHandler"]>[0] = () => assert.fail("no handler");
  const contents: Contents = {
    setAudioMuted: (muted) => void done.push(`setAudioMuted ${muted}`),
    setWebRTCIPHandlingPolicy: (policy) => void done.push(`setWebRTCIPHandlingPolicy ${policy}`),
    once: (event, listener) => {
      done.push(`once ${event}`);
      finished = listener;
    },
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
  return { contents, done, listeners, lines, log, finish: () => finished(), open: (url: string) => opening({ url }) };
}

test("a window's contents are muted, kept off UDP and guarded before their first page loads", () => {
  const { contents, done, log } = recorded();
  setUpContents(contents, ADDRESS, () => {}, log);
  assert.equal(done.at(-1), `loadURL ${ADDRESS}`, "the first page is loaded last, and once");
  assert.deepEqual(done.slice(0, -1).sort(), [
    "on will-frame-navigate",
    "on will-prevent-unload",
    "on will-redirect",
    "once did-finish-load",
    "setAudioMuted true",
    "setWebRTCIPHandlingPolicy disable_non_proxied_udp",
    "setWindowOpenHandler",
  ]);
});

test("a page cannot leave the UI, open a window of its own or keep its window open", () => {
  const { contents, listeners, lines, log, open } = recorded();
  setUpContents(contents, ADDRESS, () => {}, log);
  const prevented: string[] = [];
  const event = (url: string) => ({ url, preventDefault: () => void prevented.push(url) });
  listeners.get("will-frame-navigate")?.(event(ADDRESS));
  listeners.get("will-frame-navigate")?.(event("https://example.com/"));
  listeners.get("will-redirect")?.(event("utai-ui://app/other.html"));
  listeners.get("will-prevent-unload")?.(event(""));
  assert.deepEqual(open("https://example.org/"), { action: "deny" });
  assert.deepEqual(prevented, ["https://example.com/", "utai-ui://app/other.html", ""]);
  assert.deepEqual(lines, [
    ["window.navigationBlocked", { url: "https://example.com/" }],
    ["window.navigationBlocked", { url: "utai-ui://app/other.html" }],
    ["window.popupBlocked", { url: "https://example.org/" }],
  ]);
});

test("a window is shown when its first page has loaded, and one that cannot be shown is told", () => {
  for (const fails of [false, true]) {
    const { contents, lines, log, finish } = recorded();
    let shown = 0;
    const show = () => {
      shown += 1;
      if (fails) throw new Error("the window is gone");
    };
    setUpContents(contents, ADDRESS, show, log);
    assert.equal(shown, 0, "not before the page has loaded");
    finish();
    assert.equal(shown, 1);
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
