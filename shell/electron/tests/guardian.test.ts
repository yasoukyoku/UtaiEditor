// SPDX-License-Identifier: GPL-3.0-or-later
// The link to the guardian on a stream in memory. Timers and the clock are made up: a limit passes when a test says so.
import assert from "node:assert/strict";
import { Duplex } from "node:stream";
import test, { afterEach, beforeEach, mock } from "node:test";
import {
  PROC_ENDED,
  SESSION_DONE,
  SESSION_HEARTBEAT,
  SESSION_HELLO,
  SHELL_PIN_CHECK,
  SHELL_READY,
  SHELL_RENDERER_GONE,
  SHELL_WINDOWS_BEFORE,
} from "../../../ui/src/generated/protocol/methods.ts";
import type { ErrorObject, Heartbeat, HelloResult, ShellWindows } from "../../../ui/src/generated/protocol/types.ts";
import { QpcClock } from "../src/plain/clock.ts";
import { errorObject } from "../src/plain/errors.ts";
import { encodeFrame } from "../src/plain/framing.ts";
import { GuardianLink } from "../src/plain/guardian.ts";
import { rendererUnresponsive } from "../src/plain/losses.ts";
import { judge, windowRefusal } from "../src/plain/pins.ts";
import type { PipeOpen } from "../src/plain/pipeOpen.ts";
import { guardianConfig } from "../src/plain/settings.ts";

const RUN = "0123456789abcdef0123456789abcdef";
const CONNECT_LIMIT_MS = 10_000;
const CONNECT_RETRY_MS = 20;
const BEAT_MS = 1000;
/** The frequency that the guardian states, which is not the one that the shell assumes. */
const FREQUENCY = 1000;
const OWN = { pid: 4711, buildId: "test", qpcFrequency: 10_000_000, processStartTime: "134098765432109876" };
const GUARDIAN = { component: "guardian" };
const MISSING = errorObject("IPC_CONNECTION_FAILED", { ...GUARDIAN, os_error: 2 }, "CreateFileW: Win32 2");
const BUSY = errorObject("IPC_TIMEOUT", { ...GUARDIAN, timeout_ms: 0 }, "pipe connect deadline exceeded");
const OWNER = errorObject("IPC_CONNECTION_FAILED", { ...GUARDIAN, os_error: 5 }, "pipe owner is not the current user");
const GONE = rendererUnresponsive("main");
const { report: PIN_CHECK } = judge({ version: "45.6.1", userDataFolder: "x", crashFolder: "y" }, "45.6.1", "z");

let now = 0;
beforeEach(() => {
  now = 0;
  mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
  mock.method(performance, "now", () => now);
});
afterEach(() => {
  mock.timers.reset();
  mock.restoreAll();
});
function pass(ms: number): void {
  for (let i = 0; i < ms; i++) {
    now += 1;
    mock.timers.tick(1);
  }
}
const turn = () => new Promise<void>((resolve) => void setImmediate(resolve));
async function turns(): Promise<void> {
  for (let i = 0; i < 5; i++) await turn();
}

/** The shell's end of the pipe, with the guardian behind it, which reads what comes unless `reading` is false. */
class Pipe extends Duplex {
  reading = true;
  readonly got: { method: string; params: unknown; id?: unknown }[] = [];
  #held: (() => void) | undefined;

  override _read(): void {}

  override _write(chunk: Buffer, _encoding: BufferEncoding, done: () => void): void {
    this.#held = () => {
      const { method, params, id } = JSON.parse(chunk.subarray(chunk.indexOf("\r\n\r\n") + 4).toString());
      this.got.push({ method, params, ...(id !== undefined && { id }) });
      done();
    };
    if (this.reading) this.read1();
  }

  read1(): void {
    const held = this.#held;
    this.#held = undefined;
    held?.();
  }

  names(): string[] {
    return this.got.map(({ method }) => method);
  }

  /** The guardian answers the hello. */
  answer(changes: Partial<HelloResult> = {}): void {
    const { params } = this.got[0] ?? assert.fail("no hello");
    const result = { ...(params as object), role: "guardian", runId: RUN, qpcFrequency: FREQUENCY, ...changes };
    this.send({ id: 0, result });
  }

  send(message: object): void {
    this.push(encodeFrame(JSON.stringify({ jsonrpc: "2.0", ...message })));
  }
}

