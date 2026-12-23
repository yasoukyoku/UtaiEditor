// SPDX-License-Identifier: GPL-3.0-or-later
// Time is made up in all of these tests but three: the timers and performance.now() go on when a test says so.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import net from "node:net";
import { Duplex } from "node:stream";
import test, { afterEach, beforeEach, mock } from "node:test";
import type { Mock, TestContext } from "node:test";
import {
  HANDSHAKE_TIMEOUT_MS,
  PIPE_PREFIX,
  PROTOCOL_MAJOR,
  PROTOCOL_MINOR,
} from "../../../ui/src/generated/protocol/constants.ts";
import { SESSION_HELLO, SETTINGS_CHANGED, TASK_LIST } from "../../../ui/src/generated/protocol/methods.ts";
import type {
  ErrorObject,
  Hello,
  HelloResult,
  SessionStatsResult,
} from "../../../ui/src/generated/protocol/types.ts";
import { QpcClock } from "../src/plain/clock.ts";
import type { CoreSender, Sending } from "../src/plain/connection.ts";
import { rpcError } from "../src/plain/envelope.ts";
import type { RpcError } from "../src/plain/envelope.ts";
import { errorObject } from "../src/plain/errors.ts";
import { encodeFrame } from "../src/plain/framing.ts";
import { Link } from "../src/plain/link.ts";
import type { LinkEvent } from "../src/plain/link.ts";
import type { PipeOpen } from "../src/plain/pipeOpen.ts";

const REFUSED_MS = 5000;
const STABLE_MS = 5000;
const TICK_MS = 250;
const SEND_WAIT_MS = 100;
/** How long the stream of an attempt may take to say that it is open. */
const OPEN_MS = 250;
/** Longer than everything that the link waits for. */
const LONG_MS = 15_000;

const RUN = "0123456789abcdef0123456789abcdef";
const HELLO: Hello = {
  protocol: { major: PROTOCOL_MAJOR, minor: PROTOCOL_MINOR },
  role: "shell",
  instance: "test",
  pid: 1,
  processStartTime: "0",
  buildId: "test",
  capabilities: [],
  maxMessageBytes: 1000,
  qpcFrequency: 10_000_000,
};

/** The date when a test starts; performance.now() starts at 0, as it does with a process. */
const DATE = 1_700_000_000_000;

/** The pid of the pipe's server that comes with each stream; core's hello says 2. */
const SERVER_PID = 7;
/** What the pipe module gives, as utai-ipc makes them, when the pipe cannot be opened. */
const DENIED = { component: "core", os_error: 5 };
const OWNER = errorObject("IPC_CONNECTION_FAILED", DENIED, "pipe owner is not the current user: Win32 5");
const LABEL = errorObject("IPC_CONNECTION_FAILED", DENIED, "pipe integrity is below this process: Win32 5");
const MISSING = errorObject("IPC_CONNECTION_FAILED", { component: "core", os_error: 2 }, "CreateFileW: Win32 2");
const BUSY = errorObject("IPC_TIMEOUT", { component: "core", timeout_ms: 0 }, "pipe connect deadline exceeded");
const BAD_RUN_TEXT = "run id must be 32 lowercase hexadecimal digits";
const BAD_RUN = errorObject("IPC_FRAME_MALFORMED", { component: "shell" }, BAD_RUN_TEXT);

beforeEach(() => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: DATE });
  // Both run on with the made-up time, but they are two clocks, and a test can set the date apart.
  const date = Date.now.bind(Date);
  mock.method(performance, "now", () => date() - DATE);
});
afterEach(() => {
  mock.timers.reset();
  mock.restoreAll();
});

const frame = (body: object) => encodeFrame(JSON.stringify({ jsonrpc: "2.0", ...body }));
const FATAL = Buffer.from("Content-Length: bad\r\n\r\n");
/** A frame that is cut off after five bytes of its body. */
const HALF = Buffer.from("Content-Length: 10\r\n\r\nabcde");
/** Core's answer to the hello. */
const answer = (changes: Partial<HelloResult> = {}) =>
  frame({ id: 0, result: { ...HELLO, role: "core", instance: "c1", pid: 2, runId: RUN, ...changes } });
const refusal = (error: ErrorObject) => frame({ id: 0, error: rpcError(-32600, error) });
const range = (from: number, count: number) => Array.from({ length: count }, (_, i) => from + i);
/** Notifications of core with these numbers, and what is heard of them. */
const notes = (from: number, count: number) =>
  Buffer.concat(
    range(from, count).map((value) => frame({ method: SETTINGS_CHANGED, params: { key: "core", value } })),
  );
const noted = (generation: number, from: number, count: number) =>
  range(from, count).map((n) => `core ${generation} ${SETTINGS_CHANGED} ${n}`);

/** A message of the shell, as core reads it. */
interface Message {
  readonly method: string;
  readonly params: unknown;
}

/** The shell's end of a stream in memory. */
class Wire extends Duplex {
  /** Whether core reads; while it does not, a frame that is written stays on its way. */
  reading = true;
  readonly got: Message[] = [];

  override _read(): void {}

  override _write(chunk: Buffer, _encoding: BufferEncoding, done: () => void): void {
    this.got.push(JSON.parse(chunk.subarray(chunk.indexOf("\r\n\r\n") + 4).toString()) as Message);
    if (this.reading) done();
  }

  /** The stream fails before core has answered, and this is Node's code for the reason. */
  fail(code: string): Promise<void> {
    this.destroy(Object.assign(new Error("quotes the path"), { code }));
    return turns();
  }

  /** The pipe is open, and these are the first bytes of core. */
  greet(first: Buffer | null = answer()): Promise<void> {
    this.emit("connect");
    return this.core(first);
  }

  /** Core sends this; null is its end. */
  core(wire: Buffer | null): Promise<void> {
    this.push(wire);
    return turns();
  }
}

type Stats = { stats: SessionStatsResult; generation: number } & Record<string, unknown>;

interface Started<S> {
  readonly link: Link;
  readonly clock: QpcClock;
  /** One for each attempt that opened the pipe. */
  readonly streams: S[];
  /** The errors with which the next attempts cannot open the pipe, in their order; after them the pipe opens. */
  readonly refusals: ErrorObject[];
  /** The attempts so far, also those that could not open the pipe. */
  attempts: number;
  readonly events: LinkEvent[];
  readonly reports: Stats[];
  /** Events and reports in a few words, in their order. */
  readonly heard: string[];
  /** Called with each event, and with each report. */
  react?: (event: LinkEvent) => void;
  onReport?: () => void;
}

/**
 * A link that has started, and everything that it tells. Its attempts fail with `refusals` first, as the pipe module
 * tells them, and then each gets a stream of `open` with the pid SERVER_PID.
 */
