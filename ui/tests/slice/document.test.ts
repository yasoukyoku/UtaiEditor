// SPDX-License-Identifier: GPL-3.0-or-later
// What the slice test page says about the document and its file, with the texts that users read, and what the user can
// choose while there is none. DocumentPanel.tsx only draws this state.
import assert from "node:assert/strict";
import { test } from "node:test";
import { errorCodes } from "../../src/generated/error-codes.ts";
import type { DocSetAside, ErrorObject } from "../../src/generated/protocol/types.ts";
import { followDocument, isClosed, notice, OPENING } from "../../test-pages/slice/document.ts";
import type { DocumentState } from "../../test-pages/slice/document.ts";
import { LANGUAGES } from "../../test-pages/slice/language.ts";
import { coded, fakeBridge, TEXTS } from "./bridge.ts";

const path = "<data root>\\recovery\\document.utai-journal";
const held = coded("STORAGE_CANNOT_READ", { path, os_error: 32 });
const corrupt = coded("STORAGE_CORRUPT", { path });
const notReplayed = (before: boolean) => coded("JOURNAL_NOT_REPLAYED", { path, starts: 2, before });
const slow = coded("IPC_TIMEOUT", { component: "shell", timeout_ms: 5000 });
const gone = coded("IPC_PEER_GONE", { component: "core" });
const refetch = { revision: 0, refetch: true };

/** A window with a bridge whose answers the test gives. */
function start() {
  const fake = fakeBridge();
  let state: DocumentState = OPENING;
  let shown = 0;
  const followed = followDocument(fake.bridge, (next) => {
    state = next;
    shown++;
  });
  return {
    ...fake,
    ...followed,
    state: () => state,
    shown: () => shown,
    answerRead: (revision: number, setAside?: DocSetAside) =>
      fake.answer("doc.getSnapshot", {}, { revision, tracks: [], ...(setAside && { setAside }) }),
    failRead: (error: ErrorObject) => fake.fail("doc.getSnapshot", {}, error),
    endRecover: (choice: string, error?: ErrorObject) =>
      error === undefined ? fake.answer("doc.recover", { choice }, { revision: 0 }) : fake.fail("doc.recover", { choice }, error),
  };
}

/** The window of a core that has no document. */
async function closed(error = held) {
  const window = start();
  await window.failRead(error);
  return window;
}

test("a window says nothing while all is well, and follows the revision", async () => {
  const window = start();
  assert.deepEqual([window.shown(), notice(OPENING, TEXTS.en)], [0, []]);
  window.notify("doc.changed", { revision: 3 });
  assert.equal(window.state().revision, null, "the snapshot that is on its way has it");
  await window.answerRead(3);
  window.notify("doc.changed", { revision: 4 });
  assert.deepEqual(window.state(), { ...OPENING, revision: 4 });
  assert.deepEqual(notice(window.state(), TEXTS.en), []);
  assert.equal(window.waiting(), 0);
  window.stop();
  assert.equal(window.listening(), 0);
});

test("another document is read again, and the old one stays on show until the answer, whatever its revision is", async () => {
  const window = start();
  await window.answerRead(7);
  window.notify("doc.changed", { revision: 2, refetch: true });
  assert.equal(window.state().revision, 7);
  await window.answerRead(2);
  assert.equal(window.state().revision, 2);
});

test("while the document is opened a window says only that, and goes on asking until it knows", async () => {
  const window = start();
  for (let n = 0; n < 2; n++) {
    await window.failRead(slow);
    for (const language of LANGUAGES) {
      const text = TEXTS[language];
      assert.deepEqual(notice(window.state(), text), [text("document-opening"), text("document-opening.action")]);
    }
    assert.ok(!isClosed(window.state()), "there is nothing to choose yet");
  }
  // Core tells nobody that a try ended like the one before, so its answer to the window must be enough.
  await window.failRead(held);
  assert.ok(isClosed(window.state()));
  assert.equal(window.waiting(), 0);

  const full = start();
  await full.failRead(coded("IPC_TIMEOUT", { component: "core", timeout_ms: 0 }));
  assert.equal(full.waiting(), 0, "a core that answers at once is not asked again and again");
  full.notify("doc.changed", refetch);
  await full.answerRead(1);
  assert.equal(full.state().revision, 1);
});

