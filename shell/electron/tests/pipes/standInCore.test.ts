// SPDX-License-Identifier: GPL-3.0-or-later
// The link of the shell and its relay with stand-in-core over a real pipe, which the pipe module opens: an answer, a core
// that ends each connection, one that ends before it answers a Stop, a peer that must be refused, and a stop of the link
// while an answer is awaited.
import assert from "node:assert/strict";
import test from "node:test";
import {
  IPC_FRAME_MALFORMED,
  IPC_PEER_GONE,
  PROTOCOL_MAJOR,
  PROTOCOL_VERSION_MISMATCH,
} from "../../../../ui/src/generated/protocol/constants.ts";
import {
  SESSION_HELLO,
  SHELL_CORE_LINK,
  TRANSPORT_COMMAND,
  TRANSPORT_STATE_CHANGED,
} from "../../../../ui/src/generated/protocol/methods.ts";
import { atEnd, counts, linkTo, newRun, program, sleep, start, until } from "./harness.ts";
import type { Shell } from "./harness.ts";

const PLAY = { seq: 1, op: "play" };
/** The id that the page gives its request; the link sends it under an id of its own. */
const ASKED = 7;
/** What every window hears of the link. */
const TOLD = `notification ${SHELL_CORE_LINK}`;

/** stand-in-core for this run, with these options, once it listens. */
async function standInFor(run: string, end: ReturnType<typeof atEnd>, ...options: string[]) {
  const core = await start(end, program("stand-in-core.exe"), ["--run-id", run, ...options]);
  await until(() => core.logged("standIn.listening").length > 0, () => core.lines);
  return { run, core };
}
/** The same for a run of its own. */
const standIn = (end: ReturnType<typeof atEnd>, ...options: string[]) => standInFor(newRun(), end, ...options);

const isUp = (shell: Shell, generation: number) => () => shell.heard.includes(`up ${generation}`);

test("a connection comes up and a request is answered", async (t) => {
  const end = atEnd(t);
  const { run, core } = await standIn(end);
  const shell = linkTo(end, run);
  await until(isUp(shell, 1), () => shell.heard);
  const up = shell.events.find((event) => event.kind === "up");
  // The pid of the pipe's server, which the pipe module read from the handle.
  assert.equal((up?.peer as { pid: number } | undefined)?.pid, core.pid, "the pipe's server is the stand-in's process");
  shell.ask(ASKED, TRANSPORT_COMMAND, PLAY);
  await until(() => shell.heard.includes(`notification ${TRANSPORT_STATE_CHANGED}`), () => shell.heard);
  assert.deepEqual(shell.answers.get(ASKED), {
    kind: "response",
    id: ASKED,
    result: { seq: 1, accepted: true, state: "playing" },
  });
  assert.equal(shell.link.stop(), true);
  assert.deepEqual(shell.heard, [
    "up 1",
    "core.connected",
    TOLD,
    `answer response ${ASKED}`,
    `notification ${TRANSPORT_STATE_CHANGED}`,
    "link.stats 1",
  ]);
  const [report] = shell.reports;
  assert.deepEqual(counts(report?.stats ?? assert.fail("no report")), {
    [SESSION_HELLO]: [1, 1],
    [TRANSPORT_COMMAND]: [1, 1],
    [TRANSPORT_STATE_CHANGED]: [1, 0],
  });
});

test("a request that was sent when core ended is told so, and the next connection has a new generation", async (t) => {
  const end = atEnd(t);
  // Each connection ends after two seconds, and an answer would come after ten.
  const { run } = await standIn(end, "--close-after-ms", "2000", "--answer-delay-ms", "10000");
  const shell = linkTo(end, run);
  await until(isUp(shell, 1), () => shell.heard);
  shell.ask(ASKED, TRANSPORT_COMMAND, PLAY);
  await until(isUp(shell, 2), () => shell.heard);
  assert.equal(shell.link.stop(), true);
  // The counts of a connection come before its end is told, and the relay hears of the end before the page does.
  assert.deepEqual(shell.heard, [
    "up 1",
    "core.connected",
    TOLD,
    "link.stats 1",
    "down 1 peerClosed",
    "core.lost",
    TOLD,
    `answer error ${ASKED}`,
    "up 2",
    "core.connected",
    TOLD,
    "link.stats 2",
  ]);
  const answer = shell.answers.get(ASKED);
  assert.ok(answer?.kind === "error", JSON.stringify(answer));
  assert.deepEqual([answer.error.data.code, answer.error.data.englishDetail], [
    IPC_PEER_GONE,
    "sent; core ended before answering (peerClosed); it may have been carried out",
  ]);
  const [first, second] = shell.reports.map(({ stats, generation }) => [generation, counts(stats)[TRANSPORT_COMMAND]]);
  assert.deepEqual([first, second], [[1, [0, 1]], [2, undefined]]);
});