function start<S extends Duplex>(open: () => S, refusals: ErrorObject[] = []): Started<S> {
  const streams: S[] = [];
  const opens = (): PipeOpen => {
    started.attempts += 1;
    const error = started.refusals.shift();
    if (error !== undefined) return { error };
    const stream = open();
    streams.push(stream);
    return { stream, serverPid: SERVER_PID };
  };
  const clock = new QpcClock(process.hrtime.bigint);
  const onEvent = (event: LinkEvent) => {
    started.events.push(event);
    started.heard.push(words(event));
    started.react?.(event);
  };
  const report = (stats: object) => {
    started.reports.push(stats as Stats);
    started.heard.push(`stats ${(stats as Stats).generation}`);
    started.onReport?.();
  };
  const link = new Link(opens, HELLO, RUN, clock, onEvent, report);
  const started: Started<S> = { link, clock, streams, refusals, attempts: 0, events: [], reports: [], heard: [] };
  link.start();
  return started;
}
const inMemory = (...refusals: ErrorObject[]) => start(() => new Wire(), refusals);
/** A link that is up, on a stream in memory. */
async function up(): Promise<Started<Wire>> {
  const started = inMemory();
  await last(started).greet();
  assert.deepEqual(news(started), ["up 1"]);
  return started;
}

/** The stream of the last attempt. */
function last<S>({ streams }: Started<S>): S {
  return streams.at(-1) ?? assert.fail("no attempt");
}
/** What was heard since the last call, without ticks. */
const news = ({ heard }: Started<unknown>) => heard.splice(0).filter((word) => word !== "tick");
/** What the relay gets when the link is up. */
function sender({ events }: Started<unknown>) {
  const event = events.findLast((event) => event.kind === "up");
  return event?.sender ?? assert.fail("not up");
}
/** Core reads nothing more, and messages are sent until one has to wait. */
function fill(started: Started<Wire>): void {
  last(started).reading = false;
  const params = { key: "x".repeat(800), value: 1 };
  for (let i = 0; i < 100; i++) if (sender(started).notify(SETTINGS_CHANGED, params).kind === "waits") return;
  assert.fail("the queue has no bound");
}

/** An event in a few words. */
function words(event: LinkEvent): string {
  switch (event.kind) {
    case "up":
      return `up ${event.generation}`;
    case "core": {
      const { generation, event: core } = event;
      if (core.kind !== "message" || core.message.kind !== "notification") return `core ${generation} ${core.kind}`;
      const { method, params } = core.message;
      return `core ${generation} ${method} ${(params as { value: number }).value}`;
    }
    case "waited":
      return `waited ${event.generation} ${event.ticket} ${event.error?.englishDetail ?? "sent"}`;
    case "down":
      return `down ${event.generation} ${event.reason}`;
    case "unreachable":
      return `unreachable ${event.error.code} ${event.permanent}`;
    case "tick":
      return "tick";
    case "failed":
      return `failed ${event.message}`;
  }
}

const turn = () => new Promise<void>((resolve) => void setImmediate(resolve));
/** Enough for everything that does not wait for time or for a pipe. */
async function turns(): Promise<void> {
  for (let i = 0; i < 5; i++) await turn();
}
/** Fails a test that waits in vain: the turns would go on after the limit of the test runner and keep the process alive. */
async function until(condition: () => boolean): Promise<void> {
  const deadline = process.hrtime.bigint() + 30_000_000_000n;
  while (!condition()) {
    assert.ok(process.hrtime.bigint() < deadline, `not within 30 s: ${condition}`);
    await turn();
  }
}
/** Time passes while the thread is free, so every timer runs when it is due. */
async function pass(ms: number): Promise<void> {
  for (let i = 0; i < ms; i++) mock.timers.tick(1);
  await turns();
}
/** Waits for the next attempt and tells how long that took. */
async function pause(started: Started<unknown>): Promise<number> {
  const before = Date.now();
  const attempts = started.attempts;
  while (started.attempts === attempts && Date.now() < before + LONG_MS) mock.timers.tick(1);
  await turns();
  return Date.now() - before;
}

const pipeName = () => `${PIPE_PREFIX}test-${randomUUID()}`;
/** A named pipe of core, with what it does with each connection. */
async function pipe(t: TestContext, name: string, serve: (socket: net.Socket) => void) {
  const sockets: net.Socket[] = [];
  const server = net.createServer((socket) => {
    // How this end fares is not what the tests are about.
    socket.on("error", () => {});
    sockets.push(socket);
    serve(socket);
  });
  server.listen(name);
  await once(server, "listening");
  const close = async () => {
    server.close();
    for (const socket of sockets) socket.destroy();
    await once(server, "close");
  };
  t.after(close);
  return { sockets, close };
}
const greet = (socket: net.Socket) => void socket.write(answer());

test("the link hands core s messages over and connects again after a loss", async () => {
  const started = await up();
  await last(started).core(notes(1, 1));
  assert.deepEqual(news(started), noted(1, 1, 1));
  await last(started).core(null);
  assert.deepEqual(news(started), ["stats 1", "down 1 peerClosed"]);
  await pause(started);
  await last(started).greet();
  assert.deepEqual(news(started), ["up 2"]);
  await last(started).core(notes(2, 2));
  assert.deepEqual(news(started), noted(2, 2, 2));
  assert.equal(started.link.stop(), true);
  assert.deepEqual(news(started), ["stats 2"]);
  const received = started.reports.map(({ stats }) => stats.byMethod[SETTINGS_CHANGED]?.msgsIn);
  assert.deepEqual(received, [1, 2]);
});

test("a connection is told with its peer and its sender, and its end with the cause and the counts", async () => {
  const started = await up();
  // The pid is that of the pipe's server; the counts keep the one of core's hello.
  const peer = { role: "core", instance: "c1", buildId: "test", protocol: HELLO.protocol, pid: SERVER_PID };
  const core = sender(started);
  assert.deepEqual(started.events.splice(0), [{ kind: "up", generation: 1, sender: core, peer, attempts: 1 }]);
  assert.deepEqual(core.request(TASK_LIST, {}), { id: 1, sending: { kind: "sent" } });
  assert.deepEqual(last(started).got.map(({ method }) => method), [SESSION_HELLO, TASK_LIST]);
  await last(started).core(null);
  const error = errorObject("IPC_PEER_GONE", { component: "core" }, "peer closed between frames");
  assert.deepEqual(started.events, [{ kind: "down", generation: 1, reason: "peerClosed", error, longestDelayMs: 0 }]);
  const { stats, ...fields } = started.reports[0] ?? assert.fail("no report");
  assert.deepEqual(Object.keys(stats.byMethod).sort(), [SESSION_HELLO, TASK_LIST]);
  assert.deepEqual(fields, {
    unsentFrames: 0,
    inboundWaits: 0,
    discardedEvents: 0,
    panickedThreads: 0,
    uncountedFrames: 0,
    uncountedBytes: 0,
    peer: "core",
    peerPid: 2,
    generation: 1,
  });
});

