// SPDX-License-Identifier: GPL-3.0-or-later
// The log follower against a fake core that reads as core does (docs/dev/logs.md, "Reading"): whole lines, forwards or
// backwards, within the bytes of their JSON form, a line over LOG_LINE_MAX_BYTES cut, the neighbours of a file in its
// chain, one log request at a time.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { TestContext } from "node:test";
import {
  columnsOf,
  EMPTY,
  FOLLOW_MS,
  LogFollower,
  MAX_LINES,
  MAX_TEXT_BYTES,
  runsOf,
} from "../../src/bridge/logFollower.ts";
import type { LogView } from "../../src/bridge/logFollower.ts";
import { ShellError } from "../../src/bridge/rpcClient.ts";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import { LOG_LINE_MAX_BYTES, LOG_READ_MAX_BYTES } from "../../src/generated/protocol/constants.ts";
import type { ErrorObject, LogRead, LogReadResult, LogSource, LogSources } from "../../src/generated/protocol/types.ts";

const RUN = "0123abcd";
const utf8 = new TextEncoder();
const size = (text: string) => utf8.encode(text).length;
/** As core counts a line against maxBytes: its JSON form and a comma. */
const cost = (text: string) => size(JSON.stringify(text)) + 1;
const indexOf = (name: string) => Number(/\.(\d+)\.(?:jsonl|log)$/.exec(name)?.[1]);
const byIndex = (a: string, b: string) => indexOf(a) - indexOf(b);
const chainOfName = (name: string) => name.replace(/\.\d+\.(?:jsonl|log)$/, "");
const failure = (code: string, params: ErrorObject["params"]) => new ShellError({ code, params, englishDetail: "why" });
const fileName = (index: number) => `core.${RUN}.${index}.jsonl`;
/** As core gives a line: one over LOG_LINE_MAX_BYTES comes as its first 1,024 bytes and a cut mark (ASCII here). */
const shown = (text: string) => (size(text) > LOG_LINE_MAX_BYTES ? `${text.slice(0, 1024)} [cut]` : text);

/** A log folder of whole lines and, at the end of a file, bytes without a line end. */
class Folder {
  readonly files = new Map<string, { lines: string[]; unfinished: string }>();

  write(name: string, ...lines: string[]): void {
    const file = this.files.get(name) ?? { lines: [], unfinished: "" };
    file.lines.push(...lines);
    this.files.set(name, file);
  }

  /** One entry for each chain, named by its newest file. */
  sources(): LogSources {
    const chains = new Map<string, LogSource>();
    for (const name of [...this.files.keys()].sort(byIndex)) {
      const [instance = "", run = ""] = name.split(".");
      const files = (chains.get(chainOfName(name))?.files ?? 0) + 1;
      chains.set(chainOfName(name), { source: name, instance, run, kind: "events", files, bytes: 0 });
    }
    return { folder: "logs", run: RUN, sources: [...chains.values()], omitted: 0 };
  }

