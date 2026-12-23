// SPDX-License-Identifier: GPL-3.0-or-later
// The two files are made up, and so is what loading the module gives; the answers are those of a fetch.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import test from "node:test";
import { loadModule } from "../src/plain/pipeModule.ts";
import type { ModuleFiles } from "../src/plain/pipeModule.ts";

const BYTES = Buffer.from("a module");
const HASH = createHash("sha256").update(BYTES).digest("hex");
const EXPORTS = { connect: () => "", processStartTime: () => "0" };
const DRIVE = "X:";

/** A program with the right files; `change` replaces some of them. `ran` counts how often native code was loaded. */
function program(change: Partial<ModuleFiles> = {}) {
  const files: ModuleFiles = {
    list: () => Promise.resolve(new Response(JSON.stringify({ "utai-pipe.node": HASH }))),
    file: () => Promise.resolve(new Response(BYTES)),
    run: () => EXPORTS,
    ...change,
  };
  const seen = { ran: 0 };
  const run = () => {
    seen.ran += 1;
    return files.run();
  };
  return { files: { ...files, run }, seen };
}

/** How the shell ends with this program: its exit code, the error's code, the failed check and the detail. */
async function ending(files: ModuleFiles) {
  const loaded = await loadModule(files);
  assert.ok("refusal" in loaded);
  const { error, exitCode } = loaded.refusal;
  return [exitCode, error.code, error.params.check, error.englishDetail];
}

test("the module whose hash the archive holds is loaded", async () => {
  const { files, seen } = program();
  assert.deepEqual(await loadModule(files), { module: EXPORTS });
  assert.equal(seen.ran, 1);
});

test("what was read and differs is a refusal", async () => {
  const other = createHash("sha256").update("another").digest("hex");
  const answer = (text: string) => () => Promise.resolve(new Response(text));
  for (const [change, detail, ran] of [
    [{ file: answer("another") }, `its SHA-256 is ${other}, and native.json of the archive gives ${HASH}`, 0],
    [{ list: answer("{}") }, "native.json of the archive gives no hash for utai-pipe.node", 0],
    [{ run: () => ({}) }, "it has no function connect and no function processStartTime", 1],
  ] as const) {
    const { files, seen } = program(change);
    assert.deepEqual(await ending(files), [
      0x20550001,
      "SHELL_PIN_CHECK_FAILED",
      "module",
      `resources/utai-pipe.node: ${detail}`,
    ]);
    assert.equal(seen.ran, ran);
  }
});

test("what could not be read or loaded was not found wrong, so another start may work", async () => {
  const gone = () => Promise.reject(new Error("net::ERR_ACCESS_DENIED"));
  const busy = () => Promise.resolve(new Response("", { status: 503 }));
  const broken = () => {
    const path = `${DRIVE}\\app\\utai-pipe.node`;
    throw Object.assign(new Error(`The specified module could not be found.\r\n${path}`), { code: "ERR_DLOPEN_FAILED" });
  };
  for (const [change, detail, ran] of [
    [{ list: gone }, "native.json of the archive could not be read: Error: net::ERR_ACCESS_DENIED", 0],
    [{ list: busy }, "native.json of the archive could not be read: status 503", 0],
    [{ file: gone }, "the module could not be read: Error: net::ERR_ACCESS_DENIED", 0],
    [{ file: busy }, "the module could not be read: status 503", 0],
    [{ run: broken }, "it does not load: Error ERR_DLOPEN_FAILED", 1],
  ] as const) {
    const { files, seen } = program(change);
    assert.deepEqual(await ending(files), [
      1,
      "SHELL_WINDOW_FAILED",
      undefined,
      `resources/utai-pipe.node: ${detail}`,
    ]);
    assert.equal(seen.ran, ran);
  }
});