test("attempts count the tries since the last connection", async () => {
  const started = inMemory();
  await last(started).fail("ENOENT");
  await pause(started);
  // This was an attempt too, but takes no generation.
  await last(started).greet(answer({ role: "audio" }));
  await pause(started);
  await last(started).greet();
  await last(started).core(null);
  await pause(started);
  await last(started).fail("ENOENT");
  await pause(started);
  await last(started).greet();
  const counts = started.events.flatMap((event) => {
    if (event.kind === "up") return [`up ${event.generation}: ${event.attempts}`];
    return event.kind === "unreachable" ? [`failed: ${event.attempts}`] : [];
  });
  assert.deepEqual(counts, ["failed: 1", "failed: 2", "up 1: 3", "failed: 1", "up 2: 2"]);
});

test("the clock takes the frequency that core's hello gives", async () => {
  const before = process.hrtime.bigint();
  const started = inMemory();
  const after = process.hrtime.bigint();
  await last(started).greet(answer({ qpcFrequency: 20_000_000 }));
  assert.equal(started.clock.frequency, 20_000_000);
  // The connection that it came on counts its start in that frequency too, in which a tick is 50 ns.
  started.link.stop();
  const since = BigInt(started.reports[0]?.stats.sinceQpc ?? assert.fail("no report"));
  assert.ok(before / 50n <= since && since <= after / 50n + 1n, `${since}`);
  // A number that is no frequency keeps the assumed one, and so does a peer that is refused.
  for (const [changes, outcome] of [
    [{ qpcFrequency: 0 }, "up 1"],
    [{ qpcFrequency: -5 }, "up 1"],
    [{ role: "audio" }, "unreachable IPC_FRAME_MALFORMED true"],
    [{ runId: RUN.replaceAll("0", "f") }, "unreachable IPC_FRAME_MALFORMED true"],
    [{ protocol: { major: PROTOCOL_MAJOR + 1, minor: 0 } }, "unreachable PROTOCOL_VERSION_MISMATCH true"],
  ] as const) {
    const other = inMemory();
    await last(other).greet(answer({ qpcFrequency: 20_000_000, ...changes }));
    assert.deepEqual([other.clock.frequency, news(other).at(-1)], [10_000_000, outcome], JSON.stringify(changes));
  }
});

test("a later core that gives no frequency keeps the one before, and one that gives it sets it", async () => {
  const started = inMemory();
  await last(started).greet(answer({ qpcFrequency: 24_000_000 }));
  const frequencies = [started.clock.frequency];
  for (const qpcFrequency of [0, 20_000_000]) {
    await last(started).core(null);
    await pause(started);
    await last(started).greet(answer({ qpcFrequency }));
    frequencies.push(started.clock.frequency);
  }
  assert.deepEqual(frequencies, [24_000_000, 24_000_000, 20_000_000]);
  assert.deepEqual(news(started), ["up 1", "stats 1", "down 1 peerClosed", "up 2", "stats 2", "down 2 peerClosed", "up 3"]);
});

test("core s hello gives the frequency of the counter, which the next hello then states", async () => {
  const started = inMemory();
  await last(started).greet(answer({ qpcFrequency: 24_000_000 }));
  assert.equal(started.clock.frequency, 24_000_000);
  await last(started).core(null);
  await pause(started);
  // Also after an attempt whose stream failed before it was open, and so sent no hello.
  await last(started).fail("ENOENT");
  await pause(started);
  await last(started).greet();
  const hellos = started.streams.map(({ got }) => got[0]?.params);
  assert.deepEqual(hellos, [HELLO, undefined, { ...HELLO, qpcFrequency: 24_000_000 }]);
});

test("what became of a message that waited is told with the connection, at the latest before its end", async () => {
  const started = await up();
  fill(started);
  await pass(SEND_WAIT_MS - 1);
  assert.equal(sender(started).request(TASK_LIST, {}).sending.kind, "waits");
  await pass(1);
  assert.deepEqual(news(started), ["waited 1 1 not sent: the queue to core had no room"]);
  await last(started).core(null);
  const lost = "not sent: the connection to core has ended (peer closed between frames)";
  assert.deepEqual(news(started), [`waited 1 2 ${lost}`, "stats 1", "down 1 peerClosed"]);
});

test("a peer that is not core is refused for good", async () => {
  const started = inMemory();
  await last(started).greet(Buffer.concat([answer({ role: "audio", pid: 3 }), notes(1, 2), HALF]));
  // It had answered, so its counts are there, under the number that the next connection gets.
  assert.deepEqual(started.heard.splice(0), ["stats 1", "unreachable IPC_FRAME_MALFORMED true"]);
  const detail = "the peer of the core pipe says that it is audio";
  const error = errorObject("IPC_FRAME_MALFORMED", { component: "audio" }, detail);
  assert.deepEqual(started.events, [{ kind: "unreachable", error, permanent: true, attempts: 1 }]);
  const { peer, peerPid, uncountedBytes } = started.reports[0] ?? assert.fail("no report");
  assert.deepEqual([peer, peerPid, uncountedBytes], ["audio", 3, 5]);
  assert.ok(last(started).destroyed);
  assert.equal(await pause(started), REFUSED_MS);
  await last(started).greet();
  assert.deepEqual(news(started), ["up 1"]);
  // After a connection too.
  await last(started).core(null);
  await pause(started);
  await last(started).greet(answer({ role: "audio" }));
  await pause(started);
  await last(started).greet();
  assert.deepEqual(news(started), [
    "stats 1",
    "down 1 peerClosed",
    "stats 2",
    "unreachable IPC_FRAME_MALFORMED true",
    "up 2",
  ]);
});

test("a peer of another protocol version is refused for good", async () => {
  const started = inMemory();
  await last(started).greet(answer({ protocol: { major: PROTOCOL_MAJOR + 1, minor: 0 } }));
  assert.deepEqual(news(started), ["unreachable PROTOCOL_VERSION_MISMATCH true"]);
  assert.equal(await pause(started), REFUSED_MS);
});

test("another owner, a lower label and a bad run id are permanent, a missing or busy pipe is not", async () => {
  for (const [error, permanent] of [
    [OWNER, true],
    [LABEL, true],
    [BAD_RUN, true],
    [MISSING, false],
    [BUSY, false],
  ] as const) {
    const started = inMemory(error);
    // Told by start() itself, with the error object as the pipe module gave it, and without a stream.
    assert.deepEqual([started.events, started.streams], [[{ kind: "unreachable", error, permanent, attempts: 1 }], []]);
    assert.equal(await pause(started), permanent ? REFUSED_MS : 100, error.englishDetail);
    started.link.stop();
  }
});

test("a stream that fails before core has answered ends as a stream does, and is not permanent", async () => {
  for (const code of ["EPERM", "ENOENT", "EMFILE"]) {
    const started = inMemory();
    await last(started).fail(code);
    const error = errorObject("IPC_PEER_GONE", { component: "core" }, `stream read failed: ${code}`);
    assert.deepEqual(started.events, [{ kind: "unreachable", error, permanent: false, attempts: 1 }]);
    assert.equal(await pause(started), 100);
    started.link.stop();
  }
});

