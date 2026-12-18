// SPDX-License-Identifier: GPL-3.0-or-later
// None of these tests passes, on purpose: tools/ci/run_shell_electron.py runs this file to show that its unit test
// step would notice each of them. With only the last three, node --test ends with status 0.
import assert from "node:assert/strict";
import test, { describe } from "node:test";

test("failed", () => {
  assert.fail("on purpose");
});

test("cancelled", { timeout: 10 }, () => new Promise((resolve) => setTimeout(resolve, 100)));

test("skipped", { skip: true }, () => {});

test("todo", { todo: true }, () => {
  assert.fail("on purpose");
});

// Node counts neither this suite nor its test as skipped.
describe.skip("suite", () => {
  test("in a skipped suite", () => {});
});
