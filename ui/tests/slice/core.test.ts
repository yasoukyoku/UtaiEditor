// SPDX-License-Identifier: GPL-3.0-or-later
// What the slice test page says of core while it is away and after another one has come: the link, what plays, and how
// the exports ended. SlicePage.tsx only draws this state.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { ErrorObject, Task, TaskState } from "../../src/generated/protocol/types.ts";
import { canStartAgain, commandTransport, describeState, followCore, UNKNOWN } from "../../test-pages/slice/core.ts";
import { coded, fakeBridge } from "./bridge.ts";

const gone = coded("IPC_PEER_GONE", { component: "core" });
const full = coded("EXPORT_DISK_FULL");
const PLAYING = { seq: 1, state: "playing", frame: 480, epoch: 1, stops: 2 };
const RUNNING = { state: "running", epoch: 1 };

/** An export, which began in this minute of an hour. */
const task = (taskId: string, state: TaskState, minute = 0, error?: ErrorObject): Task => ({
  taskId,
  kind: "export",
  state,
  progress: { done: 5, total: 10, unit: "frames" },
  startedAt: `2026-01-01T00:${String(minute).padStart(2, "0")}:00.000Z`,
  ...(error && { error }),
});

/** A window with a bridge whose answers the test gives. */
function start() {
  const fake = fakeBridge();
  let state = UNKNOWN;
  const failures: ErrorObject[] = [];
  const followed = followCore(
    fake.bridge,
    (next) => (state = next),
    (error) => failures.push(error),
  );
  return {
    ...fake,
    ...followed,
    failures,
    state: () => state,
    /** The task on show in a few words. */
    shown: () => state.task && `${state.task.taskId} ${state.task.state}`,
    list: (...tasks: Task[]) => fake.answer("task.list", {}, { tasks }),
    link: (state: string, error?: ErrorObject) => fake.notify("shell.coreLink", { state, ...(error && { error }) }),
  };
}
/** One that has seen this task, and whose core has just gone. */
async function left(seen: Task) {
  const window = start();
  window.link("up");
  await window.list();
  window.notify("task.updated", { task: seen });
  window.link("away");
  return window;
}

test("the window says how the link is, and nothing of the sound while core is away", async () => {
  const window = start();
  assert.equal(describeState(window.state().link), "unknown");
  for (const [state, error, words] of [
    ["starting", undefined, "starting"],
    ["starting", gone, "starting: IPC_PEER_GONE: why"],
    ["up", undefined, "up"],
  ] as const) {
    window.link(state, error);
    assert.equal(describeState(window.state().link), words);
  }
  await window.list();
  assert.equal(window.state().stops, undefined);
  const audio = () => [describeState(window.state().engine?.status), window.state().transport];
  assert.deepEqual(audio(), ["unknown", null]);
  window.notify("engine.status", RUNNING);
  window.notify("transport.stateChanged", PLAYING);
  assert.deepEqual(audio(), ["running", PLAYING]);
  // The sound goes on without core or is held, and nobody can say which.
  window.link("away", gone);
  assert.deepEqual([describeState(window.state().link), ...audio()], ["away: IPC_PEER_GONE: why", "unknown", null]);
  window.link("up");
  assert.deepEqual(audio(), ["unknown", null]);
  // A Play of now is as old as the last thing that this window heard.
  assert.equal(window.state().stops, 2);
  window.notify("engine.status", RUNNING);
  window.notify("transport.stateChanged", PLAYING);
  assert.deepEqual(audio(), ["running", PLAYING]);
});

test("the window says how audio is and where the transport stands, and keeps all that it heard of audio", async () => {
  const window = start();
  window.link("up");
  await window.list();
  window.notify("engine.status", RUNNING);
  window.notify("transport.stateChanged", PLAYING);
  // Audio that has ended plays nothing. Core says where it stopped, and only once: also not again when audio stays off or
  // has come back and stands there.
  window.notify("engine.status", { state: "restarting", error: coded("AUDIO_RESTARTING") });
  const paused = { ...PLAYING, state: "paused" };
  window.notify("transport.stateChanged", paused);
  for (const [status, words] of [
    [RUNNING, "running"],
    [{ state: "restarting", error: coded("AUDIO_RESTARTING") }, "restarting: AUDIO_RESTARTING: why"],
    [{ state: "down", error: coded("PROC_STAYS_OFF") }, "down: PROC_STAYS_OFF: why"],
  ] as const) {
    window.notify("engine.status", status);
    assert.deepEqual([describeState(window.state().engine?.status), window.state().transport], [words, paused]);
  }
  const { heard, engine } = window.state();
  assert.deepEqual(
    heard.map(({ status }) => status.state),
    ["running", "restarting", "running", "restarting", "down"],
  );
  assert.equal(heard.at(-1), engine);
  const times = heard.map(({ at }) => Date.parse(at));
  assert.deepEqual(times, times.toSorted());
  assert.ok(Math.abs((times[0] ?? 0) - Date.now()) < 60_000);
  // Nobody can say it without core, and what was heard stays.
  window.link("away", gone);
  assert.deepEqual([window.state().engine, window.state().heard], [null, heard]);
});

