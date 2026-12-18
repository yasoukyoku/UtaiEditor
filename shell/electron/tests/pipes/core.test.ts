// SPDX-License-Identifier: GPL-3.0-or-later
// The link of the shell with the real core, started by the real guardian: what core answers, and whether core counts our
// connection as we do.
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { IPC_METHOD_NOT_FOUND, METHOD_NOT_FOUND } from "../../../../ui/src/generated/protocol/constants.ts";
import {
  ENGINE_STATUS,
  SESSION_HELLO,
  SETTINGS_GET,
  TASK_LIST,
} from "../../../../ui/src/generated/protocol/methods.ts";
import type { SessionStatsResult } from "../../../../ui/src/generated/protocol/types.ts";
import { alive, atEnd, counts, linkTo, newRun, parsed, program, sleep, start, until } from "./harness.ts";

/** The lines of the JSON logs in this folder whose names start so, in the order of their files. */
function logLines(folder: string, prefix: string): { evt?: string; f?: unknown }[] {
  const names = fs.existsSync(folder) ? fs.readdirSync(folder) : [];
  const number = (name: string) => Number(name.split(".").at(-2));
  return names
    .filter((name) => name.startsWith(prefix) && name.endsWith(".jsonl"))
    .sort((a, b) => number(a) - number(b))
    .flatMap((name) => fs.readFileSync(path.join(folder, name), "utf8").split("\n"))
    .flatMap((text) => parsed(text) ?? []);
}

test("the real core under the guardian answers the link, and its link.stats has our counts", async (t) => {
  const guardian = program("UtaiEditor.exe");
  const core = program("utai-core.exe");
  const end = atEnd(t);
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "utai-pipes-"));
  // Last, once every process has ended; Windows may hold the files a little longer.
  end(() => fs.rmSync(root, { recursive: true, force: true, maxRetries: 50, retryDelay: 100 }));
  const run = newRun();
  const logs = path.join(root, "logs");
  const run8 = run.slice(0, 8);
  // A plan with core alone (docs/dev/guardian.md); the guardian starts it in the app root.
  const plan = path.join(root, "plan.json");
  fs.writeFileSync(plan, JSON.stringify({ children: [{ role: "core", instance: "core", exe: core }] }));
  // Core is in the guardian's job, which ends it with the guardian; the test checks that it is gone.
  end(async () => {
    const pids = logLines(logs, `guardian.${run8}.`).flatMap(({ evt, f }) => {
      const fields = f as { role?: string; pid?: number } | undefined;
      return evt === "proc.started" && fields?.role === "core" && fields.pid !== undefined ? [fields.pid] : [];
    });
    const deadline = performance.now() + 10_000;
    while (pids.some(alive) && performance.now() < deadline) await sleep(10);
    const left = pids.filter(alive);
    for (const pid of left) process.kill(pid);
    assert.deepEqual(left, [], "core outlived the guardian");
  });
  await start(end, guardian, ["--plan", plan, "--app-root", root, "--run-id", run]);

  const shell = linkTo(end, run);
  await until(() => shell.heard.includes(`notification ${ENGINE_STATUS}`), () => shell.heard);
  shell.ask(1, TASK_LIST, {});
  shell.ask(2, SETTINGS_GET, {});
  await until(() => shell.answers.has(1) && shell.answers.has(2), () => shell.heard);
  assert.deepEqual(shell.answers.get(1), { kind: "response", id: 1, result: { tasks: [] } });
  const refused = shell.answers.get(2);
  assert.ok(refused?.kind === "error", JSON.stringify(refused));
  const { code, data } = refused.error;
  assert.deepEqual([code, data.code, data.params], [
    METHOD_NOT_FOUND,
    IPC_METHOD_NOT_FOUND,
    { component: "core", method: SETTINGS_GET },
  ]);
  assert.equal(shell.link.stop(), true);
  const [ours] = shell.reports;
  assert.ok(ours !== undefined && shell.reports.length === 1, JSON.stringify(shell.heard));

  // Core writes its line once it has seen the end of the connection.
  const theirs = () =>
    logLines(logs, `core.${run8}.`).find(
      ({ evt, f }) => evt === "link.stats" && (f as { peerPid?: number } | undefined)?.peerPid === process.pid,
    )?.f as { peer: string; stats: SessionStatsResult } | undefined;
  await until(() => theirs() !== undefined, () => logLines(logs, `core.${run8}.`).map(({ evt }) => evt));
  const line = theirs() ?? assert.fail("no line");
  assert.equal(line.peer, "shell");
  // What one side sent, the other received.
  const mirrored = Object.fromEntries(
    Object.entries(counts(ours.stats)).map(([method, [received, sent]]) => [method, [sent, received]]),
  );
  assert.deepEqual(counts(line.stats), mirrored);
  assert.deepEqual(Object.keys(mirrored).sort(), [ENGINE_STATUS, SESSION_HELLO, SETTINGS_GET, TASK_LIST].sort());
});