  read({ source, fromOffset, beforeOffset, maxBytes }: LogRead): LogReadResult {
    const file = this.files.get(source);
    if (file === undefined) throw failure("STORAGE_CANNOT_READ", { path: `logs\\${source}`, os_error: 2 });
    const starts: number[] = [];
    let end = 0;
    for (const line of file.lines) {
      starts.push(end);
      end += size(line) + 1;
    }
    const total = end + size(file.unfinished);
    const lineEnd = (index: number) => (starts[index] ?? end) + size(file.lines[index] ?? "") + 1;
    const budget = Math.min(maxBytes, LOG_READ_MAX_BYTES);
    let used = 0;
    // The first line always comes. Core judges another one by its length in the file first, before it may be cut, and
    // then by its JSON form.
    const take = (index: number, taken: number) => {
      const text = file.lines[index] ?? "";
      if (taken > 0 && used + size(text) + 3 > budget) return false;
      const bytes = cost(shown(text));
      if (taken > 0 && used + bytes > budget) return false;
      used += bytes;
      return true;
    };
    let first: number;
    let last: number;
    if (fromOffset !== undefined) {
      first = starts.findIndex((start) => start >= fromOffset);
      if (first < 0) first = file.lines.length;
      for (last = first; last < file.lines.length && take(last, last - first); last++);
    } else {
      const before = beforeOffset ?? total;
      last = file.lines.findLastIndex((_, index) => lineEnd(index) <= before) + 1;
      for (first = last; first > 0 && take(first - 1, last - first); first--);
    }
    const startOffset = starts[first] ?? end;
    const nextOffset = last > first ? lineEnd(last - 1) : startOffset;
    const eof = last === file.lines.length;
    const chain = [...this.files.keys()].filter((name) => chainOfName(name) === chainOfName(source)).sort(byIndex);
    const previous = chain[chain.indexOf(source) - 1];
    const next = chain[chain.indexOf(source) + 1];
    return {
      startOffset,
      lines: file.lines.slice(first, last).map(shown),
      nextOffset,
      eof,
      unfinishedBytes: eof ? total - nextOffset : 0,
      ...(startOffset === 0 && previous !== undefined ? { previous } : {}),
      ...(eof && next !== undefined ? { next } : {}),
    };
  }
}

const chainOf = (folder: Folder, newest: string) =>
  folder.sources().sources.find((source) => source.source === newest) as LogSource;
/** The places of the lines that are marked as coming after a gap. */
const gaps = (view: LogView) => view.lines.flatMap((line, n) => (line.gap ? [n] : []));

/**
 * A page on a fake core, which refuses a second log request while one is open, as core does. The page stops at the end of
 * the test, so that a page of a failed test does not go on reading.
 */
function page(t: TestContext, folder: Folder) {
  const sent: { method: string; params: unknown }[] = [];
  const held: (() => void)[] = [];
  let open = 0;
  let most = 0;
  let hold = false;
  let failWith: ShellError | null = null;
  const bridge = {
    request: (method: string, params: unknown) => {
      sent.push({ method, params });
      most = Math.max(most, ++open);
      if (open > 1) {
        open--;
        return Promise.reject(failure("IPC_TIMEOUT", { component: "core", timeout_ms: 0 }));
      }
      return new Promise((resolve, reject) => {
        const answer = () => {
          open--;
          try {
            if (failWith !== null) throw failWith;
            resolve(method === "log.sources" ? folder.sources() : folder.read(params as LogRead));
          } catch (error) {
            reject(error);
          }
        };
        if (hold) held.push(answer);
        else setImmediate(answer);
      });
    },
  } as unknown as Pick<ShellBridge, "request">;
  let view: LogView = EMPTY;
  const follower = new LogFollower(bridge, (next) => {
    view = next;
  });
  t.after(() => follower.stop());
  const tick = () => new Promise((resolve) => setImmediate(resolve));
  return {
    follower,
    view: () => view,
    texts: () => view.lines.map((line) => line.text),
    sent,
    /** The most log requests that were open at once. */
    most: () => most,
    /** Waits until no step of the page waits any more. A timer of a page that follows may still run. */
    async settle() {
      for (let turn = 0; view.steps > 0; turn++) {
        assert.ok(turn < 10_000, "the page did not settle");
        await tick();
      }
    },
    /** Answers wait until they are released, or until holding ends. */
    hold(on: boolean) {
      hold = on;
      if (!on) for (const answer of held.splice(0)) setImmediate(answer);
    },
    /** Gives the oldest held answer, once there is one, and waits for what follows from it. */
    async release() {
      for (let turn = 0; turn < 20 && held.length === 0; turn++) await tick();
      held.shift()?.();
      for (let turn = 0; turn < 20; turn++) await tick();
    },
    fail(error: ShellError | null) {
      failWith = error;
    },
  };
}