/** A link that finds these in the place of the pipe, one after the other; the last one stays. */
function linked(...found: (ErrorObject | Pipe)[]) {
  const seen = { attempts: 0, lost: 0 };
  const lines: [string, object][] = [];
  const link = new GuardianLink(
    (event, fields) => lines.push([event, fields]),
    () => (seen.lost += 1),
  );
  const open = (): PipeOpen => {
    seen.attempts += 1;
    const next = (found.length > 1 ? found.shift() : found[0]) ?? assert.fail("nothing to find");
    if (!(next instanceof Pipe)) return { error: next };
    setImmediate(() => next.emit("connect"));
    return { stream: next, serverPid: 1 };
  };
  const environment = { UTAI_RUN_ID: RUN, UTAI_PIPE_GUARDIAN: `\\\\.\\pipe\\utai-${RUN}-guardian` };
  const way = guardianConfig(environment, OWN);
  assert.ok(way !== null && "hello" in way);
  const clock = new QpcClock(() => BigInt(now) * 1_000_000n);
  const connect = () => link.connect({ ...way, clock, open });
  return { link, seen, lines, connect, clock };
}

/** A link that is up. */
async function up() {
  const pipe = new Pipe();
  const linking = linked(pipe);
  const connected = linking.connect();
  await turns();
  pipe.answer();
  assert.equal(await connected, null);
  assert.deepEqual(pipe.names(), [SESSION_HELLO]);
  pipe.got.splice(0);
  return { ...linking, pipe };
}

test("what was told before the link was up goes out first, in its order, and then what is told next", async () => {
  const pipe = new Pipe();
  const { link, connect, lines } = linked(pipe);
  link.tell(SHELL_PIN_CHECK, PIN_CHECK);
  const connected = connect();
  link.tell(SHELL_RENDERER_GONE, GONE);
  await turns();
  assert.deepEqual(pipe.names(), [SESSION_HELLO]);
  pipe.answer();
  assert.equal(await connected, null);
  link.tell(SHELL_READY, {});
  await turns();
  assert.deepEqual(pipe.got.slice(1), [
    { method: SHELL_PIN_CHECK, params: PIN_CHECK },
    { method: SHELL_RENDERER_GONE, params: GONE },
    { method: SHELL_READY, params: {} },
  ]);
  assert.deepEqual(lines, []);
});

test("a heartbeat goes out each second from the hello to the end", async () => {
  const { link, pipe, seen } = await up();
  pass(BEAT_MS - 1);
  await turns();
  assert.deepEqual(pipe.got, []);
  pass(1 + 2 * BEAT_MS);
  await turns();
  const beats = pipe.got.map(({ method, params }) => {
    assert.equal(method, SESSION_HEARTBEAT);
    const { seq, sentQpc } = params as Heartbeat;
    return [seq, sentQpc];
  });
  // In ticks of the frequency that the guardian states: one for each millisecond.
  assert.deepEqual(beats, [[1, 1000], [2, 2000], [3, 3000]]);
  link.end(() => {});
  pass(3 * BEAT_MS);
  await turns();
  assert.deepEqual([pipe.got.length, seen.lost], [3, 0]);
});

test("a main window without its page asks for patience once and is silent", async () => {
  const { link, pipe } = await up();
  // Nobody hears a shell whose link is not up yet, and it has nothing to say.
  linked(MISSING).link.setStanding(true);
  link.setStanding(true);
  pass(3 * BEAT_MS);
  link.setStanding(true);
  link.setStanding(false);
  pass(BEAT_MS);
  await turns();
  assert.deepEqual(pipe.got.map(({ params }) => params), [
    { seq: 1, sentQpc: 0, busy: { reason: "mainPageLost", untilQpc: 30 * FREQUENCY } },
    { seq: 2, sentQpc: 4 * BEAT_MS },
  ]);
  link.end(() => {});
  link.setStanding(true);
  await turns();
  assert.equal(pipe.got.length, 2);
});