test("the window offers to start the sound again only while it stays off until the user asks", () => {
  const offers = (state: "down" | "restarting" | "running", code?: string) =>
    canStartAgain({ state, ...(code !== undefined && { error: coded(code) }) });
  for (const code of ["PROC_RESTART_BUDGET_SPENT", "PROC_NEVER_READY", "PROC_STAYS_OFF"]) assert.ok(offers("down", code), code);
  // Audio runs, but core keeps the project back.
  assert.ok(offers("running", "AUDIO_LOAD_ENDED"));
  // Nothing helps after these, or audio is on its way.
  for (const code of ["PROC_NOT_ENDING", "IPC_PEER_GONE", undefined]) assert.ok(!offers("down", code), code);
  assert.ok(!offers("restarting", "AUDIO_RESTARTING"));
  assert.ok(!offers("running"));
  assert.ok(!canStartAgain(undefined));
});

test("the user hears that a Play was not taken, until the next command and only of the last one", async () => {
  const { bridge, answer, fail } = fakeBridge();
  let refused = false;
  const send = commandTransport(bridge, (now) => (refused = now));
  const play = (seq: number, stops?: number) => ({ seq, op: "play", stops });
  const answers = (accepted: boolean) => ({ seq: 9, accepted, state: accepted ? "playing" : "stopped" });

  // The window had not heard of the last Stop. The next Play has its count.
  const first = send("play", 1);
  assert.equal(refused, false);
  await answer("transport.command", play(1, 1), answers(false));
  await first;
  assert.equal(refused, true);
  const second = send("play", 2);
  assert.equal(refused, false);
  await answer("transport.command", play(2, 2), answers(true));
  await second;
  assert.equal(refused, false);

  // A Stop of this window takes back a Play that waits, and the user knows that.
  const waits = send("play", 2);
  const stop = send("stop", 2);
  await answer("transport.command", play(3, 2), answers(false));
  await answer("transport.command", { seq: 4, op: "stop", stops: 2 }, answers(true));
  await Promise.all([waits, stop]);
  assert.equal(refused, false);

  // Another document can take back a seek. The notice speaks of the playback alone.
  const seek = send("seek", 2);
  await answer("transport.command", { seq: 5, op: "seek", stops: 2 }, answers(false));
  await seek;
  assert.equal(refused, false);

  // An error has its own words.
  const failed = send("play", undefined);
  await Promise.all([assert.rejects(failed), fail("transport.command", play(6), gone)]);
  assert.equal(refused, false);
});

test("the window asks for the tasks at each new link and when core knows the exports of the core before it", async () => {
  const window = start();
  window.link("starting");
  assert.equal(window.waiting(), 0);
  window.link("up");
  await window.list();
  // Core has no audio yet, or has lost it for now, and so does not know more than before.
  window.notify("engine.status", { state: "restarting", error: coded("AUDIO_RESTARTING") });
  window.notify("engine.status", { state: "down", error: gone });
  assert.equal(window.waiting(), 0);
  window.notify("engine.status", RUNNING);
  await window.list();
  // Audio stays off, so there are no exports besides those that core knows.
  window.notify("engine.status", { state: "down", error: coded("PROC_CRASH_LOOP") });
  await window.list();
  window.link("away");
  assert.equal(window.waiting(), 0);
  window.link("up");
  // The next core can go too. The one after it is asked again.
  await window.fail("task.list", {}, gone);
  window.link("away");
  window.link("up");
  await window.list();
  assert.deepEqual([window.waiting(), window.shown()], [0, null]);
  window.stop();
  assert.equal(window.listening(), 0);
});

test("an export that ended while core was away is shown with its end", async () => {
  for (const [state, error] of [["completed"], ["failed", full], ["cancelled"], ["lost", full], ["running"]] as const) {
    const window = await left(task("a", "running"));
    assert.equal(window.shown(), "a running");
    window.link("up");
    // Core has no audio yet, so what it does not know can still be there.
    await window.list();
    assert.equal(window.shown(), "a running");
    window.notify("engine.status", RUNNING);
    await window.list(task("b", "completed", 1), task("a", state, 0, error));
    assert.equal(window.shown(), `a ${state}`);
    assert.deepEqual(window.failures, error === undefined ? [] : [error]);
    // It is told once.
    window.notify("engine.status", RUNNING);
    await window.list(task("a", state, 0, error));
    assert.equal(window.failures.length, error === undefined ? 0 : 1);
  }
});

test("a running export that core and audio do not know any more is lost", async () => {
  const window = await left(task("a", "running"));
  window.link("up");
  window.notify("engine.status", RUNNING);
  // The answer to the question of the new link was made before core had audio.
  await window.list();
  assert.equal(window.shown(), "a running");
  await window.list(task("b", "completed", 1));
  assert.deepEqual([window.shown(), window.failures], ["a lost", []]);

  const ended = await left(task("a", "completed"));
  ended.link("up");
  await ended.list();
  ended.notify("engine.status", RUNNING);
  await ended.list();
  assert.equal(ended.shown(), "a completed");
});

test("a window that did not hear of the newest export shows it", async () => {
  const [old, newest] = [task("a", "completed", 1), task("b", "failed", 2, full)];
  // One that starts now, and one whose core went before it could tell of the export.
  for (const window of [start(), await left(old)]) {
    window.link("up");
    await window.list(newest, old);
    assert.deepEqual([window.shown(), window.failures], ["b failed", []]);
  }
});

test("a window that is gone shows nothing any more", async () => {
  const window = start();
  window.link("up");
  window.stop();
  await window.list(task("a", "failed", 0, full));
  assert.deepEqual([window.state().task, window.failures], [null, []]);
});