test("a chain opens at its end, and Earlier walks back over every file to its start, each line once", async (t) => {
  const folder = new Folder();
  const lines = (prefix: string, count: number, width: number) =>
    Array.from({ length: count }, (_, n) => `${prefix} ${String(n).padStart(4, "0")} ${"x".repeat(width)}`);
  // The ring of the chain deleted file 1. File 2 needs two answers, and file 3 has an empty line, characters beyond
  // ASCII, characters that JSON escapes and a line that is longer than an answer may be.
  folder.write(fileName(0), ...lines("zero", 30, 10));
  folder.write(fileName(2), ...lines("two", 400, 300));
  folder.write(fileName(3), "", "音楽 \u{1f3b5}", '"quoted" \\ \t', "y".repeat(70_000), ...lines("three", 50, 40));
  const all = [0, 2, 3].flatMap((index) => folder.files.get(fileName(index))?.lines ?? []);
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(3)));
  await window.settle();
  assert.deepEqual(window.texts(), all.slice(-50), "the end of the newest file");
  let clicks = 0;
  while (window.view().earlier) {
    assert.ok(++clicks < 100);
    window.follower.earlier();
    await window.settle();
  }
  assert.ok(clicks >= 4, `${clicks} answers`);
  assert.deepEqual(window.texts(), all);
  assert.deepEqual(
    [...new Set(window.view().lines.map((line) => line.file))],
    [fileName(0), fileName(2), fileName(3)],
  );
  assert.equal(new Set(window.view().lines.map((line) => line.key)).size, all.length);
  // The first line of file 2 comes after one of file 0: the lines of file 1 are gone.
  assert.deepEqual(gaps(window.view()), [30]);
  assert.equal(window.view().dropped, 0);
  assert.equal(window.most(), 1);
  assert.ok(window.sent.every(({ method }) => method === "log.read"));
  window.follower.earlier();
  await window.settle();
  assert.deepEqual(window.texts(), all, "nothing comes before the start of the chain");
});

test("a page that follows reads on at once while there is more, then once a second, and goes on in the next file", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  const line = (n: number) => `line ${n}`;
  folder.write(fileName(0), ...[1, 2, 3].map(line));
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(0)));
  await window.settle();
  window.follower.follow(true);
  await window.settle();
  assert.equal(window.sent.length, 2, "open, and one look at the end");
  folder.write(fileName(0), line(4), line(5));
  t.mock.timers.tick(FOLLOW_MS - 1);
  await window.settle();
  assert.equal(window.sent.length, 2);
  t.mock.timers.tick(1);
  await window.settle();
  assert.equal(window.sent.length, 3);
  assert.deepEqual(window.texts(), [1, 2, 3, 4, 5].map(line));
  // The log writes two more lines, rolls, and writes into the next file, which ends in bytes without a line end.
  folder.write(fileName(0), line(6), line(7));
  folder.write(fileName(1), line(8), line(9));
  const next = folder.files.get(fileName(1));
  assert.ok(next !== undefined);
  next.unfinished = "line 1";
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), [1, 2, 3, 4, 5, 6, 7, 8, 9].map(line));
  assert.deepEqual(
    window.view().lines.slice(-3).map((each) => each.file),
    [fileName(0), fileName(1), fileName(1)],
  );
  assert.equal(window.view().unfinishedBytes, 6);
  assert.equal(window.sent.length, 5, "the rest of file 0, then file 1 at once");
  // A flood: more than one answer holds, and they are read at once one after the other.
  next.unfinished = "";
  const flood = Array.from({ length: 30_000 }, (_, n) => line(100 + n));
  folder.write(fileName(1), ...flood);
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), flood.slice(-MAX_LINES));
  assert.ok(window.sent.length > 7, `${window.sent.length} requests`);
  assert.equal(window.most(), 1);
  window.follower.follow(false);
  const sent = window.sent.length;
  t.mock.timers.tick(10 * FOLLOW_MS);
  await window.settle();
  assert.equal(window.sent.length, sent, "no more requests once the page stops following");
});

