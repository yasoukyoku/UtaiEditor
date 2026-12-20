// SPDX-License-Identifier: GPL-3.0-or-later
// The archive that scripts/pack.js writes: beside the two scripts it holds the hash of the module in native.json, which
// main compares before it loads the module.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import type { TestContext } from "node:test";
import { extractFile, listPackage } from "@electron/asar";
import { writeArchive } from "../scripts/pack.js";

/** A build with the two scripts and an unpacked program with a resources folder, in a folder that goes with the test. */
function folders(t: TestContext): { build: string; folder: string; archive: string; module: string } {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "utai-pack-"));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const build = path.join(root, "build");
  const folder = path.join(root, "program");
  fs.mkdirSync(build);
  fs.mkdirSync(path.join(folder, "resources"), { recursive: true });
  for (const name of ["main.cjs", "preload.cjs"]) fs.writeFileSync(path.join(build, name), `// ${name}\n`);
  return {
    build,
    folder,
    archive: path.join(folder, "resources", "app.asar"),
    module: path.join(folder, "resources", "utai-pipe.node"),
  };
}

test("the archive holds the SHA-256 of the module in native.json, beside the two scripts", async (t) => {
  const { build, folder, archive, module } = folders(t);
  const bytes = Buffer.from("MZ stands in for the module \u0000\xff", "latin1");
  fs.writeFileSync(module, bytes);
  const hash = createHash("sha256").update(bytes).digest("hex");
  assert.equal(await writeArchive(build, folder), hash);
  assert.deepEqual(JSON.parse(extractFile(archive, "native.json").toString("utf8")), { "utai-pipe.node": hash });
  const names = listPackage(archive, { isPack: false }).map((name) => name.replace(/^[\\/]/, ""));
  assert.deepEqual(names.sort(), ["main.cjs", "native.json", "package.json", "preload.cjs"]);
  // The module itself stays beside the archive and is not packed into it.
  assert.deepEqual(fs.readFileSync(module), bytes);
});

test("a program folder without the module is refused before the archive is written", async (t) => {
  const { build, folder, archive, module } = folders(t);
  await assert.rejects(writeArchive(build, folder), { message: "the folder has no resources/utai-pipe.node" });
  // A folder of that name is no module either.
  fs.mkdirSync(module);
  await assert.rejects(writeArchive(build, folder), { message: "the folder has no resources/utai-pipe.node" });
  assert.equal(fs.existsSync(archive), false);
});
