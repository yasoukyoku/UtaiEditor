// SPDX-License-Identifier: GPL-3.0-or-later
// The link of the shell with the real core, started by the real guardian: what core answers, and whether core counts our
// connection as we do.
import assert from "node:assert/strict";
import test from "node:test";
import { IPC_METHOD_NOT_FOUND, METHOD_NOT_FOUND } from "../../../../ui/src/generated/protocol/constants.ts";
import {
  DEVICE_LIST,
  DOC_CHANGED,
  ENGINE_STATUS,
  SESSION_HELLO,
  TASK_LIST,
} from "../../../../ui/src/generated/protocol/methods.ts";
import type { SessionStatsResult } from "../../../../ui/src/generated/protocol/types.ts";
import { atEnd, counts, linkTo, program, underGuardian, until } from "./harness.ts";

test("the real core under the guardian answers the link, and its link.stats has our counts", async (t) => {
  const core = program("utai-core.exe");
  const end = atEnd(t);
  const { run, logged } = await underGuardian(end, { role: "core", instance: "core", exe: core });
  const shell = linkTo(end, run);
  // The last thing that core tells by itself, once it has opened its journal.
  await until(() => shell.heard.includes(`notification ${DOC_CHANGED}`), () => shell.heard);
  shell.ask(1, TASK_LIST, {});
  shell.ask(2, DEVICE_LIST, {});
  await until(() => shell.answers.has(1) && shell.answers.has(2), () => shell.heard);
  assert.deepEqual(shell.answers.get(1), { kind: "response", id: 1, result: { tasks: [] } });
  const refused = shell.answers.get(2);
  assert.ok(refused?.kind === "error", JSON.stringify(refused));
  const { code, data } = refused.error;
  assert.deepEqual([code, data.code, data.params], [
    METHOD_NOT_FOUND,
    IPC_METHOD_NOT_FOUND,
    { component: "core", method: DEVICE_LIST },
  ]);
  assert.equal(shell.link.stop(), true);
  const [ours] = shell.reports;
  assert.ok(ours !== undefined && shell.reports.length === 1, JSON.stringify(shell.heard));

  // Core writes its line once it has seen the end of the connection.
  const theirs = () =>
    logged("core").find(
      ({ evt, f }) => evt === "link.stats" && (f as { peerPid?: number } | undefined)?.peerPid === process.pid,
    )?.f as { peer: string; stats: SessionStatsResult } | undefined;
  await until(() => theirs() !== undefined, () => logged("core").map(({ evt }) => evt));
  const line = theirs() ?? assert.fail("no line");
  assert.equal(line.peer, "shell");
  // What one side sent, the other received.
  const mirrored = Object.fromEntries(
    Object.entries(counts(ours.stats)).map(([method, [received, sent]]) => [method, [sent, received]]),
  );
  assert.deepEqual(counts(line.stats), mirrored);
  const methods = [DEVICE_LIST, DOC_CHANGED, ENGINE_STATUS, SESSION_HELLO, TASK_LIST];
  assert.deepEqual(Object.keys(mirrored).sort(), methods.sort());
  assert.equal(mirrored[DOC_CHANGED]?.[1], 1, "once, whether core opened its journal before or after the link");
});
