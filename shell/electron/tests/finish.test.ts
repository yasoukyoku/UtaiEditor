// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { finish } from "../src/plain/finish.ts";

test("the line comes first, then the link, then the exit, whatever throws", () => {
  for (const failing of [[], ["line"], ["link"], ["line", "link"]]) {
    const done: string[] = [];
    const step = (name: string) => () => {
      done.push(name);
      if (failing.includes(name)) throw new Error(name);
    };
    finish(step("line"), step("link"), step("exit"));
    assert.deepEqual(done, ["line", "link", "exit"], `failing: ${failing}`);
  }
});
