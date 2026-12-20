// SPDX-License-Identifier: GPL-3.0-or-later
// The loader of the pipe tests: it loads the Node-API module of crates/utai-pipe-node as cargo builds it, which plain
// Node takes as the program of Electron does. Besides src/main/native.ts this is the only file that loads native code.
import assert from "node:assert/strict";
import type { PipeModule } from "../../src/plain/pipeOpen.ts";

/** The modules loaded so far, by file. */
const loaded = new Map<string, PipeModule>();

/** The module in this file, loaded once in this process. */
export function pipeModule(file: string): PipeModule {
  const known = loaded.get(file);
  if (known !== undefined) return known;
  const holder = { exports: {} as Partial<PipeModule> };
  process.dlopen(holder, file);
  const { connect, processStartTime } = holder.exports;
  assert.ok(typeof connect === "function" && typeof processStartTime === "function", `${file} is not the pipe module`);
  const module = { connect, processStartTime };
  loaded.set(file, module);
  return module;
}