test("a pipe that cannot be opened is told from start() or after the pause, also to a handler that stops", async () => {
  // A handler that is there before the start: the first attempt is told before start() returns.
  const heard: string[] = [];
  let opened = 0;
  const link: Link = new Link(
    () => {
      opened += 1;
      return { error: MISSING };
    },
    HELLO,
    RUN,
    new QpcClock(process.hrtime.bigint),
    (event) => {
      heard.push(words(event));
      if (event.kind === "unreachable") heard.push(`stopped ${link.stop()}`);
    },
    () => heard.push("stats"),
  );
  link.start();
  assert.deepEqual([opened, heard], [1, ["unreachable IPC_CONNECTION_FAILED false", "stopped false"]]);
  await pass(LONG_MS);
  assert.deepEqual([opened, heard.length], [1, 2]);
  // An attempt after the pause, here after a stream that failed: the stop from its handler is the last thing too.
  const started = inMemory();
  const stopped: boolean[] = [];
  started.react = (event) => {
    if (event.kind === "unreachable" && event.error.code === MISSING.code) stopped.push(started.link.stop());
  };
  started.refusals.push(MISSING);
  await last(started).fail("ENOENT");
  await pass(LONG_MS);
  const told = ["unreachable IPC_PEER_GONE false", "unreachable IPC_CONNECTION_FAILED false"];
  assert.deepEqual([stopped, news(started), started.attempts, started.streams.length], [[false], told, 2, 1]);
});

test("a hello that fails is told once, by its cause", async () => {
  const missing = errorObject("PROTOCOL_CAPABILITY_MISSING", { component: "shell", capability: "x" }, "no x");
  const full = { code: "CORE_PEER_REFUSED", params: { role: "shell", pid: 1 }, englishDetail: "full" };
  for (const [first, expected] of [
    [answer({ runId: RUN.replaceAll("0", "f") }), "IPC_FRAME_MALFORMED true"],
    [refusal(missing), "PROTOCOL_CAPABILITY_MISSING true"],
    [refusal(full), "CORE_PEER_REFUSED false"],
    // The connection tells what is wrong with these as a message of core first.
    [FATAL, "IPC_FRAME_MALFORMED true"],
    [Buffer.concat([answer(), FATAL]), "IPC_FRAME_MALFORMED true"],
    [null, "IPC_PEER_GONE false"],
  ] as const) {
    const started = inMemory();
    await last(started).greet(first);
    assert.deepEqual(started.heard, [`unreachable ${expected}`]);
  }
});

test("the pauses grow to the last step and start over after a stable connection", async () => {
  const started = inMemory();
  const pauses: number[] = [];
  for (let i = 0; i < 6; i++) {
    await last(started).fail("ENOENT");
    pauses.push(await pause(started));
  }
  assert.deepEqual(pauses, [100, 250, 500, 1000, 1000, 1000]);
  // A peer that does not answer the hello is one failure more.
  last(started).emit("connect");
  await pass(HANDSHAKE_TIMEOUT_MS);
  assert.equal(news(started).at(-1), "unreachable IPC_TIMEOUT false");
  assert.equal(await pause(started), 1000);
  // A connection that ended before it was stable goes on with the count; a stable one starts it over.
  for (const [stayed, expected] of [
    [STABLE_MS - 1, 1000],
    [STABLE_MS, 100],
    [0, 250],
  ] as const) {
    await last(started).greet();
    await pass(stayed);
    await last(started).core(null);
    assert.equal(await pause(started), expected, `up for ${stayed} ms`);
  }
});

test("a permanent cause has a pause of its own and counts as a failure", async () => {
  const started = inMemory(OWNER, MISSING);
  for (const expected of [REFUSED_MS, 250]) assert.equal(await pause(started), expected);
});

test("after a connection that was up the pause is a short one, whatever ended it", async () => {
  const started = await up();
  await last(started).core(FATAL);
  assert.deepEqual(news(started), ["core 1 protocolError", "stats 1", "down 1 fatalFraming"]);
  assert.equal(await pause(started), 100);
});

test("the pipe of core is found when it is there and again after it was gone", async () => {
  // Missing, as the pipe module tells it with utai-ipc's error object.
  const started = inMemory(MISSING);
  for (const generation of [1, 2]) {
    assert.deepEqual(started.events.at(-1), { kind: "unreachable", error: MISSING, permanent: false, attempts: 1 });
    news(started);
    await pause(started);
    await last(started).greet();
    await last(started).core(null);
    assert.deepEqual(news(started), [`up ${generation}`, `stats ${generation}`, `down ${generation} peerClosed`]);
    started.refusals.push(MISSING);
    await pause(started);
  }
  started.link.stop();
  assert.deepEqual([started.attempts, started.streams.length], [5, 2]);
});

test("without core the link keeps trying and the main thread hears from it", async () => {
  const started = inMemory();
  const ticks = () => started.heard.splice(0).filter((word) => word === "tick").length;
  // Core does not answer our hello; then there is no pipe for a while.
  last(started).emit("connect");
  await pass(HANDSHAKE_TIMEOUT_MS);
  assert.deepEqual(started.events.at(-1)?.kind, "unreachable");
  for (let i = 0; i < 5; i++) {
    await pause(started);
    await last(started).fail("ENOENT");
  }
  await pause(started);
  assert.equal(ticks(), Math.floor(performance.now() / TICK_MS));
  // Nothing waits for a link that is up.
  await last(started).greet();
  await pass(LONG_MS);
  assert.deepEqual(started.heard.splice(0), ["up 1"]);
  await last(started).core(null);
  await pass(TICK_MS);
  assert.equal(ticks(), 1);
});

test("as long as a stream that was given up has not closed there is no second attempt", async () => {
  const started = inMemory();
  let close = () => {};
  // The stream does not say that it is open, and its close takes long.
  last(started)._destroy = (_error, done) => (close = () => done(null));
  await pass(30_000);
  assert.ok(last(started).destroyed);
  assert.deepEqual([started.streams.length, started.heard.splice(0)], [1, Array(30_000 / TICK_MS).fill("tick")]);
  close();
  await turns();
  assert.deepEqual(news(started), ["unreachable IPC_TIMEOUT false"]);
  assert.equal(await pause(started), 100);
});

test("the end tells how late a timer was during the connection", async () => {
  const started = inMemory();
  const delay = () => {
    const event = started.events.at(-1);
    return event?.kind === "down" ? event.longestDelayMs : assert.fail("still up");
  };
  const first = last(started);
  first.emit("connect");
  // The thread stands still before the connection is up, then for a longer and for a shorter time.
  mock.timers.tick(4000);
  await first.core(answer());
  for (const ms of [1000, 400]) {
    await pass(1000);
    mock.timers.tick(ms);
  }
  await pass(1000);
  await first.core(null);
  assert.equal(delay(), 750);
  // The next connection counts anew, and its end may be seen before the timer runs at all.
  await pause(started);
  await last(started).greet();
  mock.timers.setTime(Date.now() + 700.6);
  await last(started).core(null);
  assert.equal(delay(), 450);
});