test("a hidden page asks nothing, also when a look waited for its turn, and reads on at once when it is shown", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), "zero");
  folder.write(fileName(1), "a", "b");
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(1)));
  window.follower.follow(true);
  await window.settle();
  const sent = window.sent.length;
  window.follower.visible(false);
  folder.write(fileName(1), "c");
  t.mock.timers.tick(10 * FOLLOW_MS);
  await window.settle();
  assert.equal(window.sent.length, sent);
  window.follower.visible(true);
  await window.settle();
  assert.equal(window.sent.length, sent + 1);
  assert.deepEqual(window.texts(), ["a", "b", "c"]);

  // A look that is due waits behind a request for earlier lines, and the page is hidden before its turn comes.
  window.hold(true);
  window.follower.earlier();
  t.mock.timers.tick(FOLLOW_MS);
  window.follower.visible(false);
  await window.release();
  window.hold(false);
  await window.settle();
  assert.deepEqual(
    window.sent.slice(sent + 1).map(({ params }) => (params as LogRead).source),
    [fileName(0)],
    "the earlier lines only",
  );
  assert.deepEqual(window.texts(), ["zero", "a", "b", "c"]);
});

test("the page holds at most 2,000 lines, always a stretch of the file, and what went out at either end comes back", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  // About 1,600 of these lines fit into one answer.
  const all = Array.from({ length: 4000 }, (_, n) => `line ${String(n).padStart(5, "0")} ${"x".repeat(26)}`);
  folder.write(fileName(0), ...all);
  const window = page(t, folder);
  const stretch = () => {
    const texts = window.texts();
    const first = all.indexOf(texts[0] ?? "");
    assert.ok(texts.length <= MAX_LINES, `${texts.length} lines`);
    assert.deepEqual(texts, all.slice(first, first + texts.length), "a stretch of the file without gaps or repeats");
    return [first, first + texts.length];
  };
  window.follower.open(chainOf(folder, fileName(0)));
  await window.settle();
  assert.equal(stretch()[1], all.length);
  // Down to the start: the page drops its last lines and stops following.
  window.follower.follow(true);
  await window.settle();
  const starts = [stretch()[0] ?? 0];
  while (window.view().earlier) {
    assert.ok(starts.length < 20);
    window.follower.earlier();
    await window.settle();
    starts.push(stretch()[0] ?? 0);
  }
  assert.deepEqual(stretch(), [0, MAX_LINES]);
  assert.equal(window.view().following, false);
  assert.ok(starts.length >= 3 && starts.every((start, n) => n === 0 || start < (starts[n - 1] ?? 0)), `${starts}`);
  // Up to the end again: the page drops its first lines, and Earlier finds them again.
  window.follower.follow(true);
  await window.settle();
  assert.deepEqual(stretch(), [all.length - MAX_LINES, all.length]);
  window.follower.earlier();
  await window.settle();
  const [first = all.length] = stretch();
  assert.ok(first < all.length - MAX_LINES, `${first}`);
  assert.equal(window.most(), 1);
});

test("a failure is shown, the lines stay, and a page that follows goes on once core answers again", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), "a");
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(0)));
  window.follower.follow(true);
  await window.settle();
  const gone = failure("IPC_PEER_GONE", { component: "core" });
  window.fail(gone);
  folder.write(fileName(0), "b");
  for (let look = 0; look < 3; look++) {
    t.mock.timers.tick(FOLLOW_MS);
    await window.settle();
    assert.deepEqual(window.view().failure, gone.error);
    assert.deepEqual(window.texts(), ["a"]);
  }
  window.fail(null);
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.equal(window.view().failure, null);
  assert.deepEqual(window.texts(), ["a", "b"]);
});

