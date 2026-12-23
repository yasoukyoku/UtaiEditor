// SPDX-License-Identifier: GPL-3.0-or-later
// The handler of a lyric field on made-up key events, in the forms in which an engine gives an Enter.
import assert from "node:assert/strict";
import { test } from "node:test";
import { commitsLyric } from "../../src/lyric/commitsLyric.ts";
import { ENTER, keyDown } from "./events.ts";

test("a plain Enter commits, that of the number pad too", () => {
  assert.equal(commitsLyric(keyDown(ENTER)), true);
  assert.equal(commitsLyric(keyDown({ ...ENTER, code: "NumpadEnter" })), true);
});

test("an Enter during a composition does not commit", () => {
  assert.equal(commitsLyric(keyDown({ ...ENTER, isComposing: true })), false);
});

test("an Enter with the key code 229 does not commit, also when the composition has ended before it", () => {
  assert.equal(commitsLyric(keyDown({ ...ENTER, keyCode: 229 })), false);
});

test("the repeat of an Enter that is held down does not commit", () => {
  assert.equal(commitsLyric(keyDown({ ...ENTER, repeat: true })), false);
});

test("a key that the engine names Process does not commit, whatever else the event says", () => {
  for (const isComposing of [false, true]) {
    for (const keyCode of [13, 229]) {
      assert.equal(commitsLyric(keyDown({ ...ENTER, key: "Process", keyCode, isComposing })), false);
    }
  }
});

test("another key does not commit", () => {
  assert.equal(commitsLyric(keyDown({ code: "KeyA", key: "a", keyCode: 65 })), false);
});