test("a date that is set ahead is no time that has passed", async () => {
  const started = inMemory();
  await last(started).fail("ENOENT");
  await pause(started);
  await last(started).greet();
  // Windows sets the date an hour ahead while the connection is up.
  const date = Date.now.bind(Date);
  mock.method(Date, "now", () => date() + 3_600_000);
  await pass(1000);
  await last(started).core(null);
  const event = started.events.at(-1);
  assert.equal(event?.kind === "down" && event.longestDelayMs, 0);
  // The connection was short, so the pauses go on from where they were.
  assert.equal(await pause(started), 250);
});

test("one batch at a time", async () => {
  const started = inMemory();
  const wire = last(started);
  let depth = 0;
  let deepest = 0;
  started.react = (event) => {
    deepest = Math.max(deepest, ++depth);
    // More comes while an event is being handled.
    if (event.kind === "up") wire.push(notes(4, 1));
    if (started.events.length === 2) {
      wire.push(notes(5, 1));
      wire.push(null);
    }
    depth--;
  };
  await wire.greet(Buffer.concat([answer(), notes(1, 3)]));
  assert.deepEqual(news(started), ["up 1", ...noted(1, 1, 5), "stats 1", "down 1 peerClosed"]);
  assert.equal(deepest, 1);
});

test("after a full batch the main thread gets a moment before the next", async () => {
  const started = await up();
  const other = () => {
    started.heard.push("another task");
    if (started.events.length < 151) setImmediate(other);
  };
  setImmediate(other);
  await last(started).core(notes(0, 150));
  const batches = [noted(1, 0, 64), noted(1, 64, 64), noted(1, 128, 22)];
  assert.deepEqual(news(started), batches.flatMap((batch) => [...batch, "another task"]));
});

test("a stop closes the connection and ends the thread", async (t) => {
  const name = pipeName();
  const { sockets } = await pipe(t, name, greet);
  const started = start(() => net.connect(name));
  await until(() => started.events.length > 0);
  let closed = false;
  sockets[0]?.resume().on("close", () => (closed = true));
  assert.equal(started.link.stop(), true);
  assert.deepEqual(news(started), ["up 1", "stats 1"]);
  await until(() => closed);
  await pass(LONG_MS);
  assert.deepEqual([started.streams.length, started.heard], [1, []]);
});

test("a link that was stopped does not start again", async () => {
  const opened: Wire[] = [];
  const heard: string[] = [];
  const link = new Link(
    () => {
      const wire = new Wire();
      opened.push(wire);
      return { stream: wire, serverPid: SERVER_PID };
    },
    HELLO,
    RUN,
    new QpcClock(process.hrtime.bigint),
    (event) => heard.push(words(event)),
    () => heard.push("stats"),
  );
  // Before it ever started, and after it ran.
  link.stop();
  link.start();
  await pass(LONG_MS);
  assert.deepEqual([opened.length, heard], [0, []]);
  const started = inMemory();
  await pass(TICK_MS);
  started.link.stop();
  started.heard.length = 0;
  started.link.start();
  await pass(LONG_MS);
  assert.deepEqual([started.streams.length, started.heard], [1, []]);
});

test("a stop after core is gone still leaves one report", async () => {
  const started = await up();
  await last(started).core(null);
  assert.equal(started.link.stop(), false, "the link has closed it");
  await pass(LONG_MS);
  assert.deepEqual([started.streams.length, started.heard], [1, ["stats 1", "down 1 peerClosed"]]);
});

test("a stop while the link waits for the main thread leaves one report", async () => {
  // Messages wait for their turn; in the second case the end of the connection waits behind them.
  for (const ends of [false, true]) {
    const started = await up();
    last(started).push(notes(0, 200));
    if (ends) last(started).destroy();
    await turn();
    assert.equal(started.link.stop(), true);
    assert.deepEqual(news(started), [...noted(1, 0, 128), "stats 1"]);
    assert.equal(started.reports[0]?.stats.byMethod[SETTINGS_CHANGED]?.msgsIn, 200);
    await pass(LONG_MS);
    assert.deepEqual([started.streams.length, started.heard], [1, []]);
  }
});

test("a second stop waits for the report of the first", async () => {
  const started = await up();
  const second: boolean[] = [];
  started.onReport = () => second.push(started.link.stop());
  assert.equal(started.link.stop(), true);
  assert.equal(started.link.stop(), false);
  assert.deepEqual([second, news(started)], [[false], ["stats 1"]]);
});

test("a stop while the pipe opens prevents the connection", async (t) => {
  const name = pipeName();
  const got: Buffer[] = [];
  const { sockets } = await pipe(t, name, (socket) => socket.on("data", (chunk) => got.push(chunk)));
  const started = start(() => net.connect(name));
  assert.equal(started.link.stop(), false, "there was no connection");
  await once(last(started), "close");
  // A later connection shows that core has seen this one.
  const other = net.connect(name).end();
  await until(() => sockets.length === 2);
  await once(other, "close");
  assert.deepEqual([got, started.heard], [[], []]);
});

test("a stop waits until the link thread has reported", async () => {
  const started = await up();
  last(started).reading = false;
  await last(started).core(FATAL);
  // The connection has ended, but our last notice has a second to leave.
  assert.deepEqual(news(started), ["core 1 protocolError"]);
  assert.ok(!last(started).destroyed);
  assert.equal(started.link.stop(), true);
  assert.ok(last(started).destroyed);
  assert.deepEqual(news(started), ["stats 1"]);
  assert.equal(started.reports[0]?.unsentFrames, 1);
  await pass(LONG_MS);
  assert.deepEqual(started.heard, []);
});

test("an unfinished handshake is not reported", async () => {
  const started = inMemory();
  last(started).emit("connect");
  await turns();
  assert.deepEqual(last(started).got.map(({ method }) => method), [SESSION_HELLO]);
  assert.equal(started.link.stop(), false, "it was not up");
  assert.ok(last(started).destroyed);
  await pass(LONG_MS);
  assert.deepEqual([started.streams.length, started.heard], [1, []]);
});

test("the report of a stop has the frames that never left", async () => {
  const started = await up();
  last(started).reading = false;
  for (let i = 0; i < 3; i++) sender(started).request(TASK_LIST, {});
  // What has come of an unfinished frame counts only when the connection is closed, so that happens first.
  await last(started).core(HALF);
  assert.equal(started.link.stop(), true);
  const { stats, unsentFrames, uncountedBytes } = started.reports[0] ?? assert.fail("no report");
  assert.deepEqual([stats.byMethod[TASK_LIST]?.msgsOut, unsentFrames, uncountedBytes], [3, 3, 5]);
});