test("a chain whose newest file cannot be read is in the failure with its path, and the page lists the folder again", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), "a");
  folder.write(fileName(1), "b");
  const window = page(t, folder);
  window.follower.list();
  await window.settle();
  folder.files.delete(fileName(1));
  window.follower.follow(true);
  window.follower.open(window.view().sources?.sources[0] as LogSource);
  await window.settle();
  assert.deepEqual(
    window.sent.map(({ method }) => method),
    ["log.sources", "log.read", "log.sources"],
  );
  assert.equal(window.view().failure?.code, "STORAGE_CANNOT_READ");
  assert.equal(window.view().failure?.params.path, `logs\\${fileName(1)}`);
  assert.equal(window.view().sources?.sources[0]?.source, fileName(0));
  // The user chooses the chain again; the page does not read a file that the listing no longer names.
  t.mock.timers.tick(10 * FOLLOW_MS);
  await window.settle();
  assert.equal(window.sent.length, 3);
});

test("a page that follows tries an opening again that failed for another reason", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), "a");
  const window = page(t, folder);
  const busy = failure("IPC_TIMEOUT", { component: "core", timeout_ms: 0 });
  // Another window of the shell is reading.
  window.fail(busy);
  window.follower.open(chainOf(folder, fileName(0)));
  await window.settle();
  t.mock.timers.tick(10 * FOLLOW_MS);
  await window.settle();
  assert.equal(window.sent.length, 1, "a page that does not follow waits for the user");
  window.follower.follow(true);
  await window.settle();
  assert.equal(window.sent.length, 2, "it tries at once when it starts to follow");
  assert.deepEqual(window.view().failure, busy.error);
  window.fail(null);
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), ["a"]);
  assert.equal(window.view().failure, null);
  folder.write(fileName(0), "b");
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), ["a", "b"]);
});

test("a page that follows a file which the ring deleted goes on in the next file that is there, after a gap", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), "zero");
  folder.write(fileName(1), "a");
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(1)));
  window.follower.follow(true);
  await window.settle();
  // A flood before the next look: the log writes files 2, 3 and 4, and keeps the first one and the last three.
  folder.write(fileName(1), "b");
  folder.write(fileName(2), "c");
  folder.write(fileName(3), "d");
  folder.write(fileName(4), "e");
  folder.files.delete(fileName(1));
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), ["a", "c", "d", "e"]);
  assert.deepEqual(
    window.view().lines.map((line) => line.gap),
    [false, true, false, false],
  );
  assert.equal(window.view().failure, null);
  assert.equal(window.most(), 1);
  // After the opening: the look at file 1, the listing, the neighbours from the newest file down, then the lines.
  const asked = window.sent.slice(1).map(({ method, params }) => `${method} ${(params as Partial<LogRead>).source ?? ""}`);
  assert.deepEqual(asked, [
    `log.read ${fileName(1)}`,
    "log.sources ",
    `log.read ${fileName(4)}`,
    `log.read ${fileName(3)}`,
    `log.read ${fileName(2)}`,
    `log.read ${fileName(2)}`,
    `log.read ${fileName(3)}`,
    `log.read ${fileName(4)}`,
  ]);
  folder.write(fileName(4), "f");
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), ["a", "c", "d", "e", "f"]);
});

test("Earlier goes on at the next lower file that is there when the ring deleted the one before, after a gap", async (t) => {
  const folder = new Folder();
  folder.write(fileName(0), "zero");
  folder.write(fileName(2), "two");
  folder.write(fileName(3), "three");
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(3)));
  await window.settle();
  // The log rolls on to file 5 and deletes file 2; file 0 stays as the first of the chain.
  folder.files.delete(fileName(2));
  folder.write(fileName(4), "four");
  folder.write(fileName(5), "five");
  window.follower.earlier();
  await window.settle();
  assert.deepEqual(window.texts(), ["zero", "three"]);
  assert.deepEqual(
    window.view().lines.map((line) => line.gap),
    [false, true],
  );
  assert.equal(window.view().earlier, false);
  assert.equal(window.view().failure, null);
  // The first file of the chain is gone as well: nothing is left before the page.
  const lone = new Folder();
  lone.write(fileName(6), "six");
  lone.write(fileName(7), "seven");
  const other = page(t, lone);
  other.follower.open(chainOf(lone, fileName(7)));
  await other.settle();
  lone.files.delete(fileName(6));
  other.follower.earlier();
  await other.settle();
  assert.deepEqual(other.texts(), ["seven"]);
  assert.deepEqual(
    other.view().lines.map((line) => line.gap),
    [true],
  );
  assert.equal(other.view().earlier, false);
});

