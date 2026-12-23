// SPDX-License-Identifier: GPL-3.0-or-later
// Time is made up.
import assert from "node:assert/strict";
import test, { afterEach, beforeEach, mock } from "node:test";
import { finish } from "../src/plain/finish.ts";

const LAST_WORDS_MS = 1000;

beforeEach(() => mock.timers.enable({ apis: ["setTimeout"] }));
afterEach(() => mock.timers.reset());

/** Runs the end with steps that write down that they ran; those in `failing` throw then. `sayLast` gets `said`. */
function ending(sayLast: (said: () => void) => void, failing: readonly string[] = []): string[] {
  const done: string[] = [];
  const step = (name: string) => () => {
    done.push(name);
    if (failing.includes(name)) throw new Error(name);
  };
  finish({
    writeLines: step("lines"),
    closeLink: step("link"),
    sayLast: (said) => {
      step("last words")();
      sayLast(said);
    },
    exit: step("exit"),
  });
  return done;
}

test("the lines come first, then the link, the last words and the exit, whatever throws", () => {
  const steps = ["lines", "link", "last words"];
  for (const failing of [[], ["lines"], ["link"], ["last words"], ["lines", "link"], steps]) {
    assert.deepEqual(ending((said) => said(), failing), [...steps, "exit"], `failing: ${failing}`);
  }
});

test("the exit waits for the last words, but not longer than a second, and comes once", () => {
  let said = () => {};
  const left = ending((leave) => (said = leave));
  mock.timers.tick(LAST_WORDS_MS - 1);
  assert.equal(left.at(-1), "last words");
  said();
  assert.equal(left.at(-1), "exit");
  mock.timers.tick(LAST_WORDS_MS);
  said();
  assert.equal(left.filter((step) => step === "exit").length, 1);

  const stuck = ending(() => {});
  mock.timers.tick(LAST_WORDS_MS - 1);
  assert.equal(stuck.at(-1), "last words");
  mock.timers.tick(1);
  assert.equal(stuck.at(-1), "exit");
});