test("a stop wakes a link that waits for the main thread", async (t) => {
  mock.timers.reset();
  mock.restoreAll();
  const held = () => process.getActiveResourcesInfo().filter((name) => name !== "Immediate");
  const timers = () => held().filter((name) => name === "Timeout").length;
  const name = pipeName();
  let greeted = false;
  let reply: (socket: net.Socket) => void = () => {};
  await pipe(t, name, (socket) =>
    socket.on("data", () => {
      greeted = true;
      reply(socket);
    }),
  );
  const before = [held().length, timers()] as const;
  type Reached = (started: Started<net.Socket>) => boolean;
  const told = (kind: LinkEvent["kind"]): Reached => ({ events }) => events.some((event) => event.kind === kind);
  const silent = () => {};
  const leave = (socket: net.Socket) => void socket.write(answer(), () => socket.destroy());
  const cases: [string, string, (socket: net.Socket) => void, Reached][] = [
    ["while the pipe opens", name, silent, () => true],
    ["during the hello", name, silent, () => greeted],
    ["up", name, greet, told("up")],
    ["in the pause after a loss", name, leave, told("down")],
    ["in the pause after a failed attempt", pipeName(), silent, told("unreachable")],
  ];
  for (const [moment, target, answers, reached] of cases) {
    greeted = false;
    reply = answers;
    const started = start(() => net.connect(target));
    await until(() => reached(started));
    started.link.stop();
    // No timer is left at once, and no socket as soon as Windows has closed it.
    assert.equal(timers(), before[1], moment);
    await until(() => held().length <= before[0]);
  }
});

test("a stop ends the attempts in a pause and while a stream that was given up closes", async () => {
  const paused = inMemory();
  await last(paused).fail("ENOENT");
  const busy = inMemory();
  let close = () => {};
  last(busy)._destroy = (_error, done) => (close = () => done(null));
  await pass(TICK_MS);
  for (const started of [paused, busy]) {
    started.heard.length = 0;
    const attempts = started.streams.length;
    assert.equal(started.link.stop(), false);
    close();
    await pass(LONG_MS);
    assert.deepEqual([started.streams.length, started.heard], [attempts, []]);
  }
});

test("a stop from a handler is the last thing that is heard of the link", async () => {
  type Happen = (started: Started<Wire>) => Promise<void>;
  const cases: [LinkEvent["kind"], boolean, string[], Happen][] = [
    ["up", true, ["up 1", "stats 1"], (started) => last(started).greet(Buffer.concat([answer(), notes(1, 1)]))],
    [
      "core",
      true,
      ["up 1", ...noted(1, 1, 1), "stats 1"],
      (started) => last(started).greet(Buffer.concat([answer(), notes(1, 2)])),
    ],
    [
      "waited",
      true,
      ["up 1", "waited 1 1 not sent: the queue to core had no room", "stats 1"],
      async (started) => {
        await last(started).greet();
        fill(started);
      },
    ],
    [
      "down",
      false,
      ["up 1", "stats 1", "down 1 peerClosed"],
      async (started) => {
        await last(started).greet();
        await last(started).core(null);
      },
    ],
    ["unreachable", false, ["unreachable IPC_PEER_GONE false"], (started) => last(started).fail("ENOENT")],
    [
      "unreachable",
      false,
      ["stats 1", "unreachable IPC_FRAME_MALFORMED true"],
      (started) => last(started).greet(answer({ role: "audio" })),
    ],
    ["tick", false, ["tick"], async () => {}],
  ];
  for (const [kind, closes, expected, happen] of cases) {
    const started = inMemory();
    const stopped: boolean[] = [];
    started.react = (event) => {
      if (event.kind === kind) stopped.push(started.link.stop());
    };
    await happen(started);
    await pass(LONG_MS);
    assert.deepEqual([stopped, started.heard, started.streams.length], [[closes], expected, 1]);
    assert.ok(last(started).destroyed);
  }
});

test("a stop from the report of a connection that ended is the last thing too", async () => {
  for (const role of ["core", "audio"]) {
    const started = inMemory();
    const stopped: boolean[] = [];
    started.onReport = () => stopped.push(started.link.stop());
    await last(started).greet(answer({ role }));
    if (role === "core") await last(started).core(null);
    await pass(LONG_MS);
    assert.deepEqual([stopped, started.streams.length, started.heard.at(-1)], [[false], 1, "stats 1"]);
  }
});

test("a fault while the connection is up still leaves its report", async () => {
  const fault = () => {
    throw new Error("broken on purpose");
  };
  const started = await up();
  started.react = fault;
  assert.throws(() => last(started).push(notes(1, 2)), /broken on purpose/);
  assert.equal(started.link.stop(), true);
  assert.deepEqual(news(started), [...noted(1, 1, 1), "stats 1"]);
  // If the report itself is what fails, it is not tried again.
  const other = await up();
  other.onReport = fault;
  assert.throws(() => other.link.stop(), /broken on purpose/);
  assert.equal(other.link.stop(), false);
  assert.deepEqual(news(other), ["stats 1"]);
});

/** What a sender call gives once the link has failed, and when it fails the link itself. */
const FAILED: Sending = {
  kind: "refused",
  error: errorObject("IPC_PEER_GONE", { component: "core" }, "not sent: the shell's link to core failed"),
};
const BROKEN = "broken on purpose";
/** Not a Buffer, so no frame can be cut from it: a fault of the connection's own code. */
const NOT_A_CHUNK = "not a buffer";
/** Params that break the connection's encoder, which reads them with Object.entries and rethrows what is not its. */
const breaking = () => ({
  get key(): string {
    throw new Error(BROKEN);
  },
});
/** The same for the refusal of a request of core, whose data the endpoint reads first. */
const breakingError = (): RpcError => ({
  code: -32601,
  message: "no",
  get data(): RpcError["data"] {
    throw new Error(BROKEN);
  },
});
/** A stream whose write throws, which no stream of Node's does. */
function unwritable(): Wire {
  const wire = new Wire();
  wire.write = () => {
    throw new Error(BROKEN);
  };
  return wire;
}
/** A stream whose destroy throws after it has destroyed itself, which no stream of Node's does. */
class Sticky extends Wire {
  override destroy(error?: Error): this {
    super.destroy(error);
    throw new Error(BROKEN);
  }
}
/** A stream whose writes fail with an error whose code cannot be read, which no error of Node's does. */
class Garbled extends Wire {
  override _write(_chunk: Buffer, _encoding: BufferEncoding, done: (error?: Error) => void): void {
    const code = {
      get(): never {
        throw new Error(BROKEN);
      },
    };
    done(Object.defineProperty(new Error("quotes the path"), "code", code));
  }
}
/** The failure that the link told, and that it told only one. */
function failure({ events }: Started<unknown>): { message: string; location: string | null } {
  const failed = events.filter((event) => event.kind === "failed");
  assert.equal(failed.length, 1, "one failure");
  return failed[0] ?? assert.fail("no failure");
}
/** Real time from here on, and a count of the timers that wait. */
function realTime(): () => number {
  mock.timers.reset();
  mock.restoreAll();
  return () => process.getActiveResourcesInfo().filter((name) => name === "Timeout").length;
}

