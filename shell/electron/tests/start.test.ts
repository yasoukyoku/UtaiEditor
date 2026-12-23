// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { Start } from "../src/plain/start.ts";

test("only the steps of the start have a time", () => {
  const start = new Start();
  assert.equal(start.open, "preparation");
  start.enter("engine");
  assert.equal(start.open, "engine");
  assert.deepEqual(start.stamp({}, 400, "window"), { sinceFirstLineMs: 400 });
  assert.deepEqual(start.stamp({ window: "main" }, 1200, "page"), { window: "main", sinceFirstLineMs: 1200 });
  assert.equal(start.open, "page");
  assert.deepEqual(start.stamp({}, 1300, null), { sinceFirstLineMs: 1300 });
  // The main window is on the screen. A window that opens later is no step of the start.
  assert.deepEqual(start.stamp({ window: "w2" }, 9000, "page"), { window: "w2" });
  start.enter("engine");
  assert.equal(start.open, null);
});
