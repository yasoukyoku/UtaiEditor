// SPDX-License-Identifier: GPL-3.0-or-later
// Time is made up in all of these tests but one: the timers and performance.now() go on when a test says so.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import net from "node:net";
import { Duplex } from "node:stream";
import test, { afterEach, beforeEach, mock } from "node:test";
import type { TestContext } from "node:test";
import {
  HANDSHAKE_TIMEOUT_MS,
  PIPE_PREFIX,
  PROTOCOL_MAJOR,
  PROTOCOL_MINOR,
} from "../../../ui/src/generated/protocol/constants.ts";
import { LOG_APPENDED, SESSION_HELLO, TASK_LIST } from "../../../ui/src/generated/protocol/methods.ts";
import type {
  ErrorObject,
  Hello,
  HelloResult,
  SessionStatsResult,
} from "../../../ui/src/generated/protocol/types.ts";
import { QpcClock } from "../src/plain/clock.ts";
import { rpcError } from "../src/plain/envelope.ts";
import { errorObject } from "../src/plain/errors.ts";
import { encodeFrame } from "../src/plain/framing.ts";
import { Link } from "../src/plain/link.ts";
import type { LinkEvent } from "../src/plain/link.ts";
import type { PipeOpen } from "../src/plain/pipeOpen.ts";

const REFUSED_MS = 5000;
const STABLE_MS = 5000;
const TICK_MS = 250;
const SEND_WAIT_MS = 100;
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
    range(from, count).map((nextOffset) => frame({ method: LOG_APPENDED, params: { source: "core", nextOffset } })),
  );
const noted = (generation: number, from: number, count: number) =>
  range(from, count).map((n) => `core ${generation} ${LOG_APPENDED} ${n}`);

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
  const params = { source: "x".repeat(800), nextOffset: 1 };
  for (let i = 0; i < 100; i++) if (sender(started).notify(LOG_APPENDED, params).kind === "waits") return;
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
      return `core ${generation} ${method} ${(params as { nextOffset: number }).nextOffset}`;
    }
    case "waited":
      return `waited ${event.generation} ${event.ticket} ${event.error?.englishDetail ?? "sent"}`;
    case "down":
      return `down ${event.generation} ${event.reason}`;
    case "unreachable":
      return `unreachable ${event.error.code} ${event.permanent}`;
    case "tick":
      return "tick";
  }
}

const turn = () => new Promise<void>((resolve) => void setImmediate(resolve));
/** Enough for everything that does not wait for time or for a pipe. */
async function turns(): Promise<void> {
  for (let i = 0; i < 5; i++) await turn();
}
async function until(condition: () => boolean): Promise<void> {
  while (!condition()) await turn();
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
  const received = started.reports.map(({ stats }) => stats.byMethod[LOG_APPENDED]?.msgsIn);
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
    assert.equal(started.reports[0]?.stats.byMethod[LOG_APPENDED]?.msgsIn, 200);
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