test("the shell looks for a pipe that is not there or busy, for ten seconds", async () => {
  const pipe = new Pipe();
  const late = linked(MISSING, BUSY, MISSING, pipe);
  const connected = late.connect();
  assert.equal(late.seen.attempts, 1);
  pass(3 * CONNECT_RETRY_MS);
  assert.equal(late.seen.attempts, 4);
  await turns();
  pipe.answer();
  assert.equal(await connected, null);

  const never = linked(MISSING);
  let result: unknown;
  void never.connect().then((refusal) => (result = refusal));
  pass(CONNECT_LIMIT_MS - 1);
  await turns();
  assert.equal(result, undefined);
  pass(1);
  await turns();
  const detail = "the link to the guardian: IPC_CONNECTION_FAILED: CreateFileW: Win32 2";
  assert.deepEqual(result, windowRefusal(detail));
  const { attempts } = never.seen;
  pass(CONNECT_LIMIT_MS);
  assert.equal(never.seen.attempts, attempts);
});

test("a pipe that is not the guardian's of this run ends the start with 1", async () => {
  const refused = linked(OWNER);
  const detail = "the link to the guardian: IPC_CONNECTION_FAILED: pipe owner is not the current user";
  assert.deepEqual(await refused.connect(), windowRefusal(detail));
  assert.equal(refused.seen.attempts, 1);

  const otherRun = RUN.replace("0", "f");
  for (const [changes, reason] of [
    [{ role: "core" }, "the pipe leads to another process"],
    [{ runId: otherRun }, `server run id ${otherRun} differs from expected ${RUN}`],
  ] as const) {
    const pipe = new Pipe();
    const { connect, seen } = linked(pipe);
    const connected = connect();
    await turns();
    pipe.answer(changes);
    assert.deepEqual(await connected, windowRefusal(`the link to the guardian: IPC_FRAME_MALFORMED: ${reason}`));
    await turns();
    assert.deepEqual([pipe.destroyed, seen.lost], [true, 0]);
  }

  // The guardian takes the connection and goes.
  const pipe = new Pipe();
  const left = linked(pipe);
  const connected = left.connect();
  await turns();
  pipe.push(null);
  const gone = "the link to the guardian: IPC_PEER_GONE: peer closed between frames";
  assert.deepEqual(await connected, windowRefusal(gone));
  assert.equal(left.seen.lost, 0);
});

test("a link that ends by itself is told once, and what is told after it is logged as not sent", async () => {
  const { link, pipe, seen, lines } = await up();
  pipe.push(null);
  await turns();
  assert.equal(seen.lost, 1);
  link.tell(SHELL_READY, {});
  pass(3 * BEAT_MS);
  await turns();
  const detail = "not sent: the connection to guardian has ended (peer closed between frames)";
  assert.deepEqual(lines, [
    ["guardian.notSent", { method: SHELL_READY, error: errorObject("IPC_PEER_GONE", GUARDIAN, detail) }],
  ]);
  assert.deepEqual([seen.lost, pipe.got], [1, []]);
  // The end has nothing to wait for.
  let closed = 0;
  link.end(() => (closed += 1));
  assert.equal(closed, 1);
});

test("a message that finds no room is logged as not sent, with its method, and who told it hears that", async () => {
  const { link, pipe, lines } = await up();
  let notSent = 0;
  const count = () => (notSent += 1);
  link.tell(SHELL_READY, {}, count);
  await turns();
  pipe.reading = false;
  // Each is a good part of the largest message, so a few of them fill the queue.
  const long = { ...GONE, reason: "x".repeat(900_000) };
  for (let i = 0; i < 8; i++) link.tell(SHELL_RENDERER_GONE, long);
  assert.equal(notSent, 0);
  link.tell(SHELL_READY, {}, count);
  pass(100);
  await turns();
  assert.equal(notSent, 1);
  assert.ok(lines.length > 1);
  const last = lines.at(-1) as [string, { method: string; error: ErrorObject }];
  assert.deepEqual([last[0], last[1].method, last[1].error.code], ["guardian.notSent", SHELL_READY, "IPC_TIMEOUT"]);
});

test("the guardian says which windows were open before", async () => {
  const windows: ShellWindows = {
    windows: [{ number: 1, kind: "main", params: {}, place: { x: 5, y: 6, width: 700, height: 500, maximized: false } }],
    next: 4,
  };
  const { link, pipe, lines } = await up();
  const asked = link.windowsBefore();
  await turns();
  const { id, ...question } = pipe.got[0] as Pipe["got"][number];
  assert.deepEqual(question, { method: SHELL_WINDOWS_BEFORE, params: {} });
  // What the shell did not ask for does not count.
  pipe.send({ method: SESSION_DONE, params: {} });
  pipe.send({ id, result: windows });
  assert.deepEqual(await asked, windows);
  assert.deepEqual(lines, []);

  const refused = link.windowsBefore();
  await turns();
  const data = errorObject("IPC_PEER_GONE", GUARDIAN, "a test");
  pipe.send({ id: pipe.got[1]?.id, error: { code: 1, message: "a test", data } });
  assert.equal(await refused, null);
  assert.deepEqual(lines, [["guardian.notAnswered", { method: SHELL_WINDOWS_BEFORE, error: data }]]);
});

