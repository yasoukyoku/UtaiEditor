// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { test } from "node:test";
import { createShellBridge } from "../../src/bridge/shellBridge.ts";
import type { ClockReader } from "../../src/generated/protocol/bridge.ts";
import { READINESS_TIMEOUT_MS } from "../../src/generated/protocol/constants.ts";
import type { NotificationMethod } from "../../src/generated/protocol/methods.ts";

/** A bridge, and what the shell tells it. By default the question about the clock ends at once. */
function start(send = (): Promise<void> => Promise.reject(new Error("no shell"))) {
  let deliver: (message: string) => void = () => assert.fail("no receiver");
  const bridge = createShellBridge({
    windowId: "main",
    port: { send, receive: (cb) => (deliver = cb) },
    clock: {} as ClockReader,
    report: () => {},
  });
  const tell = (method: string, params: object) => deliver(JSON.stringify({ jsonrpc: "2.0", method, params }));
  /** Begins to listen, and keeps the state that each message tells. */
  const listen = (name: NotificationMethod) => {
    const heard: string[] = [];
    return { heard, stop: bridge.onNotification(name, (params) => heard.push((params as { state: string }).state)) };
  };
  return { bridge, tell, listen };
}

test("a part of the page that listens later hears at once how the link to core is", () => {
  const { bridge, tell, listen } = start();
  const early = listen("shell.coreLink");
  assert.deepEqual(early.heard, [], "nobody has told it yet");
  tell("shell.coreLink", { state: "starting" });
  tell("shell.coreLink", { state: "up" });
  const late = listen("shell.coreLink");
  assert.deepEqual([early.heard, late.heard], [["starting", "up"], ["up"]]);
  early.stop();
  tell("shell.coreLink", { state: "away" });
  assert.deepEqual([early.heard.length, late.heard, listen("shell.coreLink").heard], [2, ["up", "away"], ["away"]]);

  // Another one is not repeated: it would say again what may be over.
  tell("doc.changed", { revision: 1, refetch: true });
  bridge.onNotification("doc.changed", () => assert.fail("an old message"));
});

test("a window that the shell lost is told once, whenever the page begins to listen", () => {
  const { bridge, tell } = start();
  const listen = () => {
    const heard: string[] = [];
    bridge.onNotification("shell.windowLost", ({ windowId }) => heard.push(windowId));
    return heard;
  };
  const lose = (windowId: string) =>
    tell("shell.windowLost", { windowId, error: { code: "SHELL_WINDOW_FAILED", params: {}, englishDetail: "why" } });
  lose("w2");
  lose("w3");
  const [first, second] = [listen(), listen()];
  assert.deepEqual([first, second], [["w2", "w3"], []]);
  lose("w4");
  assert.deepEqual([first, second, listen()], [["w2", "w3", "w4"], ["w4"], []]);
});

test("the page waits for a window longer than the shell does", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const { bridge } = start(() => Promise.resolve());
  let failure: unknown = null;
  void bridge.windows.open({ kind: "slice", params: {} }).catch((error: unknown) => (failure = error));
  const after = async (ms: number) => {
    t.mock.timers.tick(ms);
    await new Promise((resolve) => setImmediate(resolve));
    return failure;
  };
  assert.equal(await after(READINESS_TIMEOUT_MS + 10_000), null);
  assert.notEqual(await after(READINESS_TIMEOUT_MS), null);
});

test("a part of the page that listens later hears how audio is, and nothing old", () => {
  const { tell, listen } = start();
  const now = () => [...listen("engine.status").heard, ...listen("transport.stateChanged").heard];
  const audio = (state: string) => tell("engine.status", { state });
  const transport = (state: string) => tell("transport.stateChanged", { seq: 1, state, frame: 0, epoch: 1, stops: 0 });
  assert.deepEqual(now(), []);
  tell("shell.coreLink", { state: "up" });
  audio("running");
  transport("playing");
  assert.deepEqual(now(), ["running", "playing"]);
  // Audio starts again. Core says once where the transport stands, and that is so until it says another.
  audio("restarting");
  transport("paused");
  assert.deepEqual(now(), ["restarting", "paused"]);
  audio("down");
  assert.deepEqual(now(), ["down", "paused"]);
  audio("running");
  assert.deepEqual(now(), ["running", "paused"]);
  // When core has gone, nobody knows it.
  tell("shell.coreLink", { state: "away" });
  assert.deepEqual(now(), []);
  tell("shell.coreLink", { state: "up" });
  assert.deepEqual(now(), []);
});
