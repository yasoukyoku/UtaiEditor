// SPDX-License-Identifier: GPL-3.0-or-later
// Linted as src/main/native.ts, the loader of the program: the native loads pass there, and the other rules of src still
// hold, as the line that imports fs shows.
import "node:fs"; // @expect rule6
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
