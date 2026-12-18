// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { errorObject } from "../src/plain/errors.ts";

test("an error object has its code, its parameters and the detail", () => {
  assert.deepEqual(errorObject("IPC_TIMEOUT", { component: "core", timeout_ms: 100 }, "no room"), {
    code: "IPC_TIMEOUT",
    params: { component: "core", timeout_ms: 100 },
    englishDetail: "no room",
  });
  // @ts-expect-error A parameter that the table does not name.
  errorObject("IPC_TIMEOUT", { component: "core", timeout: 100 }, "");
  // @ts-expect-error A code that the table does not have.
  errorObject("IPC_NO_SUCH_CODE", {}, "");
});
