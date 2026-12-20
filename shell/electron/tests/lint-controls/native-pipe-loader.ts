// SPDX-License-Identifier: GPL-3.0-or-later
// Linted as tests/pipes/native.ts, the loader of the pipe tests: the native loads pass there, and the other rules of the
// pipe tests still hold, as the line that imports Electron shows.
import "electron"; // @expect electron
import { createRequire } from "node:module";
import * as modules from "node:module";

declare const require: (name: string) => unknown;

const holder = { exports: {} };
process.dlopen(holder, "x.node");
const { dlopen } = process;
export const madeHere = modules.createRequire(import.meta.url);
export const loaded = require("./x.node");
export const byModule = module.require("./x.node");
export const used = [createRequire, dlopen, holder];
