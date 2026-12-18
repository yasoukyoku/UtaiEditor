// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { open } from "../src/plain/opening.ts";
import type { Opening } from "../src/plain/opening.ts";

/** Steps that write down what main does, in order; `change` replaces some of them. */
function steps(change: Partial<Opening> = {}) {
  const done: string[] = [];
  const opening: Opening = {
    find: () => Promise.resolve(true),
    ended: () => false,
    openMain: () => done.push("openMain"),
    startLink: () => done.push("startLink"),
    refuse: ({ error, exitCode }) => done.push(`refuse ${error.code} ${exitCode} ${error.englishDetail}`),
    ...change,
  };
  return { done, opening };
}

test("the main window opens, and only then the link starts", async () => {
  const { done, opening } = steps();
  await open(opening);
  assert.deepEqual(done, ["openMain", "startLink"]);
});

test("main that has ended while the page was read opens nothing and refuses nothing more", async () => {
  for (const found of [true, false]) {
    let over = false;
    const { done, opening } = steps({
      find: () => {
        over = true;
        return Promise.resolve(found);
      },
      ended: () => over,
    });
    await open(opening);
    assert.deepEqual(done, [], `found ${found}`);
  }
});

test("missing pages are refused, and core hears nothing", async () => {
  const { done, opening } = steps({ find: () => Promise.resolve(false) });
  await open(opening);
  assert.deepEqual(done, ["refuse SHELL_WINDOW_FAILED 1 the pages of the UI are missing"]);
});

test("a main window that cannot be made is a failure of the window, and core hears nothing", async () => {
  const { done, opening } = steps({
    openMain: () => {
      throw new Error("no window");
    },
  });
  await open(opening);
  assert.deepEqual(done, ["refuse SHELL_WINDOW_FAILED 1 window: Error: no window"]);
});
