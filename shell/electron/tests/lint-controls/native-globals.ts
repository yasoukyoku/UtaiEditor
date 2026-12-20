// SPDX-License-Identifier: GPL-3.0-or-later
// The free require and module of CommonJS load any file under any name, also through a member or an alias, and a
// computed name hides createRequire from a rule that looks for its name. Each of these is refused wherever native code
// is; here require is the global one, as in the program and the tests, which declare no require of their own.
import * as modules from "node:module";

export const byModule = module.require("./x.node"); // @expect native
export const byCall = require.call(undefined, "./x.node"); // @expect native
const alias = require; // @expect native
export const byAlias = alias("./x.node");
export const computed = modules["createRequire"](import.meta.url); // @expect native
const { ["createRequire"]: made } = modules; // @expect native
export const used = [made];