test("a gap is marked by the indexes of the files, however the page came to them, and comes back with its line", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), "zero");
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(0)));
  window.follower.follow(true);
  await window.settle();
  // The log rolls on to file 8 before the next look, and its ring keeps the first file and the last three. The page
  // follows from file 0 into file 6, the next one that is there.
  for (let index = 1; index <= 8; index++) folder.write(fileName(index), `line ${index}`);
  for (let index = 1; index <= 5; index++) folder.files.delete(fileName(index));
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), ["zero", "line 6", "line 7", "line 8"]);
  assert.deepEqual(gaps(window.view()), [1]);
  // A flood in file 8 pushes those lines out; Earlier brings them back, and the mark with them.
  const flood = Array.from({ length: MAX_LINES }, (_, n) => `flood ${n}`);
  folder.write(fileName(8), ...flood);
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.deepEqual(window.texts(), flood);
  assert.deepEqual(gaps(window.view()), []);
  for (let n = 0; n < 20 && window.view().earlier; n++) {
    window.follower.earlier();
    await window.settle();
  }
  assert.deepEqual(window.texts().slice(0, 5), ["zero", "line 6", "line 7", "line 8", "flood 0"]);
  assert.deepEqual(gaps(window.view()), [1]);
  assert.equal(window.view().failure, null);
});

test("a page that follows waits rather than push out the line that has the focus, and goes on when it leaves", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  const lines = (from: number, count: number) => Array.from({ length: count }, (_, n) => `line ${from + n}`);
  // One answer holds them all.
  folder.write(fileName(0), ...lines(0, MAX_LINES));
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(0)));
  window.follower.follow(true);
  await window.settle();
  // With the focus on the newest line, new lines come and push out the oldest ones.
  window.follower.focus(window.view().lines.at(-1)?.key ?? null);
  folder.write(fileName(0), ...lines(MAX_LINES, 10));
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.equal(window.texts().at(-1), `line ${MAX_LINES + 9}`);
  assert.equal(window.view().paused, false);
  // With the focus on the oldest line, the next lines would push it out: the page waits and asks nothing more.
  const oldest = window.view().lines[0];
  assert.ok(oldest !== undefined);
  window.follower.focus(oldest.key);
  folder.write(fileName(0), ...lines(MAX_LINES + 10, 5));
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  assert.equal(window.view().paused, true);
  assert.equal(window.view().lines[0]?.key, oldest.key);
  assert.equal(window.texts().at(-1), `line ${MAX_LINES + 9}`);
  const sent = window.sent.length;
  t.mock.timers.tick(10 * FOLLOW_MS);
  await window.settle();
  assert.equal(window.sent.length, sent);
  // The focus leaves the lines: the page reads on at once.
  window.follower.focus(null);
  await window.settle();
  assert.equal(window.view().paused, false);
  assert.equal(window.view().following, true);
  assert.equal(window.texts().at(-1), `line ${MAX_LINES + 14}`);
  assert.equal(window.texts().length, MAX_LINES);
});