test("without a document each language says why, that no work is lost and what the user can do", async () => {
  const cannotRead = (os_error: number, of = path) => coded("STORAGE_CANNOT_READ", { path: of, os_error });
  const lock = "<data root>\\recovery\\lock";
  const { JOURNAL_NOT_REPLAYED, STORAGE_CANNOT_READ, STORAGE_CORRUPT } = errorCodes;
  for (const [error, id, after] of [
    [held, STORAGE_CANNOT_READ.fluentId, ["document-held", "document-closed", "document-closed.action"]],
    [cannotRead(5, lock), STORAGE_CANNOT_READ.fluentId, ["document-held", "document-closed", "document-closed.action"]],
    [corrupt, STORAGE_CORRUPT.fluentId, ["document-closed", "document-closed.action"]],
    // The third choice is named only where core can do it.
    [notReplayed(true), JOURNAL_NOT_REPLAYED.fluentId, ["document-without-last", "document-closed"]],
    [notReplayed(false), JOURNAL_NOT_REPLAYED.fluentId, ["document-closed"]],
    // Here the general words would send the user the wrong way.
    [cannotRead(2), "document-gone", ["document-held", "document-closed"]],
    [cannotRead(32, lock), "document-running", ["document-held", "document-closed"]],
    [coded("STORAGE_FORMAT_NEWER", { path, format: 2 }), "document-newer", ["document-closed"]],
  ] as const) {
    const window = await closed(error);
    assert.ok(isClosed(window.state()));
    for (const language of LANGUAGES) {
      const text = TEXTS[language];
      const lines = notice(window.state(), text);
      assert.deepEqual(lines, [id, `${id}.action`, ...after].map((each) => text(each, error.params)));
      assert.ok(lines[0]?.includes(String(error.params.path)), lines[0]);
      assert.doesNotMatch(lines.join(), /[{}]/, `${language} ${error.code}`);
    }
    // Core has got hold of the file, by itself or because another window asked for it.
    window.notify("doc.changed", refetch);
    await window.answerRead(5);
    assert.deepEqual(window.state(), { ...OPENING, revision: 5 });
    // And it can lose it again.
    window.notify("doc.changed", refetch);
    await window.failRead(error);
    assert.deepEqual(window.state(), { ...OPENING, error });
  }
});

test("each thing that can become of the file has words of its own, which name the file", async () => {
  const keptAs = `${path}.kept-1`;
  const cases: [DocSetAside, string][] = [
    [{ reason: "damaged", path, keptAs, detail: "d" }, "document-damaged"],
    [{ reason: "damaged", path, detail: "d" }, "document-damaged-held"],
    [{ reason: "altered", path, keptAs, detail: "d" }, "document-altered"],
    [{ reason: "replaced", path, keptAs, detail: "d" }, "document-replaced"],
    [{ reason: "before", path, keptAs, detail: "d" }, "document-before"],
    [{ reason: "new", path, keptAs, detail: "d" }, "document-new"],
  ];
  for (const language of LANGUAGES) {
    const text = TEXTS[language];
    const seen = new Set<string>();
    for (const [setAside, id] of cases) {
      const window = start();
      await window.answerRead(5, setAside);
      const lines = notice(window.state(), text);
      assert.deepEqual(lines, [id, `${id}.action`].map((each) => text(each, { path, kept_as: keptAs })));
      assert.ok(lines[0]?.includes(setAside.keptAs ?? path), lines[0]);
      assert.doesNotMatch(lines.join(), /[{}]/, `${language} ${id}`);
      seen.add(lines.join());
      // A later change can make the damaged file go to its new name.
      window.notify("doc.changed", { revision: 6, refetch: true });
      await window.answerRead(6);
      assert.deepEqual(notice(window.state(), text), []);
    }
    assert.equal(seen.size, cases.length);
  }
});

test("the texts about the document have no words of the inner parts of UtaiEditor", () => {
  const inner = /journal|process|component|ジャーナル|プロセス|コンポーネント|日志(?!文件)|进程|组件/i;
  const errors = ["opening", "gone", "newer", "running", "closed"];
  const states = [...errors, "damaged", "damaged-held", "altered", "replaced", "before", "new"];
  const alone = ["held", "without-last", "not-begun", "no-before"];
  for (const id of [...alone, ...states, ...states.map((each) => `${each}.action`)]) {
    for (const language of LANGUAGES) {
      const words = TEXTS[language](`document-${id}`, { path: "", format: 2, kept_as: "" });
      assert.doesNotMatch(words, inner, words);
    }
  }
});

test("a new document needs a yes, and no choice is sent before it", async () => {
  const window = await closed(corrupt);
  window.press("new");
  assert.deepEqual([window.state().asking, window.waiting()], [true, 0]);
  window.press("no");
  assert.deepEqual([window.state().asking, window.waiting()], [false, 0]);
  window.press("new");
  window.press("yes");
  assert.deepEqual([window.state().asking, window.state().asked], [false, "new"]);
  // The window reads also if doc.changed gets lost.
  await window.endRecover("new");
  const setAside = { reason: "new", path, keptAs: `${path}.kept-1`, detail: "d" } as const;
  await window.answerRead(0, setAside);
  assert.deepEqual(window.state(), { ...OPENING, revision: 0, setAside });
});