test("the shell hears why core stays off, also when the guardian says it before anybody listens", async () => {
  const { link, pipe } = await up();
  const ended = (role: string, detail?: string) => {
    const error = detail === undefined ? {} : { error: errorObject("PROC_STAYS_OFF", { component: role }, detail) };
    pipe.send({ method: PROC_ENDED, params: { role, instance: role, lastLogLines: [], ...error } });
  };
  // Another process and a clean end are nothing to a shell.
  const all = async (detail: string) => {
    ended("audio", "another reason");
    ended("core", detail);
    ended("core");
    ended("audio", "another reason");
    await turns();
  };
  const heard: string[] = [];
  await all("early");
  link.onCoreOff((error) => heard.push(error.englishDetail));
  assert.deepEqual(heard, ["early"]);
  await all("late");
  assert.deepEqual(heard, ["early", "late"]);
  link.end(() => {});
  await all("too late");
  assert.deepEqual(heard, ["early", "late"]);
});

test("a question that finds no room is over, and a shell without a guardian had no windows", async () => {
  const { link, pipe, lines } = await up();
  pipe.reading = false;
  const long = { ...GONE, reason: "x".repeat(900_000) };
  for (let i = 0; i < 8; i++) link.tell(SHELL_RENDERER_GONE, long);
  const asked = link.windowsBefore();
  pass(100);
  assert.equal(await asked, null);
  assert.equal(lines.at(-1)?.[0], "guardian.notAnswered");

  const alone = linked(MISSING);
  assert.equal(await alone.link.connect(null), null);
  assert.equal(await alone.link.windowsBefore(), null);
  assert.deepEqual(alone.lines, []);
});

test("the end waits until all that was told has left, and takes nothing more", async () => {
  const { link, pipe, lines, seen } = await up();
  pipe.reading = false;
  link.tell(SHELL_RENDERER_GONE, GONE);
  link.tell(SESSION_DONE, {});
  let closed = 0;
  link.end(() => (closed += 1));
  link.tell(SHELL_RENDERER_GONE, GONE);
  await turns();
  assert.deepEqual([pipe.got, closed], [[], 0]);
  pipe.read1();
  await turns();
  assert.equal(closed, 0, "the goodbye is still on its way");
  pipe.read1();
  await turns();
  assert.deepEqual([pipe.names(), closed], [[SHELL_RENDERER_GONE, SESSION_DONE], 1]);
  // The shell ends the link when the user closes the main window, and once more when it ends.
  link.end(() => (closed += 1));
  assert.deepEqual([closed, lines, seen.lost], [2, [], 0]);
});

test("a shell that ends while the goodbye is on its way waits for it, and says no second one", async () => {
  const { link, pipe, lines } = await up();
  pipe.reading = false;
  const closed: string[] = [];
  for (const which of ["window", "shell"]) {
    link.tell(SESSION_DONE, {});
    link.end(() => closed.push(which));
  }
  await turns();
  assert.deepEqual(closed, []);
  pipe.read1();
  await turns();
  assert.deepEqual([pipe.names(), closed, lines], [[SESSION_DONE], ["window", "shell"], []]);
});

test("a shell without a guardian, or without one yet, ends at once", async () => {
  const alone = linked(MISSING);
  alone.link.tell(SHELL_PIN_CHECK, PIN_CHECK);
  assert.equal(await alone.link.connect(null), null);
  alone.link.tell(SHELL_READY, {});
  const early = linked(MISSING);
  void early.connect();
  let closed = 0;
  for (const { link } of [alone, early]) link.end(() => (closed += 1));
  assert.equal(closed, 2);
  pass(CONNECT_LIMIT_MS);
  // It has stopped looking for the pipe.
  assert.deepEqual([alone.seen, early.seen, alone.lines], [{ attempts: 0, lost: 0 }, { attempts: 1, lost: 0 }, []]);
});