test("a chunk that the connection cannot take fails the link once, after the call, with its counts", async () => {
  const timers = realTime();
  const before = timers();
  const started = await up();
  const wire = last(started);
  assert.doesNotThrow(() => wire.emit("data", NOT_A_CHUNK));
  // The counts of the connection that was up come at the fault, as on any close; the failure on a later turn.
  assert.deepEqual(news(started), ["stats 1"]);
  assert.equal(started.reports[0]?.stats.byMethod[SESSION_HELLO]?.msgsOut, 1);
  assert.ok(wire.destroyed);
  assert.equal(timers(), before, "no timer of the link or of the connection is left");
  await turn();
  const { message, location } = failure(started);
  assert.match(message, /^TypeError: /);
  assert.match(location ?? "", /^framing\.ts:\d+:\d+$/);
  await turns();
  // Nothing more, no other attempt, and the stop has nothing left to report.
  assert.equal(started.link.stop(), false);
  assert.deepEqual([news(started), started.attempts, started.reports.length], [[`failed ${message}`], 1, 1]);
});

test("a stream whose write throws fails the link once, after the call; a connection not up has no counts", async () => {
  const timers = realTime();
  const before = timers();
  const started = start(unwritable);
  const wire = last(started);
  // The hello is the first write.
  assert.doesNotThrow(() => wire.emit("connect"));
  assert.deepEqual([started.heard, wire.destroyed, timers()], [[], true, before]);
  await turn();
  assert.deepEqual(started.heard, [`failed Error: ${BROKEN}`]);
  assert.match(failure(started).location ?? "", /^link\.test\.ts:\d+:\d+$/);
  await turns();
  assert.equal(started.link.stop(), false);
  assert.deepEqual([started.heard.length, started.attempts, started.reports], [1, 1, []]);
});

test("a throw of the pipe's opener fails the link, at the start and after a pause", async () => {
  for (const paused of [false, true]) {
    const started = start<Wire>(
      () => {
        throw new Error(BROKEN);
      },
      paused ? [MISSING] : [],
    );
    if (paused) {
      assert.deepEqual(news(started), ["unreachable IPC_CONNECTION_FAILED false"]);
      mock.timers.tick(100);
    }
    // Told neither from start() nor from the timer, but on a later turn.
    const attempts = paused ? 2 : 1;
    assert.deepEqual([started.attempts, started.heard], [attempts, []]);
    await turn();
    assert.deepEqual(started.heard.splice(0), [`failed Error: ${BROKEN}`]);
    // No other attempt, and no tick: the link has no timer left.
    await pass(LONG_MS);
    assert.deepEqual([started.attempts, started.heard, started.streams.length], [attempts, [], 0]);
  }
});

test("a fault after the open and before the connection holds the stream closes the stream", async () => {
  // The connection cannot read the clock, which it does as it is made, before it listens to the stream.
  class Broken extends QpcClock {
    override since(): () => number {
      throw new Error(BROKEN);
    }
  }
  const opened: Wire[] = [];
  const heard: string[] = [];
  const link = new Link(
    () => {
      const wire = new Wire();
      opened.push(wire);
      return { stream: wire, serverPid: SERVER_PID };
    },
    HELLO,
    RUN,
    new Broken(process.hrtime.bigint),
    (event) => heard.push(words(event)),
    () => heard.push("stats"),
  );
  link.start();
  assert.deepEqual([opened.length, opened[0]?.destroyed, heard], [1, true, []]);
  await turn();
  assert.deepEqual(heard, [`failed Error: ${BROKEN}`]);
  await pass(LONG_MS);
  assert.deepEqual([opened.length, heard.length], [1, 1]);
});

test("what the relay's handler or the log throws goes on unchanged; a fault of the link is still told once", async () => {
  // The handler, with an object and with a value that is none.
  const started = await up();
  const wire = last(started);
  for (const thrown of [new Error("from the relay"), 7]) {
    started.react = (event) => {
      if (event.kind === "core") throw thrown;
    };
    assert.throws(() => wire.emit("data", notes(1, 1)), (error) => error === thrown);
    await turns();
  }
  started.react = undefined;
  assert.deepEqual(news(started), [...noted(1, 1, 1), ...noted(1, 1, 1)]);
  // The log, with the counts of the connection whose stream closes, which tells the end; a frozen error cannot take a
  // mark.
  const frozen = Object.freeze(new Error("from the log"));
  started.onReport = () => {
    throw frozen;
  };
  assert.throws(() => wire.emit("close"), (error) => error === frozen);
  started.onReport = undefined;
  // A stream error that is no object, which the connection's own code cannot take: a fault of the same link.
  assert.doesNotThrow(() => wire.emit("error", null));
  await turn();
  assert.deepEqual(news(started), ["stats 1", `failed ${failure(started).message}`]);
  assert.match(failure(started).message, /^TypeError: /);
  await pass(LONG_MS);
  assert.deepEqual([news(started), started.streams.length], [[], 1]);
  // The log again, here with the counts of a fault that a sender call of the handler meets, so that the throw passes
  // the guard of that call and the guard of the stream's event around it.
  const other = inMemory();
  other.onReport = () => {
    throw frozen;
  };
  other.react = (event) => {
    if (event.kind === "up") event.sender.notify(SETTINGS_CHANGED, breaking());
  };
  last(other).emit("connect");
  assert.throws(() => last(other).emit("data", answer()), (error) => error === frozen);
  await turn();
  assert.deepEqual(news(other), ["up 1", "stats 1", `failed Error: ${BROKEN}`]);
});

test("what the relay's handler throws as it takes the failure goes on unchanged", async () => {
  const started = await up();
  const thrown = new Error("from the relay");
  started.react = (event) => {
    if (event.kind === "failed") throw thrown;
  };
  // The turns that come up are held here, so that what the turn of the failure throws can be seen.
  const held: (() => void)[] = [];
  const later = mock.method(globalThis, "setImmediate", ((run: () => void) => {
    held.push(run);
  }) as unknown as typeof setImmediate);
  try {
    assert.doesNotThrow(() => last(started).emit("data", NOT_A_CHUNK));
  } finally {
    later.mock.restore();
  }
  const outcomes = held.map((run) => {
    try {
      run();
      return "ran";
    } catch (error) {
      return error;
    }
  });
  assert.ok(outcomes.includes(thrown), "the throw of the handler came out of its turn");
  assert.deepEqual(outcomes.filter((outcome) => outcome !== "ran" && outcome !== thrown), []);
  assert.deepEqual(news(started), ["stats 1", `failed ${failure(started).message}`]);
});

