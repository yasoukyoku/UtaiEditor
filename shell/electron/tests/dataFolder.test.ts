// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { takeDataFolder } from "../src/plain/dataFolder.ts";

/** Takes a folder that another process holds for so many tries, and gives what was done and the answer. */
function take(heldFor: number) {
  const done: string[] = [];
  let tries = 0;
  const refusal = takeDataFolder({
    take: () => {
      tries += 1;
      return tries > heldFor;
    },
    log: (fields) => done.push(JSON.stringify(fields)),
    wait: (ms) => done.push(`${ms} ms`),
  });
  return { done, tries, refusal };
}

test("a folder that nobody holds is taken at once", () => {
  assert.deepEqual(take(0), { done: [], tries: 1, refusal: null });
});

test("a folder that the last run still holds is tried again, with a longer pause each time up to a second", () => {
  const { done, tries, refusal } = take(5);
  const pauses = [200, 400, 800, 1000, 1000];
  assert.deepEqual(
    done,
    pauses.flatMap((ms, index) => [`{"attempt":${index + 1}}`, `${ms} ms`]),
  );
  assert.equal(tries, 6);
  assert.equal(refusal, null);
});

test("a shell that runs on keeps its folder, and the new one gives up after about a minute", () => {
  const { done, tries, refusal } = take(Infinity);
  assert.equal(tries, 61);
  const waited = done.filter((entry) => entry.endsWith(" ms")).reduce((sum, entry) => sum + parseInt(entry, 10), 0);
  assert.equal(waited, 58_400);
  assert.equal(refusal?.exitCode, 1);
  assert.equal(refusal.error.englishDetail, "another shell uses this data folder");
});
