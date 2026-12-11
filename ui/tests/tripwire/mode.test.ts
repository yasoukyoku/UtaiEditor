// SPDX-License-Identifier: GPL-3.0-or-later
// Which builds make the tripwire throw (UI lint rule 11: development and test builds throw, release builds report).
import assert from "node:assert/strict";
import { test } from "node:test";
import { strictFor } from "../../src/tripwire/mode.ts";

test("only a production build in production mode is lenient", () => {
  assert.equal(strictFor({ DEV: false, MODE: "production" }), false);
});

test("the development server, a development-mode build and every other mode throw", () => {
  assert.equal(strictFor({ DEV: true, MODE: "development" }), true);
  assert.equal(strictFor({ DEV: false, MODE: "development" }), true, "vite build --mode development");
  assert.equal(strictFor({ DEV: false, MODE: "test" }), true);
  assert.equal(strictFor({ DEV: false, MODE: "staging" }), true);
  assert.equal(strictFor({ DEV: true, MODE: "production" }), true, "NODE_ENV=development with mode production");
});