test("a stop cancels a failure not yet told, a fault after a stop tells nothing, a second fault adds nothing", async () => {
  const stopped = await up();
  last(stopped).emit("data", NOT_A_CHUNK);
  assert.equal(stopped.link.stop(), false, "the counts went with the fault");
  await pass(LONG_MS);
  assert.deepEqual(news(stopped), ["stats 1"]);
  // A stream that tells an error that is no object, after the stop.
  const late = inMemory();
  late.link.stop();
  assert.doesNotThrow(() => last(late).emit("error", null));
  await pass(LONG_MS);
  assert.deepEqual(late.heard, []);
  // Faults after the first, before its turn and after it.
  const twice = await up();
  last(twice).emit("data", NOT_A_CHUNK);
  last(twice).emit("error", null);
  await turn();
  last(twice).emit("error", null);
  await pass(LONG_MS);
  assert.deepEqual(news(twice), ["stats 1", `failed ${failure(twice).message}`]);
});

test("a sender call of the handler that fails the link is refused; the failure follows on the next turn", async () => {
  const started = inMemory();
  const sent: Sending[] = [];
  started.react = (event) => {
    if (event.kind !== "up") return;
    sent.push(event.sender.notify(SETTINGS_CHANGED, breaking()));
    sent.push(event.sender.notify(SETTINGS_CHANGED, { key: "core", value: 1 }));
  };
  const wire = last(started);
  wire.emit("connect");
  assert.doesNotThrow(() => wire.emit("data", answer()));
  assert.deepEqual([sent, news(started)], [[FAILED, FAILED], ["up 1", "stats 1"]]);
  await turn();
  assert.deepEqual(news(started), [`failed Error: ${BROKEN}`]);
  // Only the hello went out.
  assert.deepEqual([wire.got.map(({ method }) => method), wire.destroyed], [[SESSION_HELLO], true]);
});

test("the sender refuses a call that fails the link and every call after it; a request keeps its id", async () => {
  const breakWith: [string, (core: CoreSender) => unknown, unknown][] = [
    ["request", (core) => core.request(TASK_LIST, breaking()), { id: 2, sending: FAILED }],
    ["notify", (core) => core.notify(SETTINGS_CHANGED, breaking()), FAILED],
    ["refuse", (core) => core.refuse(9, breakingError()), FAILED],
  ];
  for (const [name, call, refused] of breakWith) {
    const started = await up();
    const core = sender(started);
    assert.deepEqual(core.request(TASK_LIST, {}), { id: 1, sending: { kind: "sent" } });
    assert.deepEqual(call(core), refused, name);
    const next = name === "request" ? 3 : 2;
    assert.deepEqual(
      [core.request(TASK_LIST, {}), core.notify(SETTINGS_CHANGED, {}), core.refuse(9, rpcError(-32601, OWNER))],
      [{ id: next, sending: FAILED }, FAILED, FAILED],
      name,
    );
    await turn();
    assert.deepEqual(news(started), ["stats 1", `failed Error: ${BROKEN}`], name);
    assert.deepEqual(last(started).got.map(({ method }) => method), [SESSION_HELLO, TASK_LIST], name);
  }
});

test("a fault in a limit of the connection fails the link once, in its timer and in the turn after it", async () => {
  // The open limit runs out: its timer plans a turn, and that turn closes the stream, which throws here.
  const closing = start(() => new Sticky());
  assert.doesNotThrow(() => mock.timers.tick(OPEN_MS));
  assert.deepEqual(news(closing), []);
  await turns();
  assert.deepEqual(news(closing), [`failed Error: ${BROKEN}`]);
  // Here the timer itself cannot plan its turn.
  const planning = inMemory();
  const later = mock.method(
    globalThis,
    "setImmediate",
    (() => {
      throw new Error(BROKEN);
    }) as unknown as typeof setImmediate,
    { times: 1 },
  );
  try {
    assert.doesNotThrow(() => mock.timers.tick(OPEN_MS));
  } finally {
    later.mock.restore();
  }
  assert.deepEqual(news(planning), []);
  await turns();
  assert.deepEqual(news(planning), [`failed Error: ${BROKEN}`]);
  // No other attempt, and no tick: neither link has a timer left.
  await pass(LONG_MS);
  for (const started of [closing, planning]) {
    assert.deepEqual([started.heard, started.attempts, started.reports], [[], 1, []]);
    assert.ok(last(started).destroyed);
  }
});

test("a fault in the callback of a write fails the link once", async () => {
  const started = start(() => new Garbled());
  // The hello is the first write, and its callback runs on a later tick.
  assert.doesNotThrow(() => last(started).emit("connect"));
  assert.deepEqual(started.heard, []);
  await turns();
  assert.deepEqual(news(started), [`failed Error: ${BROKEN}`]);
  assert.ok(last(started).destroyed);
  await pass(LONG_MS);
  assert.deepEqual([started.heard, started.attempts, started.reports], [[], 1, []]);
});

test("a fault as the stream ends or closes fails the link once, with the counts of the connection", async () => {
  for (const name of ["end", "close"]) {
    // The connection closes the stream when it ends, and that throws here.
    const started = start(() => new Sticky());
    await last(started).greet();
    assert.deepEqual(news(started), ["up 1"], name);
    assert.doesNotThrow(() => last(started).emit(name), name);
    assert.deepEqual(news(started), ["stats 1"], name);
    await turns();
    assert.deepEqual(news(started), [`failed Error: ${BROKEN}`], name);
    assert.ok(last(started).destroyed, name);
    await pass(LONG_MS);
    assert.deepEqual([started.heard, started.attempts], [[], 1], name);
  }
});

test("a fault in the turn that the connection takes for the rest of a chunk fails the link once", async () => {
  const started = await up();
  const wire = last(started);
  wire.write = () => {
    throw new Error(BROKEN);
  };
  // 64 events are handled at once. The 65th, a request of core for a method that does not exist, is handled in the
  // next turn, and the write of its automatic answer throws.
  const chunk = Buffer.concat([notes(1, 64), frame({ id: 5, method: "no.such" })]);
  assert.doesNotThrow(() => wire.emit("data", chunk));
  assert.deepEqual(news(started), noted(1, 1, 64));
  await turns();
  assert.deepEqual(news(started), ["stats 1", `failed Error: ${BROKEN}`]);
  assert.ok(wire.destroyed);
  await pass(LONG_MS);
  assert.deepEqual([started.heard, started.attempts], [[], 1]);
});

test("a fault in the link's timer while the connection is up fails the link once, with its counts", async () => {
  // In the first run of the timer, which start() plans, and in the next, which the timer plans itself.
  for (const runs of [1, 2]) {
    const started = await up();
    for (let run = 1; run < runs; run++) mock.timers.tick(TICK_MS);
    // The timer reads the time to measure how late it is, which throws here once.
    (performance.now as Mock<typeof performance.now>).mock.mockImplementationOnce(() => {
      throw new Error(BROKEN);
    });
    const name = `run ${runs}`;
    assert.doesNotThrow(() => mock.timers.tick(TICK_MS), name);
    assert.deepEqual(news(started), ["stats 1"], name);
    await turns();
    assert.deepEqual(news(started), [`failed Error: ${BROKEN}`], name);
    assert.ok(last(started).destroyed, name);
    await pass(LONG_MS);
    assert.deepEqual([started.heard, started.attempts], [[], 1], name);
  }
});