test("a stop that core did not answer before it ended is carried out by the next core", async (t) => {
  const end = atEnd(t);
  const { run, core } = await standIn(end, "--answer-delay-ms", "60000");
  const shell = linkTo(end, run);
  await until(isUp(shell, 1), () => shell.heard);
  shell.ask(1, TRANSPORT_COMMAND, PLAY);
  shell.ask(ASKED, TRANSPORT_COMMAND, { seq: 2, op: "stop" });
  await core.stop();
  await standInFor(run, end);
  await until(() => shell.answers.has(ASKED), () => shell.heard);
  assert.ok(isUp(shell, 2)(), JSON.stringify(shell.heard));
  assert.deepEqual(shell.answers.get(ASKED), {
    kind: "response",
    id: ASKED,
    result: { seq: 2, accepted: true, state: "stopped" },
  });
  assert.equal(shell.answers.get(1)?.kind, "error", "playback does not begin by itself");
});

/** The options of the stand-in that make it a peer that the shell must refuse, and the code of the cause. */
const REFUSED: [string[], string, boolean][] = [
  // It answers our hello, so the connection has counts, which are reported.
  [["--role", "audio"], IPC_FRAME_MALFORMED, true],
  [["--major", "9"], PROTOCOL_VERSION_MISMATCH, false],
];
for (const [options, code, reported] of REFUSED) {
  test(`a peer started with ${options.join(" ")} is refused, and the link calls the cause permanent`, async (t) => {
    assert.notEqual(PROTOCOL_MAJOR, 9, "the major version of the stand-in must differ from ours");
    const end = atEnd(t);
    const { run } = await standIn(end, ...options);
    const shell = linkTo(end, run);
    await until(() => shell.events.some((event) => event.kind === "unreachable"), () => shell.heard);
    // A page's request is not held for a link that will meet the same cause again.
    shell.ask(ASKED, TRANSPORT_COMMAND, PLAY);
    const answer = shell.answers.get(ASKED);
    assert.ok(answer?.kind === "error", JSON.stringify([shell.heard, shell.events]));
    assert.equal(answer.error.data.code, code);
    // A cause that was not permanent would bring the next attempt after 100 ms; a permanent one after 5 s.
    await sleep(1000);
    assert.deepEqual(shell.heard, [
      ...(reported ? ["link.stats 1"] : []),
      `unreachable ${code} true`,
      "core.unreachable",
      TOLD,
      `answer error ${ASKED}`,
    ]);
  });
}

test("a stop while an answer is awaited closes the connection, reports once and tells nothing more", async (t) => {
  const end = atEnd(t);
  const { run, core } = await standIn(end, "--answer-delay-ms", "1500");
  const shell = linkTo(end, run);
  await until(isUp(shell, 1), () => shell.heard);
  shell.ask(ASKED, TRANSPORT_COMMAND, PLAY);
  // Long enough for the request to leave; that it has arrived shows when the stand-in cannot send its answer.
  await sleep(300);
  assert.equal(shell.link.stop(), true, "the stop closed a connection");
  const heard = ["up 1", "core.connected", TOLD, "link.stats 1"];
  assert.deepEqual(shell.heard, heard);
  await until(() => core.logged("standIn.notSent").length > 0, () => core.lines);
  await sleep(500);
  assert.deepEqual(shell.heard, heard);
  assert.equal(shell.reports.length, 1);
  const report = shell.reports[0] ?? assert.fail("no report");
  assert.deepEqual([counts(report.stats)[TRANSPORT_COMMAND], report.unsentFrames], [
    [0, 1],
    0,
  ]);
  // The answer was awaited: the stand-in could not send it.
  const unsent = core.logged("standIn.notSent").map((fields) => (fields as { method: string }).method);
  assert.deepEqual(unsent, [TRANSPORT_COMMAND]);
  assert.equal(core.logged("standIn.connected").length, 1, "no second attempt");
});