test("a line gets its columns and its name once, when it comes", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const event = (n: number) =>
    JSON.stringify({ t: `2026-12-22T10:00:0${n}.000+09:00`, lvl: "info", role: "core", evt: `core.e${n}`, msg: `M${n}.` });
  const texts = [event(1), event(2), "not an event", event(3)];
  const folder = new Folder();
  folder.write(fileName(0), ...texts.slice(0, 3));
  const window = page(t, folder);
  let parsed = 0;
  const parse = JSON.parse;
  t.mock.method(JSON, "parse", (text: string, reviver?: Parameters<typeof JSON.parse>[1]) => {
    if (texts.includes(text)) parsed++;
    return parse(text, reviver);
  });
  window.follower.open(chainOf(folder, fileName(0)));
  window.follower.follow(true);
  await window.settle();
  folder.write(fileName(0), event(3));
  for (let look = 0; look < 3; look++) {
    t.mock.timers.tick(FOLLOW_MS);
    await window.settle();
  }
  assert.equal(parsed, 4, "one parse for each line");
  t.mock.restoreAll();
  assert.deepEqual(
    window.view().lines.map(({ columns, name }) => [columns, name]),
    [
      [columnsOf(event(1)), "2026-12-22T10:00:01.000+09:00 info core.e1"],
      [columnsOf(event(2)), "2026-12-22T10:00:02.000+09:00 info core.e2"],
      [null, "not an event"],
      [columnsOf(event(3)), "2026-12-22T10:00:03.000+09:00 info core.e3"],
    ],
  );
  // A chain of text has no columns, and a long line is named by its start.
  window.follower.open({ ...chainOf(folder, fileName(0)), kind: "text" });
  await window.settle();
  assert.deepEqual(
    window.view().lines.map(({ columns, name }) => [columns, name]),
    texts.map((text) => [null, text.length > 80 ? `${text.slice(0, 80)} ...` : text]),
  );
});

test("the page holds at most MAX_TEXT_BYTES of text, and what went out at either end comes back", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), "start");
  const window = page(t, folder);
  window.follower.open(chainOf(folder, fileName(0)));
  window.follower.follow(true);
  await window.settle();
  // Lines of 200,003 characters, which core gives whole, one to an answer; the page keeps two bytes for each character.
  const long = Array.from({ length: 30 }, (_, n) => `${String(n).padStart(2, "0")} ${"x".repeat(200_000)}`);
  folder.write(fileName(0), ...long);
  t.mock.timers.tick(FOLLOW_MS);
  await window.settle();
  const held = () => window.texts().reduce((sum, text) => sum + 2 * text.length, 0);
  const count = Math.floor(MAX_TEXT_BYTES / (2 * (long[0]?.length ?? 1)));
  assert.equal(count, 20);
  assert.deepEqual(window.texts(), long.slice(-count));
  assert.ok(held() <= MAX_TEXT_BYTES, `${held()}`);
  assert.equal(window.view().dropped, 1 + long.length - count);
  for (let n = 0; n < 40 && window.view().earlier; n++) {
    window.follower.earlier();
    await window.settle();
    assert.ok(held() <= MAX_TEXT_BYTES, `${held()}`);
  }
  assert.deepEqual(window.texts(), ["start", ...long.slice(0, count)]);
  assert.equal(window.view().following, false);
});

test("with lines that core cuts, every line comes once, back and forth over the limit of the page", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const cases: [number, (n: number) => boolean][] = [
    [4000, (n) => n % 300 === 150],
    [4000, (n) => n === 2000],
    [2100, (n) => n === 1999],
  ];
  for (const [count, long] of cases) {
    const folder = new Folder();
    // Lines of about 40 bytes, and some over LOG_LINE_MAX_BYTES, which core cuts and judges by their length in the file.
    // With line 2000 cut, the first line on the page at the end is a cut one. With line 1999, the last one at the start
    // is, which a read forwards leaves for its next answer, and the file ends soon after it, so that it stays on the page.
    const all = Array.from({ length: count }, (_, n) =>
      long(n) ? `long ${n} ${"z".repeat(LOG_LINE_MAX_BYTES)}` : `line ${String(n).padStart(5, "0")} ${"x".repeat(26)}`,
    );
    folder.write(fileName(0), ...all);
    const lines = all.map(shown);
    const window = page(t, folder);
    const stretch = () => {
      const texts = window.texts();
      const first = lines.indexOf(texts[0] ?? "");
      assert.ok(texts.length <= MAX_LINES, `${texts.length} lines`);
      assert.deepEqual(texts, lines.slice(first, first + texts.length), "a stretch of the file without gaps or repeats");
      return [first, first + texts.length];
    };
    window.follower.open(chainOf(folder, fileName(0)));
    await window.settle();
    window.follower.follow(true);
    await window.settle();
    for (let n = 0; n < 40 && window.view().earlier; n++) {
      window.follower.earlier();
      await window.settle();
      stretch();
    }
    assert.deepEqual(stretch(), [0, MAX_LINES]);
    window.follower.follow(true);
    await window.settle();
    assert.deepEqual(stretch(), [all.length - MAX_LINES, all.length]);
    for (let n = 0; n < 40 && window.view().earlier; n++) {
      window.follower.earlier();
      await window.settle();
      stretch();
    }
    assert.deepEqual(stretch(), [0, MAX_LINES]);
    window.follower.stop();
  }
});

