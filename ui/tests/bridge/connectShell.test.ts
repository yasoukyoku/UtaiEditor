// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { test } from "node:test";
import { connectShell, readIdentity } from "../../src/bridge/connectShell.ts";

test("a window reads its id, kind and parameters from its address", () => {
  // As the shell writes it (shell/tauri/src/pages.rs): form encoding, with a plus sign for a space.
  const query = "?window=w2&kind=mixer&params=%7B%22name%22%3A%22a+%26+b%22%2C%22n%22%3A1%7D";
  assert.deepEqual(readIdentity(query), { windowId: "w2", kind: "mixer", params: { name: "a & b", n: 1 } });
  assert.deepEqual(readIdentity("?window=main"), { windowId: "main", kind: "", params: {} });
  assert.throws(() => readIdentity("?kind=mixer"), /no window id/);
  assert.throws(() => readIdentity("?window=w2&params=%5B1%5D"), /IPC_FRAME_MALFORMED/);
});

test("there is no shell in a plain browser", () => {
  assert.equal(connectShell(), null);
});
