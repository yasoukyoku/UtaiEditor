// SPDX-License-Identifier: GPL-3.0-or-later
// The lyric page's counts and its commands to core, on a fake bridge and made-up events.
import assert from "node:assert/strict";
import { test } from "node:test";
import { ShellError } from "../../src/bridge/rpcClient.ts";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { DocApply, DocChanged } from "../../src/generated/protocol/types.ts";
import { commitsLyric } from "../../src/lyric/commitsLyric.ts";
import { asJson, LyricEntry, START } from "../../test-pages/lyric/lyricEntry.ts";
import type { LyricView } from "../../test-pages/lyric/lyricEntry.ts";
import { CONFIRMING, ENTER, keyDown } from "./events.ts";

const ESCAPE = { code: "Escape", key: "Escape", keyCode: 27 };
/** A letter that the input method takes. */
const TAKEN = { code: "KeyK", key: "Process", keyCode: 229 };

function page(commits: (event: KeyboardEvent) => boolean, answer: (request: DocApply) => Promise<unknown>) {
  const sent: DocApply[] = [];
  const field = { value: "" };
  let view: LyricView = START;
  const request = (method: string, params: DocApply) => {
    assert.equal(method, "doc.apply");
    sent.push(params);
    return answer(params);
  };
  const listeners = new Set<(params: DocChanged) => void>();
  const onNotification = (name: string, listener: (params: DocChanged) => void) => {
    assert.equal(name, "doc.changed");
    listeners.add(listener);
    return () => listeners.delete(listener);
  };
  const bridge = { request, onNotification } as unknown as Pick<ShellBridge, "request" | "onNotification">;
  const entry = new LyricEntry(bridge, commits, (next) => (view = next));
  return {
    entry,
    changed: (params: DocChanged) => listeners.forEach((listener) => listener(params)),
    field,
    sent,
    view: () => view,
    press: (fields: Partial<KeyboardEvent>, focus = true) => entry.keyDown(keyDown(fields), focus ? field : null),
    /** Types a word that the input method composes, and ends the composition with an Enter. */
    compose(text: string) {
      this.press(TAKEN);
      entry.compositionStarted();
      this.press({ ...TAKEN, isComposing: true });
      this.press(CONFIRMING);
      field.value = text;
      entry.textChanged(text);
      entry.compositionEnded();
    },
  };
}
const accepted = async () => ({ revision: 1, committed: true });
/** Lets the requests go that wait for the answer of an earlier one. */
const settled = () => new Promise((done) => setImmediate(done));

test("the Enter after the composition commits once, under the number of its attempt", async () => {
  const lyric = page(commitsLyric, accepted);
  lyric.compose("kanji");
  assert.deepEqual(lyric.view(), {
    attempt: 1,
    compositionsStarted: 1,
    compositionsEnded: 1,
    commits: 0,
    processKeys: 3,
    text: "kanji",
    lastKey: {
      count: 3,
      code: "Enter",
      key: "Process",
      keyCode: 229,
      isComposing: true,
      altKey: false,
      inField: true,
    },
    failure: "none",
  });
  lyric.press(ENTER);
  assert.equal(lyric.view().commits, 1);

  // The commit leaves the text, and Escape empties the field and starts the next attempt.
  assert.equal(lyric.field.value, "kanji");
  lyric.press(ESCAPE);
  assert.equal(lyric.field.value, "");
  assert.deepEqual(lyric.view(), {
    ...START,
    attempt: 2,
    lastKey: { count: 5, ...ESCAPE, isComposing: false, altKey: false, inField: true },
  });

  lyric.compose("pinyin");
  lyric.press(ENTER);
  lyric.press(ENTER);
  await settled();
  const [track, ...commits] = lyric.sent;
  assert.equal(track?.command.op, "track.add");
  assert.equal(track.clientSeq, 0);
  assert.match(String(track.command.targetId), /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
  assert.deepEqual(
    commits,
    [
      [101, "1:kanji"],
      [201, "2:pinyin"],
      [202, "2:pinyin"],
    ].map(([clientSeq, name]) => ({
      clientSeq,
      command: { op: "track.set", targetId: track.command.targetId, fields: { name } },
    })),
  );
});

test("the page adds its track again when another document takes the place of the first", async () => {
  const lyric = page(commitsLyric, accepted);
  // A change within the document leaves the track alone.
  lyric.changed({ revision: 1 });
  lyric.changed({ revision: 2, refetch: true });
  lyric.compose("kanji");
  lyric.press(ENTER);
  await settled();
  lyric.entry.close();
  lyric.changed({ revision: 3, refetch: true });
  const [first, second, commit, ...more] = lyric.sent;
  assert.deepEqual([first, second].map((sent) => sent?.command.op), ["track.add", "track.add"]);
  assert.notEqual(second?.command.targetId, first?.command.targetId);
  assert.deepEqual(commit, {
    clientSeq: 101,
    command: { op: "track.set", targetId: second?.command.targetId, fields: { name: "1:kanji" } },
  });
  assert.deepEqual(more, []);
});

test("the view for a program is ASCII and holds the text all the same", () => {
  // Two kana, and a character of two UTF-16 units.
  const view = { ...START, text: '\u304b\u3064 "\u{20bb7}"' };
  assert.match(asJson(view), /^[ -~]+$/);
  assert.deepEqual(JSON.parse(asJson(view)), view);
});

test("a handler that looks at the code of the key alone commits on the Enter that confirms", () => {
  const lyric = page((event) => event.code === "Enter", accepted);
  lyric.compose("kanji");
  assert.equal(lyric.view().commits, 1);
});

test("an Escape that belongs to the input method starts no attempt", () => {
  const lyric = page(commitsLyric, accepted);
  lyric.field.value = "half";
  lyric.press({ ...ESCAPE, isComposing: true });
  lyric.press({ ...ESCAPE, keyCode: 229 });
  assert.equal(lyric.field.value, "half");
  assert.equal(lyric.view().attempt, 1);
});

test("a key outside the field is counted and does nothing", async () => {
  const lyric = page(commitsLyric, accepted);
  lyric.press({ code: "KeyQ", key: "q", keyCode: 81, altKey: true }, false);
  assert.deepEqual(lyric.view().lastKey, {
    count: 1,
    code: "KeyQ",
    key: "q",
    keyCode: 81,
    isComposing: false,
    altKey: true,
    inField: false,
  });
  lyric.press(ENTER, false);
  lyric.press(ESCAPE, false);
  assert.deepEqual([lyric.view().commits, lyric.view().attempt], [0, 1]);
  await settled();
  assert.equal(lyric.sent.length, 1);
});

test("a commit that core refuses shows why, and so does a page without its track", async () => {
  const error = { code: "DOC_COMMAND_INVALID", params: { op: "track.set" }, englishDetail: "name is too long" };
  const refuse = async (): Promise<never> => {
    throw new ShellError(error);
  };
  const lyric = page(commitsLyric, (request) => (request.clientSeq === 0 ? accepted() : refuse()));
  lyric.press(ENTER);
  await settled();
  assert.equal(lyric.view().failure, "DOC_COMMAND_INVALID: name is too long");

  const without = page(commitsLyric, refuse);
  await settled();
  assert.equal(without.view().failure, "DOC_COMMAND_INVALID: name is too long");
  without.press(ENTER);
  await settled();
  assert.equal(without.sent.length, 1);
});
