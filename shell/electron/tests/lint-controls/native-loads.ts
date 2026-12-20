// SPDX-License-Identifier: GPL-3.0-or-later
// Native code is loaded only by src/main/native.ts, which compares the module's hash first, and by the loader of the pipe
// tests. Everywhere else in the program and in the tests each of these is refused.
import { createRequire } from "node:module"; // @expect native
import * as modules from "node:module";

declare const require: (name: string) => unknown;

const holder = { exports: {} };
process.dlopen(holder, "x.node"); // @expect native
const { dlopen } = process; // @expect native
const { createRequire: made } = modules; // @expect native
export const madeHere = modules.createRequire(import.meta.url); // @expect native
export const loaded = require("./x.node"); // @expect native
export const loadedTemplate = require(`./x.node`); // @expect native
export const used = [createRequire, dlopen, holder, made];
