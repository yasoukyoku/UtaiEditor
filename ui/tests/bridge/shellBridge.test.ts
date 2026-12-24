// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { test } from "node:test";
import { createShellBridge } from "../../src/bridge/shellBridge.ts";
import type { ClockReader } from "../../src/generated/protocol/bridge.ts";
import type { CoreLink } from "../../src/generated/protocol/types.ts";

test("a part of the page that listens later hears at once how the link to core is", () => {
  let deliver: (message: string) => void = () => assert.fail("no receiver");
  const bridge = createShellBridge({
    windowId: "main",
    // The question about the clock ends at once.
    port: { send: () => Promise.reject(new Error("no shell")), receive: (cb) => (deliver = cb) },
    clock: {} as ClockReader,
    report: () => {},
  });
  const tell = (method: string, params: object) => deliver(JSON.stringify({ jsonrpc: "2.0", method, params }));
  const listen = () => {
    const heard: CoreLink["state"][] = [];
    return { heard, stop: bridge.onNotification("shell.coreLink", ({ state }) => heard.push(state)) };
  };
  const early = listen();
  assert.deepEqual(early.heard, [], "nobody has told it yet");
  tell("shell.coreLink", { state: "starting" });
  tell("shell.coreLink", { state: "up" });
  const late = listen();
  assert.deepEqual([early.heard, late.heard], [["starting", "up"], ["up"]]);
  early.stop();
  tell("shell.coreLink", { state: "away" });
  assert.deepEqual([early.heard.length, late.heard, listen().heard], [2, ["up", "away"], ["away"]]);

  // Another one is not repeated: it would say again what may be over.
  tell("doc.changed", { revision: 1, refetch: true });
  bridge.onNotification("doc.changed", () => assert.fail("an old message"));
});