test("the document without its last changes comes at once, or the window says why not", async () => {
  const window = await closed(notReplayed(true));
  // Core found that there is nothing to leave out, and does not offer it again.
  window.press("before");
  assert.deepEqual([window.state().asked, window.waiting()], ["before", 1]);
  await window.endRecover("before", notReplayed(false));
  await window.failRead(notReplayed(false));
  const { fluentId } = errorCodes.JOURNAL_NOT_REPLAYED;
  for (const language of LANGUAGES) {
    const text = TEXTS[language];
    const ids = ["document-no-before", fluentId, `${fluentId}.action`, "document-closed"];
    assert.deepEqual(
      notice(window.state(), text),
      ids.map((id) => text(id, notReplayed(false).params)),
    );
  }

  const other = await closed(notReplayed(true));
  other.press("before");
  await other.endRecover("before");
  const setAside = { reason: "before", path, keptAs: `${path}.kept-1`, detail: "d" } as const;
  await other.answerRead(6, setAside);
  assert.deepEqual(other.state(), { ...OPENING, revision: 6, setAside });
});

test("a question that the user has not answered goes when core has another answer", async () => {
  const window = await closed();
  window.press("new");
  window.notify("doc.changed", refetch);
  await window.answerRead(3);
  assert.ok(!window.state().asking);
  window.press("new");
  window.notify("doc.changed", refetch);
  await window.failRead(corrupt);
  assert.ok(!window.state().asking);
});

test("a new document that core did not begin is said until the next choice or the next document", async () => {
  const { fluentId } = errorCodes.JOURNAL_NOT_KEPT;
  const cannotRead = errorCodes.STORAGE_CANNOT_READ.fluentId;
  const closing = ["document-closed", "document-closed.action"];
  for (const [before, refused, ids] of [
    // The file cannot be kept, and why there is no document is another matter.
    [
      corrupt,
      coded("JOURNAL_NOT_KEPT", { path, os_error: 32 }),
      [fluentId, `${fluentId}.action`, "error-storage-corrupt", "error-storage-corrupt.action", ...closing],
    ],
    // Core could not even look at it, for the reason that is on show already. Nothing is said twice.
    [held, held, ["document-not-begun", cannotRead, `${cannotRead}.action`, "document-held", ...closing]],
  ] as const) {
    const window = await closed(before);
    const refuse = async () => {
      window.press("new");
      window.press("yes");
      await window.endRecover("new", refused);
      await window.failRead(before);
      assert.deepEqual(window.state(), { ...OPENING, error: before, refused });
    };
    await refuse();
    for (const language of LANGUAGES) {
      const text = TEXTS[language];
      assert.deepEqual(notice(window.state(), text), ids.map((id) => text(id, refused.params)));
    }
    window.press("again");
    assert.deepEqual([window.state().asked, window.state().refused], ["again", null]);
    await window.endRecover("again", before);
    await window.failRead(before);
    assert.deepEqual(window.state(), { ...OPENING, error: before });
    await refuse();
    window.notify("doc.changed", refetch);
    await window.answerRead(1);
    assert.deepEqual(window.state(), { ...OPENING, revision: 1 });
  }
});

test("after a choice the window asks core how it is now, whatever the answer was", async () => {
  // Core may still be at it, or it has a document already, which makes the request invalid.
  for (const error of [corrupt, slow, gone, coded("IPC_FRAME_MALFORMED", { component: "shell" })]) {
    for (const choice of ["again", "before", "new"] as const) {
      const window = await closed();
      window.press(choice === "new" ? "yes" : choice);
      await window.endRecover(choice, error);
      assert.equal(window.state().refused, choice !== "again" && error === corrupt ? corrupt : null);
      await window.answerRead(2);
      assert.deepEqual(window.state(), { ...OPENING, revision: 2 });
    }
  }
});

test("a window that could not ask core asks again when core is there, and only then", async () => {
  // Neither says that there is no document, so there is nothing to choose.
  const versions = { component: "core", expected_version: "1.13", actual_version: "1.12" };
  for (const error of [gone, coded("PROTOCOL_VERSION_MISMATCH", versions)]) {
    const window = await closed(error);
    assert.ok(!isClosed(window.state()));
    assert.equal(notice(window.state(), TEXTS.en).length, 2);
    assert.equal(window.waiting(), 0);
    window.notify("engine.status", {});
    await window.answerRead(4);
    window.notify("engine.status", {});
    assert.deepEqual([window.waiting(), window.state().revision], [0, 4]);
  }
});

test("a window that is gone shows nothing any more and asks no more", async () => {
  const window = start();
  window.stop();
  await window.failRead(slow);
  assert.deepEqual([window.shown(), window.waiting()], [0, 0]);
});
