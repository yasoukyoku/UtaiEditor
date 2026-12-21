// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { accessibilityCall, closedWindowFields, START_MODE } from "../src/plain/accessibility.ts";
import { line } from "../src/plain/log.ts";
import type { Head } from "../src/plain/log.ts";

const HEAD: Head = { time: 0, pid: 7, run: "0123456789abcdef0123456789abcdef", role: "shell" };

test("the shell starts with the basic tree of every page, and the other modes keep their calls", () => {
  assert.equal(START_MODE, "auto");
  assert.deepEqual(accessibilityCall(START_MODE), { kind: "features", features: ["nativeAPIs", "webContents"] });
  // Chromium's complete mode is a call of its own, which turns on four features; off is no call.
  assert.deepEqual(accessibilityCall("on"), { kind: "complete" });
  assert.deepEqual(accessibilityCall("off"), { kind: "none" });
});

test("the last line of a window names the accessibility features read at its close", () => {
  const stats = { sinceQpc: 12, byMethod: {} };
  const read = ["nativeAPIs", "webContents", "inlineTextBoxes"];
  const fields = closedWindowFields("w2", { stats, missedNotifications: 3 }, read);
  assert.deepEqual(fields, { window: "w2", stats, missedNotifications: 3, features: read });
  // A copy: what the engine gave is not kept.
  assert.notEqual(fields.features, read);
  assert.deepEqual(JSON.parse(line(HEAD, "window.closed", fields)).f, {
    window: "w2",
    stats,
    missedNotifications: 3,
    features: read,
  });
  // A window that never had a page, while nothing is on.
  assert.deepEqual(closedWindowFields("main", { stats: null, missedNotifications: 0 }, []), {
    window: "main",
    stats: null,
    missedNotifications: 0,
    features: [],
  });
});