test("the lines that left the page are counted", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const folder = new Folder();
  folder.write(fileName(0), ...Array.from({ length: 2500 }, (_, n) => `line ${n}`));
  const window = page(t, folder);
  // One answer holds all 2,500 lines.
  window.follower.open(chainOf(folder, fileName(0)));
  await window.settle();
  assert.equal(window.view().dropped, 500);
  folder.write(fileName(0), ...Array.from({ length: 700 }, (_, n) => `more ${n}`));
  window.follower.follow(true);
  await window.settle();
  assert.equal(window.texts().at(-1), "more 699");
  assert.equal(window.view().dropped, 1200);
  // Another chain starts counting again.
  window.follower.open(chainOf(folder, fileName(0)));
  await window.settle();
  assert.equal(window.view().dropped, 1200);
});

test("one request at a time in the order of the steps, and the steps of a chain that was left send nothing", async (t) => {
  const folder = new Folder();
  const audio = `audio.${RUN}.0.jsonl`;
  folder.write(fileName(0), "core");
  folder.write(audio, "audio");
  const window = page(t, folder);
  window.hold(true);
  window.follower.list();
  window.follower.open(chainOf(folder, fileName(0)));
  window.follower.earlier();
  window.follower.list();
  window.follower.open(chainOf(folder, audio));
  assert.equal(window.sent.length, 0, "a step starts on the next turn");
  await window.release();
  await window.release();
  window.hold(false);
  await window.settle();
  assert.deepEqual(
    window.sent.map(({ method, params }) => [method, (params as Partial<LogRead>).source]),
    [
      ["log.sources", undefined],
      ["log.sources", undefined],
      ["log.read", audio],
    ],
  );
  assert.equal(window.most(), 1);
  assert.deepEqual(window.texts(), ["audio"]);
  assert.equal(window.view().steps, 0);
});

test("a line of events shows its columns, and any other line stands as it is", () => {
  const line =
    '{"t":"2026-12-22T10:00:00.000+09:00","lvl":"warn","role":"core","pid":1,"tid":2,"run":"r","evt":"core.x","msg":"M.","f":{}}';
  assert.deepEqual(columnsOf(line), {
    time: "2026-12-22T10:00:00.000+09:00",
    level: "warn",
    role: "core",
    event: "core.x",
    message: "M.",
  });
  for (const other of ["", "not json", "[1]", "null", '{"t":1,"lvl":"info","evt":"a.b"}', `${line.slice(0, 40)} [cut]`]) {
    assert.equal(columnsOf(other), null, other);
  }
});

test("the chains of a listing stand by run, the running one first", () => {
  const chain = (run: string, instance: string): LogSource => ({
    source: `${instance}.${run}.0.jsonl`,
    instance,
    run,
    kind: "events",
    files: 1,
    bytes: 0,
  });
  const sources = [chain(RUN, "core"), chain(RUN, "guardian"), chain("99999999", "core"), chain("11111111", "core")];
  assert.deepEqual(
    runsOf({ folder: "logs", run: RUN, sources, omitted: 0 }).map(({ run, current, chains }) => [run, current, chains.length]),
    [
      [RUN, true, 2],
      ["99999999", false, 1],
      ["11111111", false, 1],
    ],
  );
});
