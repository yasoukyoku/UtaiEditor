// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { config } from "../src/plain/settings.ts";
import { PROTOCOL_MAJOR, PROTOCOL_MINOR } from "../../../ui/src/generated/protocol/constants.ts";
import { project } from "../../../ui/src/generated/protocol/runtime.ts";

const RUN = "0123456789abcdef0123456789abcdef";
const PIPE = `\\\\.\\pipe\\utai-${RUN}-core`;
/** The start time is a FILETIME as the pipe module gives it, more than 2^53, so a string. */
const OWN = { pid: 4711, buildId: "1.2.3", qpcFrequency: 10_000_000, processStartTime: "134098765432109876" };
const configOf = (environment: NodeJS.ProcessEnv) => config(environment, OWN);

test("without a valid run id the link is off with the reason", () => {
  assert.deepEqual(configOf({}), { kind: "off", reason: "UTAI_RUN_ID is not set", given: null });
  // The value refused reaches the log, not the reason that pages get.
  for (const given of ["xyz", "", RUN.toUpperCase(), RUN.slice(1), `${RUN}0`, `${RUN}\n`]) {
    assert.deepEqual(configOf({ UTAI_RUN_ID: given }), {
      kind: "off",
      reason: "UTAI_RUN_ID is not valid: run id must be 32 lowercase hexadecimal digits",
      given,
    });
  }
  for (const given of [PIPE.replace("core", "audio"), PIPE.toUpperCase(), `x${PIPE}`, `${PIPE}x`, ""]) {
    assert.deepEqual(configOf({ UTAI_RUN_ID: RUN, UTAI_PIPE_CORE: given }), {
      kind: "off",
      reason: "UTAI_PIPE_CORE does not name the core pipe of UTAI_RUN_ID",
      given,
    });
  }
});

test("the pipe is named after the run, also when no variable names it", () => {
  for (const environment of [{ UTAI_RUN_ID: RUN }, { UTAI_RUN_ID: RUN, UTAI_PIPE_CORE: PIPE }]) {
    const pipe = configOf(environment);
    assert.ok(pipe.kind === "pipe");
    assert.deepEqual([pipe.run, pipe.pipe, pipe.hello.instance], [RUN, PIPE, "shell"]);
  }
});

test("the hello of the shell is valid and names this process with its exact start time", () => {
  const pipe = configOf({ UTAI_RUN_ID: RUN, UTAI_INSTANCE: "ui-1" });
  assert.ok(pipe.kind === "pipe");
  assert.deepEqual(pipe.hello, {
    protocol: { major: PROTOCOL_MAJOR, minor: PROTOCOL_MINOR },
    role: "shell",
    instance: "ui-1",
    pid: 4711,
    processStartTime: "134098765432109876",
    buildId: "1.2.3",
    capabilities: [],
    maxMessageBytes: 1048576,
    qpcFrequency: 10_000_000,
  });
  assert.deepEqual(project("Hello", pipe.hello), pipe.hello);
});
