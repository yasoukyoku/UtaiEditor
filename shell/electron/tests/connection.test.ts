// SPDX-License-Identifier: GPL-3.0-or-later
// Time is made up in all of these tests but two: a limit passes when a test says so, however slow the machine is.
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { readFileSync } from "node:fs";
import net from "node:net";
import { Duplex } from "node:stream";
import test, { afterEach, beforeEach, mock } from "node:test";
import type { TestContext } from "node:test";
import { Worker } from "node:worker_threads";
import {
  CLOCK_CONTENT_TYPE,
  HANDSHAKE_TIMEOUT_MS,
  PIPE_PREFIX,
  PROTOCOL_MAJOR,
  PROTOCOL_MINOR,
  WRITE_TIMEOUT_MS,
} from "../../../ui/src/generated/protocol/constants.ts";
import {
  SESSION_DONE,
  SESSION_HEARTBEAT,
  SESSION_HELLO,
  SESSION_PROTOCOL_ERROR,
  SESSION_STATS,
  SETTINGS_CHANGED,
  TASK_CANCEL,
  TASK_LIST,
} from "../../../ui/src/generated/protocol/methods.ts";
import type {
  ErrorObject,
  Heartbeat,
  Hello,
  HelloResult,
  SessionStatsResult,
} from "../../../ui/src/generated/protocol/types.ts";
import { QpcClock } from "../src/plain/clock.ts";
import { Connection } from "../src/plain/connection.ts";
import type { ConnectionEvent, Sending } from "../src/plain/connection.ts";
import { rpcError } from "../src/plain/envelope.ts";
import type { Id, RpcError } from "../src/plain/envelope.ts";
import { errorObject } from "../src/plain/errors.ts";
import { Decoder, encodeFrame } from "../src/plain/framing.ts";

const OPEN_TIMEOUT_MS = 250;
const SEND_WAIT_MS = 100;
const DRAIN_MS = 1000;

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

beforeEach(() => mock.timers.enable({ apis: ["setTimeout"] }));
afterEach(() => mock.timers.reset());

const frame = (body: object) => encodeFrame(JSON.stringify({ jsonrpc: "2.0", ...body }));
const FATAL = Buffer.from("Content-Length: bad\r\n\r\n");
/** Core's answer to the hello. */
const answer = (changes: Partial<HelloResult> = {}) =>
  frame({ id: 0, result: { ...HELLO, role: "core", pid: 2, runId: RUN, ...changes } });
const heartbeat = (seq: number, size = 0): Heartbeat => ({
  seq,
  sentQpc: seq,
  busy: { reason: String.fromCharCode(97 + (seq % 26)).repeat(size), untilQpc: seq },
});
const beat = (seq: number, size = 0) => frame({ method: SESSION_HEARTBEAT, params: heartbeat(seq, size) });
const beats = (from: number, count: number) => Buffer.concat(range(from, count).map((seq) => beat(seq)));
const range = (from: number, count: number) => Array.from({ length: count }, (_, i) => from + i);
const bodyBytes = (wire: Buffer) => wire.length - wire.indexOf("\r\n\r\n") - 4;
/** A clock record of core in its frame. */
const CLOCK_FRAME = Buffer.concat([
  Buffer.from(`Content-Length: 128\r\nContent-Type: ${CLOCK_CONTENT_TYPE}\r\n\r\n`),
  readFileSync(new URL("../../../protocol/vectors/clock-good.bin", import.meta.url)),
]);
const gone = (englishDetail: string) => errorObject("IPC_PEER_GONE", { component: "core" }, englishDetail);
const timeout = (timeout_ms: number, englishDetail: string) =>
  errorObject("IPC_TIMEOUT", { component: "core", timeout_ms }, englishDetail);

/** A message of the shell, as core reads it. */
interface Message {
  readonly id?: Id | null;
  readonly method?: string;
  readonly params?: Partial<Heartbeat & { error: ErrorObject }>;
  readonly result?: SessionStatsResult;
  readonly error?: RpcError;
}
function read(decoder: Decoder, chunk: Buffer): Message[] {
  return decoder.feed(chunk).map((found) => {
    assert.ok(found.kind === "json", JSON.stringify(found));
    return JSON.parse(found.body.toString()) as Message;
  });
}
function about({ id, method, params, error }: Message): string {
  if (method !== undefined) return [id, method, params?.seq].filter((part) => part !== undefined).join(" ");
  return `${id} ${error === undefined ? "result" : `${error.code} ${error.data.code}`}`;
}

/** The shell's end of a stream in memory, with core behind it. Like a pipe it ends a write once core has read it. */
class Wire extends Duplex {
  /** Whether core reads each frame as it comes; if not, readOne() reads the one that is being written. */
  reading = true;
  readonly got: Message[] = [];
  readonly #decoder = new Decoder(2 ** 30);
  #held: (() => void) | undefined;

  override _read(): void {}

  override _write(chunk: Buffer, _encoding: BufferEncoding, done: (error?: Error) => void): void {
    this.#held = () => {
      const messages = read(this.#decoder, chunk);
      assert.equal(messages.length, 1, "one write is one frame");
      this.got.push(...messages);
      done();
    };
    if (this.reading) this.readOne();
  }

  readOne(): void {
    const held = this.#held;
    this.#held = undefined;
    held?.();
  }

  /** Core reads from now on. */
  flow(): void {
    this.reading = true;
    this.readOne();
  }
}

interface Opened<S> {
  readonly stream: S;
  readonly events: ConnectionEvent[];
  /** Called with each event. */
  react?: (event: ConnectionEvent) => void;
}

/** A connection on a stream that still opens, and what it tells. */
function open<S extends Duplex>(stream: S, hello: Partial<Hello> = {}) {
  const events: ConnectionEvent[] = [];
  const clock = new QpcClock(process.hrtime.bigint);
  const opened: Opened<S> = { stream, events };
  // Without the link's guard: what the connection throws reaches the test.
  const connection = new Connection(
    stream,
    { ...HELLO, ...hello },
    "core",
    RUN,
    clock,
    (event) => {
      events.push(event);
      opened.react?.(event);
    },
    (run) => run(),
  );
  return Object.assign(opened, { connection });
}

/** A connection that is ready, on a stream in memory. */
async function up(maxMessageBytes = 1000, coresMaximum = maxMessageBytes) {
  const opened = open(new Wire(), { maxMessageBytes });
  opened.stream.emit("connect");
  opened.stream.push(answer({ maxMessageBytes: coresMaximum }));
  await turns();
  assert.deepEqual(told(opened.events.splice(0)), ["ready"]);
  assert.deepEqual(opened.stream.got.splice(0).map(about), [`0 ${SESSION_HELLO}`]);
  return opened;
}

const turn = () => new Promise<void>((resolve) => void setImmediate(resolve));
/** Enough for everything that does not wait for time or for a process. */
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
function pass(ms: number): void {
  for (let i = 0; i < ms; i++) mock.timers.tick(1);
}

/** An event in a few words. */
function words(event: ConnectionEvent): string {
  if (event.kind === "ready") return "ready";
  if (event.kind === "waited") return `waited ${event.ticket} ${event.error?.englishDetail ?? "sent"}`;
  if (event.kind === "ended") return `ended ${event.reason.name} ${event.reason.error.englishDetail}`;
  const core = event.event;
  if (core.kind === "protocolError") return `fault ${core.error.englishDetail}`;
  if (core.kind === "message") return about(core.message as Message);
  return core.kind;
}
const told = (events: ConnectionEvent[]) => events.map(words);
const ended = (events: ConnectionEvent[]) => events.at(-1)?.kind === "ended";
function reason(events: ConnectionEvent[]) {
  const last = events.at(-1);
  assert.ok(last?.kind === "ended", told(events).join());
  return last.reason;
}
const beatNames = (from: number, count: number) => range(from, count).map((seq) => `${SESSION_HEARTBEAT} ${seq}`);

const send = (connection: Connection, seq: number, size = 0) =>
  connection.notify(SESSION_HEARTBEAT, heartbeat(seq, size));
/** Sends a message whose body has exactly so many bytes. */
const sized = (connection: Connection, seq: number, bytes: number) =>
  send(connection, seq, bytes - bodyBytes(beat(seq)));
function refusal(sending: Sending): ErrorObject {
  assert.ok(sending.kind === "refused", JSON.stringify(sending));
  return sending.error;
}
/** Sends until a message has to wait, and gives its number; those from 0 to it were sent. */
function fill(connection: Connection, size: number): number {
  for (const seq of range(0, 100)) {
    const { kind } = send(connection, seq, size);
    if (kind === "waits") return seq;
    assert.equal(kind, "sent");
  }
  assert.fail("the queue has no bound");
}

/** A named pipe of core, with what it does with each connection. */
async function pipe(t: TestContext, serve: (socket: net.Socket) => void, options: net.ServerOpts = {}) {
  const name = `${PIPE_PREFIX}test-${randomUUID()}`;
  const sockets: net.Socket[] = [];
  const server = net.createServer(options, (socket) => {
    // How this end fares is not what the tests are about.
    socket.on("error", () => {});
    sockets.push(socket);
    serve(socket);
  });
  server.listen(name);
  await once(server, "listening");
  t.after(() => {
    server.close();
    for (const socket of sockets) socket.destroy();
  });
  return { name, sockets };
}
/** A connection to such a pipe that is ready. */
async function connect(name: string, maxMessageBytes = 1_000_000) {
  const opened = open(net.connect(name), { maxMessageBytes });
  await until(() => opened.events.length > 0);
  assert.deepEqual(told(opened.events.splice(0)), ["ready"]);
  return opened;
}
const greet = (socket: net.Socket) => void socket.write(answer({ maxMessageBytes: 1_000_000 }));

test("immediate sends stats and matching", async (t) => {
  const got: Message[] = [];
  const { name, sockets } = await pipe(t, (socket) => {
    const decoder = new Decoder(10_000);
    socket.on("data", (chunk) => {
      for (const message of read(decoder, chunk)) {
        got.push(message);
        if (message.method === SESSION_HELLO) socket.write(Buffer.concat([answer(), beat(7)]));
        if (message.method === TASK_LIST) socket.write(frame({ id: message.id, result: { tasks: [] } }));
      }
    });
  });
  const qpc = new QpcClock(process.hrtime.bigint);
  const before = qpc.now().qpc;
  const { connection, events } = open(net.connect(name));
  await until(() => events.length === 2);
  assert.deepEqual(told(events.splice(0)), ["ready", `${SESSION_HEARTBEAT} 7`]);
  assert.deepEqual(got.splice(0), [{ jsonrpc: "2.0", id: 0, method: SESSION_HELLO, params: HELLO }]);

  assert.deepEqual(send(connection, 1, 3), { kind: "sent" });
  assert.deepEqual(connection.request(TASK_LIST, {}), { id: 1, sending: { kind: "sent" } });
  assert.deepEqual(connection.request(TASK_LIST, {}), { id: 2, sending: { kind: "sent" } });
  await until(() => events.length === 2);
  const answered = (id: number) => ({ kind: "response", id, result: { tasks: [] } });
  assert.deepEqual(
    events.splice(0),
    [1, 2].map((id) => ({ kind: "received", event: { kind: "message", message: answered(id) } })),
  );
  assert.deepEqual(got.splice(0).map(about), [`${SESSION_HEARTBEAT} 1`, `1 ${TASK_LIST}`, `2 ${TASK_LIST}`]);

  sockets[0]?.write(frame({ id: 9, method: SESSION_STATS, params: {} }));
  await until(() => got.length === 1);
  const stats = got[0]?.result;
  assert.ok(stats !== undefined && before <= stats.sinceQpc && stats.sinceQpc <= qpc.now().qpc);
  assert.deepEqual([got[0]?.id, stats.byMethod[SESSION_HEARTBEAT]?.msgsIn], [9, 1]);
  assert.deepEqual(stats.byMethod[SESSION_HEARTBEAT]?.bytesOut, bodyBytes(beat(1, 3)));
  assert.deepEqual([stats.byMethod[TASK_LIST]?.msgsOut, stats.byMethod[TASK_LIST]?.msgsIn], [2, 2]);
  assert.deepEqual(events, [], "the connection answers this itself");
  connection.close();
});

test("hello tail and receive limit", async () => {
  const opened = open(new Wire(), { maxMessageBytes: 4096 });
  const { stream, events, connection } = opened;
  // Core's maximum holds already for what is sent when the connection is told to be ready.
  const sendings: Sending[] = [];
  opened.react = (event) => {
    if (event.kind === "ready") sendings.push(send(connection, 4, 1500));
  };
  stream.emit("connect");
  stream.push(Buffer.concat([answer({ maxMessageBytes: 1024 }), beat(3, 1500)]));
  await turns();
  assert.deepEqual(told(events), ["ready", `${SESSION_HEARTBEAT} 3`]);
  for (const sending of [...sendings, send(connection, 4, 1500)]) {
    assert.deepEqual(refusal(sending), {
      code: "IPC_MESSAGE_TOO_LARGE",
      params: { size_bytes: bodyBytes(beat(4, 1500)), limit_bytes: 1024 },
      englishDetail: "outbound message exceeds maximum",
    });
  }
});

/** What a connection tells when core's first bytes are these, and what was lost. */
async function greeted(wire: Buffer, hello: Partial<Hello> = {}) {
  const { stream, events, connection } = open(new Wire(), hello);
  stream.emit("connect");
  stream.push(wire);
  await turns();
  assert.deepEqual(stream.got.map(about), [`0 ${SESSION_HELLO}`], "a refused peer gets no answer");
  assert.ok(stream.destroyed);
  return { events, report: connection.report() };
}

test("handshake refusals and wrong run id", async () => {
  const policy = errorObject("IPC_PEER_GONE", { component: "test" }, "policy refused");
  const versions = { component: "core", expected_version: "0", actual_version: "1" };
  const otherRun = RUN.replaceAll("0", "f");
  const wrongRun = `server run id ${otherRun} differs from expected ${RUN}`;
  for (const [wire, code, params, detail] of [
    [
      answer({ protocol: { major: 1, minor: 0 } }),
      "PROTOCOL_VERSION_MISMATCH",
      versions,
      "peer uses a different major protocol version",
    ],
    [frame({ id: 0, error: rpcError(-32600, policy) }), policy.code, policy.params, policy.englishDetail],
    [answer({ runId: otherRun }), "IPC_FRAME_MALFORMED", { component: "core" }, wrongRun],
    // The run comes before the version, and the fault is that of the role that answered.
    [
      answer({ role: "audio", runId: otherRun, protocol: { major: 1, minor: 0 } }),
      "IPC_FRAME_MALFORMED",
      { component: "audio" },
      wrongRun,
    ],
  ] as const) {
    const { events } = await greeted(wire);
    const error = { code, params, englishDetail: detail };
    assert.deepEqual(events, [{ kind: "ended", reason: { name: "refused", error } }]);
  }
});

test("client accepts null id and protocol error refusals", async () => {
  const error = errorObject("IPC_PEER_GONE", { component: "originalPerspective" }, "policy refusal");
  for (const refused of [
    { id: null, error: rpcError(-32600, error) },
    { method: SESSION_PROTOCOL_ERROR, params: { error } },
  ]) {
    const { events } = await greeted(frame(refused));
    assert.deepEqual(events, [{ kind: "ended", reason: { name: "refused", error } }]);
  }
});

test("oversized hello result refuses both sides", async () => {
  const error = errorObject("IPC_MESSAGE_TOO_LARGE", { size_bytes: 420, limit_bytes: 300 }, "too large");
  const { events } = await greeted(frame({ id: 0, error: rpcError(-32603, error) }));
  assert.deepEqual(events, [{ kind: "ended", reason: { name: "refused", error } }]);
});

test("hello result over the client maximum refuses both sides", async () => {
  const { events } = await greeted(answer({ capabilities: ["x".repeat(600)] }), { maxMessageBytes: 400 });
  assert.deepEqual(told(events), [
    "fault message exceeds configured maximum",
    "ended refused expected hello result",
  ]);
});

test("refused handshake delivers only diagnostics and the final event", async () => {
  const tail = [
    frame({ id: 1, method: TASK_CANCEL, params: { taskId: "one" } }),
    frame({ id: 2, method: SESSION_STATS, params: {} }),
    frame({ method: SESSION_HEARTBEAT, params: { seq: "one" } }),
    frame({ method: "future.notice", params: {} }),
    frame({ method: SESSION_DONE, params: {} }),
  ];
  const { events, report } = await greeted(Buffer.concat([answer({ protocol: { major: 1, minor: 0 } }), ...tail]));
  assert.deepEqual(told(events), [
    "fault integer outside width or safe JSON range",
    "ended refused peer uses a different major protocol version",
  ]);
  assert.equal(report.discardedEvents, 3);
});

test("first message refusals and oversized body recovery", async () => {
  // Nothing comes before the answer, also not what core sends for nobody: a clock record or an unknown notification.
  for (const first of [
    beat(1),
    frame({ id: 1, method: SESSION_STATS, params: {} }),
    frame({ id: 0, result: {} }),
    Buffer.concat([CLOCK_FRAME, answer()]),
    Buffer.concat([frame({ method: "future.notice", params: {} }), answer()]),
  ]) {
    const { events } = await greeted(first);
    assert.deepEqual(events, [
      {
        kind: "ended",
        reason: {
          name: "refused",
          error: errorObject("IPC_FRAME_MALFORMED", { component: "core" }, "expected hello result"),
        },
      },
    ]);
  }
  const { stream, events, connection } = await up();
  stream.push(Buffer.concat([encodeFrame("x".repeat(1100)), beat(1)]));
  await turns();
  assert.deepEqual(told(events.splice(0)), ["fault message exceeds configured maximum", `${SESSION_HEARTBEAT} 1`]);
  assert.deepEqual(stream.got.map(about), [SESSION_PROTOCOL_ERROR]);
  assert.deepEqual(send(connection, 2), { kind: "sent" });
  stream.push("Content-Length: 4294967296\r\n\r\n");
  await turns();
  assert.deepEqual(told(events), ["fault content length overflow", "ended fatalFraming content length overflow"]);
});

test("a broken header behind the hello means that core was never there", async () => {
  const { stream, events, connection } = open(new Wire());
  stream.emit("connect");
  stream.push(Buffer.concat([answer(), beat(1), FATAL]));
  await turns();
  const detail = "invalid or duplicate content length";
  assert.deepEqual(told(events), [`fault ${detail}`, `ended fatalFraming ${detail}`]);
  assert.deepEqual(stream.got.map(about), [`0 ${SESSION_HELLO}`, SESSION_PROTOCOL_ERROR]);
  assert.equal(connection.report().discardedEvents, 2);
});

test("our own hello is checked before it is sent", async () => {
  const { stream, events } = open(new Wire(), { pid: -1 });
  stream.emit("connect");
  await turns();
  const detail = "integer outside width or safe JSON range";
  const error = errorObject("IPC_FRAME_MALFORMED", { component: "shell" }, detail);
  assert.deepEqual(events, [{ kind: "ended", reason: { name: "refused", error } }]);
  assert.deepEqual(stream.got, []);
});

test("handshake limit counts from the stream", async () => {
  const limit = timeout(HANDSHAKE_TIMEOUT_MS, "session handshake deadline exceeded");
  // Core does not read our hello, says nothing, or sends a byte now and then, which does not extend the time.
  for (const [reading, trickle] of [
    [false, 0],
    [true, 0],
    [true, 1],
  ] as const) {
    const { stream, events, connection } = open(new Wire());
    mock.timers.tick(OPEN_TIMEOUT_MS - 1);
    stream.reading = reading;
    stream.emit("connect");
    for (const at of range(1, 4)) {
      mock.timers.tick(HANDSHAKE_TIMEOUT_MS / 5);
      stream.push(answer().subarray((at - 1) * trickle, at * trickle));
      await turns();
    }
    mock.timers.tick(HANDSHAKE_TIMEOUT_MS / 5 - 1);
    await turns();
    assert.deepEqual(events, []);
    mock.timers.tick(1);
    await turns();
    assert.deepEqual(events, [{ kind: "ended", reason: { name: "timeout", error: limit } }]);
    assert.equal(connection.report().unsentFrames, reading ? 0 : 1);
  }
});

test("ready connections outlive the handshake deadline", async () => {
  const { stream, events, connection } = await up();
  mock.timers.tick(10 * HANDSHAKE_TIMEOUT_MS);
  await turns();
  assert.deepEqual(events, []);
  stream.push(beat(1));
  send(connection, 2);
  await turns();
  assert.deepEqual([told(events), stream.got.map(about)], [beatNames(1, 1), beatNames(2, 1)]);
});

test("an error of the stream is told by its code and without what Node says, also before it is open", async () => {
  // The pipe module has opened the pipe before the stream was made, so an error before "connect" is one of the stream as
  // well, as is one during the hello.
  for (const [code, opened] of [
    ["ECONNRESET", false],
    ["EPERM", false],
    ["ECONNRESET", true],
    ["EPERM", true],
  ] as const) {
    const { stream, events } = open(new Wire());
    if (opened) stream.emit("connect");
    stream.destroy(Object.assign(new Error("quotes the path"), { code }));
    await turns();
    assert.deepEqual(events, [{ kind: "ended", reason: { name: "io", error: gone(`stream read failed: ${code}`) } }]);
  }
});

test("a stream that is not open within the bound ends with a numeric timeout once it has closed", async (t) => {
  // A socket that net.connect is still opening to a busy pipe stands in for a stream that does not say it is open in
  // time and whose close takes long. Shell B opens no pipe this way: its module does not wait for a busy pipe. A server
  // whose thread stands still gives its waiting instances away and makes no new ones.
  const name = `${PIPE_PREFIX}test-${randomUUID()}`;
  const gate = new Int32Array(new SharedArrayBuffer(4));
  const source = `
    const { parentPort, workerData: { name, gate } } = require("node:worker_threads");
    const server = require("node:net").createServer((socket) => socket.on("error", () => {}).resume());
    server.listen(name, () => {
      parentPort.postMessage("listening");
      Atomics.wait(gate, 0, 0);
    });`;
  const worker = new Worker(source, { eval: true, workerData: { name, gate } });
  t.after(() => worker.terminate());
  await once(worker, "message");
  let connected = 0;
  const others = range(0, 8).map(() => net.connect(name, () => (connected += 1)).on("error", () => {}));
  t.after(() => others.forEach((socket) => socket.destroy()));
  await turns();
  assert.ok(connected < others.length, "the pipe is busy");
  const { stream, events } = open(net.connect(name));
  mock.timers.tick(OPEN_TIMEOUT_MS - 1);
  await turns();
  assert.ok(!stream.destroyed);
  mock.timers.tick(1);
  await turns();
  assert.ok(stream.destroyed);
  // The socket closes only when Windows' wait for the pipe, in a thread of its own, has ended, and the end is told only
  // once the stream has closed: only then may another attempt start.
  assert.deepEqual(events, []);
  Atomics.store(gate, 0, 1);
  Atomics.notify(gate, 0);
  await until(() => ended(events));
  const error = timeout(OPEN_TIMEOUT_MS, "pipe connect deadline exceeded");
  assert.deepEqual(events, [{ kind: "ended", reason: { name: "timeout", error } }]);
});

test("a limit that fires after a blocked loop looks at the stream before it acts", async (t) => {
  mock.timers.reset();
  const { name } = await pipe(t, greet);
  let opened: ReturnType<typeof open> | undefined;
  // From here the loop goes to the timers first and only then to what has been completed.
  setImmediate(() => {
    opened = open(net.connect(name));
    Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, OPEN_TIMEOUT_MS + 50);
  });
  await until(() => opened !== undefined && opened.events.length > 0);
  assert.deepEqual(told(opened?.events ?? []), ["ready"]);
  opened?.connection.close();
});

test("a completion that waits while its limit fires is in time", async () => {
  const opening = open(new Wire());
  mock.timers.tick(OPEN_TIMEOUT_MS);
  opening.stream.emit("connect");
  await turns();
  mock.timers.tick(HANDSHAKE_TIMEOUT_MS);
  opening.stream.push(answer());
  await turns();
  assert.deepEqual(told(opening.events), ["ready"]);
  const { stream, events, connection } = await up();
  stream.reading = false;
  send(connection, 1);
  mock.timers.tick(WRITE_TIMEOUT_MS);
  stream.readOne();
  await turns();
  assert.deepEqual([stream.got.map(about), events], [beatNames(1, 1), []]);
});

test("a sender tells an ended connection from a refused message", async () => {
  const { stream, events, connection } = await up();
  assert.equal(refusal(send(connection, 1, 1000)).code, "IPC_MESSAGE_TOO_LARGE");
  assert.deepEqual(send(connection, 2), { kind: "sent" });
  stream.push(null);
  await turns();
  assert.deepEqual(told(events), ["ended peerClosed peer closed between frames"]);
  // The same for a message that would never have been taken.
  const lost = gone("not sent: the connection to core has ended (peer closed between frames)");
  for (const size of [0, 1000]) assert.deepEqual(refusal(send(connection, 3, size)), lost);
});

test("a message for an ended connection is not sent and a refused one leaves it open", async () => {
  const { stream, connection } = await up();
  const shape = connection.request(TASK_CANCEL, { taskId: 1 });
  const kind = connection.request(SESSION_HEARTBEAT, heartbeat(1));
  assert.deepEqual(refusal(shape.sending), {
    code: "IPC_FRAME_MALFORMED",
    params: { component: "shell" },
    englishDetail: "expected string",
  });
  assert.equal(refusal(kind.sending).englishDetail, "method direction mismatch");
  assert.deepEqual(connection.request(TASK_LIST, {}), { id: 3, sending: { kind: "sent" } });
  stream.destroy();
  await turns();
  const lost = gone("not sent: the connection to core has ended (peer closed between frames)");
  const refuse = connection.refuse(4, rpcError(-32600, gone("x")));
  for (const sending of [connection.request(TASK_LIST, {}).sending, send(connection, 1), refuse]) {
    assert.deepEqual(refusal(sending), lost);
  }
  // Without a reason when we closed it ourselves.
  const { connection: closed } = await up();
  closed.close();
  assert.deepEqual(refusal(send(closed, 1)), gone("not sent: the connection to core has ended"));
});

test("answered request ids can be used again", async () => {
  const { stream, events, connection } = await up();
  const refused = rpcError(-32601, errorObject("IPC_METHOD_NOT_FOUND", { component: "shell", method: "m" }, "no"));
  for (let round = 0; round < 2; round++) {
    stream.push(frame({ id: 5, method: SESSION_STATS, params: {} }));
    stream.push(frame({ id: 8, method: TASK_CANCEL, params: { taskId: "one" } }));
    await turns();
    assert.deepEqual(told(events.splice(0)), [`8 ${TASK_CANCEL}`]);
    assert.deepEqual(connection.refuse(8, refused), { kind: "sent" });
    await turns();
    assert.deepEqual(stream.got.splice(0).map(about), ["5 result", "8 -32601 IPC_METHOD_NOT_FOUND"]);
  }
  assert.equal(refusal(connection.refuse(8, refused)).englishDetail, "unknown response id");
});

test("automatic oversized stats response becomes internal error", async () => {
  const notes = range(0, 20).map((i) => frame({ method: `future.method${i}`, params: {} }));
  const ask = frame({ id: 1, method: SESSION_STATS, params: {} });
  const { stream, events } = await up(1000, 512);
  stream.push(Buffer.concat([...notes, ask]));
  await turns();
  const error = stream.got[0]?.error;
  assert.deepEqual([error?.code, error?.data.code], [-32603, "IPC_MESSAGE_TOO_LARGE"]);
  assert.deepEqual([stream.got.length, error?.data.params.limit_bytes], [1, 512]);
  assert.ok(events.every((event) => event.kind === "received" && event.event.kind === "unknownNotification"));
  // If not even this error fits, nothing is sent and the host hears of it.
  const small = await up(1000, 100);
  small.stream.push(Buffer.concat([ask, beat(1)]));
  await turns();
  assert.deepEqual(told(small.events), [`${SESSION_HEARTBEAT} 1`, "fault outbound message exceeds maximum"]);
  assert.deepEqual(small.stream.got, []);
});

test("the stream gets one frame at a time", async () => {
  const { stream, connection } = await up();
  stream.reading = false;
  for (const seq of range(0, 4)) send(connection, seq, 500);
  for (const seq of range(0, 4)) {
    assert.equal(stream.writableLength, encodeFrame("x".repeat(bodyBytes(beat(seq, 500)))).length);
    assert.equal(connection.report().unsentFrames, 4 - seq);
    stream.readOne();
    await turns();
  }
  assert.deepEqual([stream.writableLength, stream.got.map(about)], [0, beatNames(0, 4)]);
});

test("waiting senders take turns in arrival order", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  const first = fill(connection, 800);
  // Small ones would fit long before the large one in front of them.
  const line = range(first + 1, 8).map((seq) => send(connection, seq));
  assert.deepEqual(line, range(2, 8).map((ticket) => ({ kind: "waits", ticket })));
  stream.flow();
  await turns();
  assert.deepEqual(stream.got.map(about), beatNames(0, first + 9));
  assert.deepEqual(told(events), range(1, 9).map((ticket) => `waited ${ticket} sent`));
});

test("a frame that leaves lets go as much of the line as then has room", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  // One on its way and 3200 bytes in the queue leave no room for a message of the largest size.
  for (const seq of range(0, 5)) assert.equal(sized(connection, seq, 800).kind, "sent");
  for (const seq of range(5, 4)) assert.equal(sized(connection, seq, 120).kind, "waits");
  // The next one is on its way then, and all four fit behind the 2400 bytes that are left.
  stream.readOne();
  await turns();
  assert.deepEqual(told(events), range(1, 4).map((ticket) => `waited ${ticket} sent`));
});

test("a message goes behind those that wait, also when there is room", async () => {
  const opened = await up();
  const { stream, events, connection } = opened;
  stream.reading = false;
  const first = fill(connection, 800);
  for (const seq of [1, 2]) send(connection, first + seq);
  // The second of the line has got its room, and there is more.
  opened.react = (event) => {
    if (event.kind === "waited" && event.ticket === 2) assert.equal(send(connection, first + 3).kind, "waits");
  };
  stream.flow();
  await turns();
  assert.deepEqual(stream.got.map(about), beatNames(0, first + 4));
  assert.deepEqual(told(events), range(1, 4).map((ticket) => `waited ${ticket} sent`));
});

test("until gives up at its deadline", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  const first = fill(connection, 800);
  pass(SEND_WAIT_MS / 2);
  send(connection, first + 1);
  pass(SEND_WAIT_MS / 2 - 1);
  await turns();
  assert.deepEqual(events, []);
  pass(1);
  await turns();
  const error = timeout(SEND_WAIT_MS, "not sent: the queue to core had no room");
  assert.deepEqual(events.splice(0), [{ kind: "waited", ticket: 1, error }]);
  // The one behind it has its own time and the next turn; the one that gave up is neither sent nor counted.
  stream.flow();
  await turns();
  assert.deepEqual(told(events), ["waited 2 sent"]);
  assert.deepEqual(stream.got.map(about), [...beatNames(0, first), ...beatNames(first + 1, 1)]);
  assert.equal(connection.report().stats.byMethod[SESSION_HEARTBEAT]?.msgsOut, first + 1);
  pass(10 * SEND_WAIT_MS);
  await turns();
  assert.equal(events.length, 1, "each ticket is told once");
});

test("a busy thread uses up one step of the wait for room, not the whole wait", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  const first = fill(connection, 800);
  send(connection, first + 1);
  // Core reads while the thread is busy for longer than the whole wait. Then one frame leaves in each turn, and the
  // second message of the line has room after the second frame.
  mock.timers.tick(10 * SEND_WAIT_MS);
  for (let frame = 0; frame < 2; frame++) {
    stream.readOne();
    await turn();
  }
  assert.deepEqual(told(events), ["waited 1 sent", "waited 2 sent"]);
});

test("after a busy stretch the wait for room has its three other steps of 25 ms", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  fill(connection, 800);
  mock.timers.tick(10 * SEND_WAIT_MS);
  pass((3 * SEND_WAIT_MS) / 4 - 1);
  await turns();
  assert.deepEqual(events, []);
  pass(1);
  await turns();
  assert.deepEqual(told(events), ["waited 1 not sent: the queue to core had no room"]);
});

test("a deadline that has passed does not stop a send that needs no wait", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  const first = fill(connection, 800);
  pass(SEND_WAIT_MS);
  stream.flow();
  await turns();
  assert.deepEqual(told(events), ["waited 1 sent"]);
  assert.deepEqual(stream.got.map(about), beatNames(0, first + 1));
});

test("a message that core would never take does not wait", async () => {
  const { stream, events, connection } = await up(1000, 900);
  stream.reading = false;
  fill(connection, 700);
  const before = connection.report();
  assert.deepEqual(refusal(send(connection, 1, 900)).params, {
    size_bytes: bodyBytes(beat(1, 900)),
    limit_bytes: 900,
  });
  assert.deepEqual(refusal(connection.notify(SESSION_HEARTBEAT, {})).params, { component: "shell" });
  assert.deepEqual(connection.report(), before);
  stream.flow();
  await turns();
  assert.deepEqual(told(events), ["waited 1 sent"]);
});

test("what is wrong with a waiting message only at its turn is told then", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  const first = fill(connection, 800);
  assert.equal(connection.refuse(77, rpcError(-32601, gone("x"))).kind, "waits");
  send(connection, first + 1);
  stream.flow();
  await turns();
  assert.deepEqual(told(events), ["waited 1 sent", "waited 2 unknown response id", "waited 3 sent"]);
  assert.deepEqual(stream.got.map(about), beatNames(0, first + 2));
});

test("server sends within the smaller limit of its client", async () => {
  const { stream, events, connection } = await up(4096, 1024);
  stream.reading = false;
  assert.equal(refusal(send(connection, 1, 2000)).params.limit_bytes, 1024);
  // Room is kept for one message of the size that both take, not of our own maximum, and is used to its last byte:
  // one message is on its way, and sixteen fill the queue of 4 x 4096 bytes.
  const kinds = range(0, 18).map((seq) => sized(connection, seq, 1024).kind);
  assert.deepEqual(kinds, [...Array<string>(17).fill("sent"), "waits"]);
  // The reserve for automatic answers is one such message too: ten answers of about 200 bytes go beyond it.
  stream.push(Buffer.concat(range(100, 10).map((id) => frame({ id, method: "future.method", params: {} }))));
  await turns();
  assert.match(reason(events).error.englishDetail, /^automatic reply reserve exhausted/);
});

test("fifo senders make progress while peer keeps reading", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  const first = fill(connection, 800);
  const step = 40;
  const count = 300;
  assert.ok(count * step > WRITE_TIMEOUT_MS && 2 * step < SEND_WAIT_MS);
  for (const seq of range(first + 1, count)) {
    send(connection, seq, seq % 4 === 0 ? 800 : 0);
    mock.timers.tick(step);
    stream.readOne();
    await turn();
  }
  stream.flow();
  await until(() => stream.got.length === first + 1 + count);
  assert.deepEqual(stream.got.map(about), beatNames(0, first + 1 + count));
  assert.ok(events.length > 1 && events.every((event) => event.kind === "waited" && event.error === null));
});

/** A connection whose queue holds so many bytes, and a request of core whose automatic answer has so many. */
async function withFullQueue() {
  const opened = await up();
  opened.stream.reading = false;
  const first = fill(opened.connection, 800);
  const params = { component: "shell", method: "future.method" };
  const data = errorObject("IPC_METHOD_NOT_FOUND", params, "unknown request method");
  const size = bodyBytes(frame({ id: 100, error: rpcError(-32601, data) }));
  const asks = (count: number) =>
    Buffer.concat(range(100, count).map((id) => frame({ id, method: "future.method", params: {} })));
  // Four messages of the largest size, and one more for the answers.
  const fits = Math.floor((5 * 1000 - (first - 1) * bodyBytes(beat(1, 800))) / size);
  return { ...opened, first, asks, fits };
}

test("automatic reply reserve is used then drained", async () => {
  const { stream, events, first, asks, fits } = await withFullQueue();
  assert.ok(fits > 1);
  stream.push(asks(fits));
  await turns();
  assert.deepEqual(events, []);
  stream.flow();
  await turns();
  const answers = range(100, fits).map((id) => `${id} -32601 IPC_METHOD_NOT_FOUND`);
  assert.deepEqual(stream.got.map(about), [...beatNames(0, first), ...answers, ...beatNames(first, 1)]);
  assert.deepEqual(told(events), ["waited 1 sent"]);
});

test("our last notice leaves also when the reserve is used up", async () => {
  const { stream, events, first, asks, fits } = await withFullQueue();
  stream.push(asks(fits));
  stream.push(FATAL);
  stream.flow();
  await turns();
  const detail = "invalid or duplicate content length";
  assert.equal(stream.got.length, first + fits + 1);
  assert.equal(stream.got.at(-1)?.method, SESSION_PROTOCOL_ERROR);
  assert.deepEqual(told(events).slice(-1), [`ended fatalFraming ${detail}`]);
});

test("automatic reply reserve exhaustion beats write timeout", async () => {
  const { stream, events, connection, first, asks, fits } = await withFullQueue();
  stream.push(asks(fits + 1));
  await turns();
  const error = timeout(WRITE_TIMEOUT_MS, "automatic reply reserve exhausted: peer asks faster than it reads");
  assert.deepEqual(events, [
    { kind: "received", event: { kind: "protocolError", error } },
    { kind: "waited", ticket: 1, error: gone(`not sent: the connection to core has ended (${error.englishDetail})`) },
    { kind: "ended", reason: { name: "timeout", error } },
  ]);
  assert.equal(connection.report().unsentFrames, first + fits + 1);
});

test("the reserve for automatic answers is used to its last byte", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  // One message on its way and 4000 bytes in the queue, behind which the reserve has room for 1000 more.
  for (const seq of range(0, 5)) assert.equal(sized(connection, seq, 1000).kind, "sent");
  // The answer to a method that the shell does not have repeats its name.
  const data = (method: string) =>
    errorObject("IPC_METHOD_NOT_FOUND", { component: "shell", method }, "unknown request method");
  const bytes = bodyBytes(frame({ id: 1, error: rpcError(-32601, data("")) }));
  stream.push(frame({ id: 1, method: "f".repeat(1000 - bytes), params: {} }));
  await turns();
  assert.deepEqual(events, []);
  assert.equal(connection.report().stats.byMethod["<unknown>"]?.bytesOut, 1000);
  stream.push(frame({ id: 2, method: "f", params: {} }));
  await turns();
  assert.match(reason(events).error.englishDetail, /^automatic reply reserve exhausted/);
});

test("inbound bytes are bounded", async () => {
  const { stream, events } = await up();
  stream.push(beats(0, 150));
  assert.equal(events.length, 64);
  assert.ok(stream.isPaused());
  stream.push(beats(150, 10));
  // The windows get their turn after every 64 messages, and nothing more is read before these are handled.
  for (const handled of [128, 160]) {
    assert.ok(stream.readableLength > 0);
    await turn();
    assert.equal(events.length, handled);
  }
  assert.deepEqual(told(events), beatNames(0, 160));
  assert.ok(!stream.isPaused());
});

test("the chunks that come in one turn share its 64 events", async () => {
  const { stream, events } = await up();
  // Node hands over chunk after chunk in one turn while the pipe has data, and none of these fills a turn alone.
  for (const from of range(0, 5)) stream.push(beats(60 * from, 60));
  for (const handled of [64, 128, 192, 256, 300]) {
    assert.equal(events.length, handled);
    await turn();
  }
  assert.deepEqual(told(events), beatNames(0, 300));
});

test("what comes up between two turns waits for its turn", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  fill(connection, 800);
  stream.push(beats(0, 100));
  stream.readOne();
  assert.deepEqual(told(events), beatNames(0, 64));
  await turns();
  assert.deepEqual(told(events), [...beatNames(0, 100), "waited 1 sent"]);
});

test("the end waits behind the messages that were read before it", async () => {
  for (const [end, expected] of [
    [(stream: Wire) => stream.push(null), "ended peerClosed peer closed between frames"],
    [(stream: Wire) => stream.destroy(new Error("without a code")), "ended io stream read failed: unknown error"],
  ] as const) {
    const { stream, events, connection } = await up();
    stream.push(beats(0, 200));
    end(stream);
    await until(() => ended(events));
    assert.deepEqual(told(events), [...beatNames(0, 200), expected]);
    assert.equal(connection.report().stats.byMethod[SESSION_HEARTBEAT]?.msgsIn, 200);
  }
});

test("write timeout releases waiting sender and flushes decoded events", async () => {
  const opened = await up();
  const { stream, events, connection } = opened;
  stream.reading = false;
  const first = fill(connection, 800);
  pass(WRITE_TIMEOUT_MS - 1);
  await turns();
  assert.deepEqual(told(events.splice(0)), ["waited 1 not sent: the queue to core had no room"]);
  send(connection, first);
  stream.push(beats(0, 200));
  pass(1);
  const late = gone("not sent: the connection to core has ended (frame write deadline exceeded)");
  opened.react = (event) => {
    if (words(event) === `${SESSION_HEARTBEAT} 199`) assert.deepEqual(refusal(send(connection, 0)), late);
  };
  await until(() => ended(events));
  const error = timeout(WRITE_TIMEOUT_MS, "frame write deadline exceeded");
  assert.deepEqual(told(events.splice(0, 200)), beatNames(0, 200));
  assert.deepEqual(events, [
    { kind: "waited", ticket: 2, error: late },
    { kind: "ended", reason: { name: "timeout", error } },
  ]);
  assert.equal(connection.report().unsentFrames, first);
});

test("write timeout is the reason while the reader is blocked", async (t) => {
  const { name } = await pipe(t, greet, { pauseOnConnect: true });
  const { events, connection } = await connect(name);
  // More than a pipe takes while nobody reads it.
  send(connection, 1, 500_000);
  await turns();
  mock.timers.tick(WRITE_TIMEOUT_MS);
  await until(() => ended(events));
  const error = timeout(WRITE_TIMEOUT_MS, "frame write deadline exceeded");
  assert.deepEqual(events, [{ kind: "ended", reason: { name: "timeout", error } }]);
  assert.equal(connection.report().unsentFrames, 1);
});

test("a frame has its time from when the stream took it, whatever is queued behind it", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  send(connection, 1);
  // More comes behind it while core does not read.
  mock.timers.tick(6000);
  for (const seq of [2, 3]) send(connection, seq);
  mock.timers.tick(WRITE_TIMEOUT_MS - 6000 - 1);
  await turns();
  assert.deepEqual(events, []);
  mock.timers.tick(1);
  await turns();
  assert.deepEqual(reason(events).error, timeout(WRITE_TIMEOUT_MS, "frame write deadline exceeded"));
});

test("fatal header ends promptly and reports to reading peer", async () => {
  const { stream, events } = await up();
  // The request before the broken header gets no answer any more.
  stream.push(Buffer.concat([beat(1), frame({ id: 5, method: SESSION_STATS, params: {} }), FATAL, beat(2)]));
  await turns();
  const detail = "invalid or duplicate content length";
  assert.deepEqual(told(events), [`${SESSION_HEARTBEAT} 1`, `fault ${detail}`, `ended fatalFraming ${detail}`]);
  const error = errorObject("IPC_FRAME_MALFORMED", { component: "core" }, detail);
  assert.deepEqual(stream.got, [{ jsonrpc: "2.0", method: SESSION_PROTOCOL_ERROR, params: { error } }]);
  assert.deepEqual(reason(events).error, error);
});

test("protocol error notice follows queued frames", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  const first = fill(connection, 800);
  stream.push(FATAL);
  await turns();
  const detail = "invalid or duplicate content length";
  const lost = `not sent: the connection to core has ended (${detail})`;
  assert.deepEqual(told(events), [`fault ${detail}`, `waited 1 ${lost}`]);
  assert.equal(refusal(send(connection, 0)).englishDetail, lost);
  // What comes while our notice leaves is dropped.
  stream.push(beats(0, 10));
  stream.flow();
  await turns();
  assert.deepEqual(stream.got.map(about), [...beatNames(0, first), SESSION_PROTOCOL_ERROR]);
  assert.deepEqual(told(events.splice(2)), [`ended fatalFraming ${detail}`]);
  assert.equal(connection.report().unsentFrames, 0);
});

test("fatal header closes after a second when the peer never reads", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  for (const seq of [0, 1]) send(connection, seq);
  stream.push(FATAL);
  mock.timers.tick(DRAIN_MS - 1);
  await turns();
  assert.ok(!stream.destroyed && !ended(events));
  mock.timers.tick(1);
  await turns();
  assert.equal(reason(events).name, "fatalFraming");
  assert.equal(connection.report().unsentFrames, 3);
});

test("our last notice has its second also when the hello has less time left", async () => {
  const { stream, events } = open(new Wire());
  stream.reading = false;
  stream.emit("connect");
  mock.timers.tick(HANDSHAKE_TIMEOUT_MS - 1);
  stream.push(FATAL);
  await turns();
  mock.timers.tick(DRAIN_MS - 1);
  await turns();
  assert.ok(!stream.destroyed);
  mock.timers.tick(1);
  await turns();
  assert.equal(reason(events).name, "fatalFraming");
});

test("a notice that core would not take is told and not waited for", async () => {
  const { stream, events } = await up(1000, 50);
  stream.push(FATAL);
  await turns();
  const detail = "invalid or duplicate content length";
  assert.deepEqual(told(events), [
    `fault ${detail}`,
    "fault outbound message exceeds maximum",
    `ended fatalFraming ${detail}`,
  ]);
});

test("the last notice reaches core before the pipe is closed", async (t) => {
  const got: Message[] = [];
  const { name, sockets } = await pipe(t, greet, { pauseOnConnect: true });
  const { events, connection } = await connect(name);
  send(connection, 1);
  sockets[0]?.write(FATAL);
  await until(() => ended(events));
  // Only now does core read.
  const decoder = new Decoder(2 ** 30);
  sockets[0]?.on("data", (chunk: Buffer) => got.push(...read(decoder, chunk)));
  sockets[0]?.resume();
  await until(() => got.length === 3);
  assert.deepEqual(got.map(about), [`0 ${SESSION_HELLO}`, `${SESSION_HEARTBEAT} 1`, SESSION_PROTOCOL_ERROR]);
});

test("broken pipe frees a waiting sender while the host is idle", async (t) => {
  const { name, sockets } = await pipe(t, greet, { pauseOnConnect: true });
  const { events, connection } = await connect(name);
  fill(connection, 900_000);
  await turns();
  sockets[0]?.destroy();
  await until(() => ended(events));
  const { name: kind, error } = reason(events);
  assert.equal(kind, "peerClosed");
  assert.match(error.englishDetail, /^peer closed while writing: (EOF|EPIPE)$/);
  assert.deepEqual(events[0], {
    kind: "waited",
    ticket: 1,
    error: gone(`not sent: the connection to core has ended (${error.englishDetail})`),
  });
  assert.equal(events.length, 2);
});

test("frames dropped after a broken pipe count as unsent", async (t) => {
  const { name, sockets } = await pipe(t, greet, { pauseOnConnect: true });
  const { events, connection } = await connect(name);
  for (const seq of range(0, 3)) send(connection, seq, 500_000);
  await turns();
  sockets[0]?.destroy();
  await until(() => ended(events));
  assert.equal(connection.report().unsentFrames, 3);
  assert.equal(connection.report().stats.byMethod[SESSION_HEARTBEAT]?.msgsOut, 3);
});

test("a write fails with the reason that its code gives", async () => {
  for (const [code, expected] of [
    ["EPIPE", "ended peerClosed peer closed while writing: EPIPE"],
    ["EOF", "ended peerClosed peer closed while writing: EOF"],
    ["ECANCELED", "ended io stream write failed: ECANCELED"],
    [undefined, "ended io stream write failed: unknown error"],
  ] as const) {
    const { stream, events, connection } = await up();
    stream._write = (_chunk, _encoding, done) => done(Object.assign(new Error("quotes the path"), { code }));
    send(connection, 1);
    await turns();
    assert.deepEqual(told(events), [expected]);
    assert.equal(connection.report().unsentFrames, 1);
  }
});

test("the stream may end in halves, fail without closing or close without a word", async () => {
  const half = "Content-Length: 10\r\n\r\nabcde";
  const reset = Object.assign(new Error("quotes the path"), { code: "ECONNRESET" });
  for (const [end, expected] of [
    // Our half of this stream stays open, as that of a pipe can.
    [(stream: Wire) => stream.push(null), "ended peerClosed peer closed between frames"],
    [(stream: Wire) => stream.emit("error", reset), "ended io stream read failed: ECONNRESET"],
    [(stream: Wire) => stream.destroy(), "ended peerClosed peer closed between frames"],
    [(stream: Wire) => stream.push(half) && stream.destroy(), "ended truncatedFrame truncated frame at end of stream"],
  ] as const) {
    const { stream, events, connection } = await up();
    stream.reading = false;
    send(connection, 1);
    end(stream);
    await turns();
    assert.deepEqual(told(events), [expected]);
    assert.ok(stream.destroyed);
    assert.equal(connection.report().unsentFrames, 1);
  }
});

test("killed peer mid frame delivers final and next client works", async (t) => {
  const { name } = await pipe(t, (socket) => {
    socket.write(Buffer.concat([answer(), beat(1), Buffer.from("Content-Length: 10\r\n\r\nabcde")]), () =>
      socket.destroy(),
    );
  });
  for (let round = 0; round < 2; round++) {
    const { events } = open(net.connect(name));
    await until(() => ended(events));
    assert.deepEqual(told(events), [
      "ready",
      `${SESSION_HEARTBEAT} 1`,
      "ended truncatedFrame truncated frame at end of stream",
    ]);
    assert.equal(reason(events).error.code, "IPC_PEER_GONE");
  }
});

test("simultaneous mixed size duplex traffic", async (t) => {
  const maxMessageBytes = 262_144;
  const sizes = range(0, 120).map((seq) => [31, 4093, 65_521, 131_071][seq % 4] ?? 0);
  const got: Message[] = [];
  const { name } = await pipe(t, (socket) => {
    const decoder = new Decoder(maxMessageBytes);
    socket.on("data", (chunk) => got.push(...read(decoder, chunk)));
    socket.write(answer({ maxMessageBytes }));
    sizes.forEach((size, seq) => socket.write(beat(seq, size)));
  });
  const { events, connection } = open(net.connect(name), { maxMessageBytes });
  await until(() => events.length > 0);
  for (const [seq, size] of sizes.entries()) {
    const sending = send(connection, seq, size);
    if (sending.kind !== "waits") continue;
    await until(() => events.some((event) => event.kind === "waited" && event.ticket === sending.ticket));
  }
  const core = () => events.flatMap((event) => (event.kind === "received" ? event.event : []));
  await until(() => got.length === sizes.length + 1 && core().length === sizes.length);
  for (const [seq, size] of sizes.entries()) {
    const params = heartbeat(seq, size);
    assert.deepEqual(got[seq + 1], { jsonrpc: "2.0", method: SESSION_HEARTBEAT, params });
    const message = { kind: "notification", method: SESSION_HEARTBEAT, params };
    assert.deepEqual(core()[seq], { kind: "message", message });
  }
  const waited = events.filter((event) => event.kind === "waited");
  assert.ok(waited.length > 0 && waited.every((event) => event.error === null));
  connection.close();
});

test("closing sends no automatic replies", async () => {
  const { stream, events, connection } = await up();
  stream.push(beats(0, 3));
  connection.close();
  const report = connection.report();
  // A stream that was destroyed can still have something to hand over.
  stream.emit("data", Buffer.concat([frame({ id: 77, method: SESSION_STATS, params: {} }), beat(5), FATAL]));
  await turns();
  assert.deepEqual(told(events), beatNames(0, 3));
  assert.deepEqual([connection.report(), stream.got], [report, []]);
});

test("a second close waits for the first and agrees", async () => {
  // After the close nothing that was on its way has an effect, in whatever state the connection was.
  for (const broken of [false, true]) {
    const { stream, events, connection } = await up();
    stream.reading = false;
    const first = fill(connection, 800);
    stream.push(Buffer.concat([beats(0, 200), ...(broken ? [FATAL] : [])]));
    assert.equal(events.splice(0).length, 64);
    connection.close();
    assert.ok(stream.destroyed);
    const report = connection.report();
    assert.equal(report.unsentFrames, first + (broken ? 1 : 0));
    pass(WRITE_TIMEOUT_MS);
    stream.readOne();
    stream.emit("error", new Error("late"));
    await turns();
    connection.close();
    await turns();
    // Core could still read the frame that was being written.
    assert.deepEqual([connection.report(), events, stream.got.map(about)], [report, [], beatNames(0, 1)]);
  }
});

test("a close destroys the stream also when a step before it throws, and still throws", async () => {
  const { stream, connection } = await up();
  // The limit that the close cancels first cannot be cancelled.
  const broken = mock.method(globalThis, "clearImmediate", () => {
    throw new Error("broken on purpose");
  });
  try {
    assert.throws(() => connection.close(), /broken on purpose/);
  } finally {
    broken.mock.restore();
  }
  assert.ok(stream.destroyed);
});

test("a close destroys the stream also when the limit of a waiting message cannot be cancelled", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  fill(connection, 800);
  // The limit of the message that waits is the first that the close cancels.
  const broken = mock.method(globalThis, "clearImmediate", () => {
    throw new Error("broken on purpose");
  });
  try {
    assert.throws(() => connection.close(), /broken on purpose/);
  } finally {
    broken.mock.restore();
  }
  assert.ok(stream.destroyed);
  await turns();
  assert.deepEqual(told(events), []);
});

test("a close from an event is the last thing that is heard of the connection", async () => {
  const opened = await up();
  opened.react = () => opened.connection.close();
  opened.stream.push(beats(0, 5));
  await turns();
  assert.deepEqual(told(opened.events), beatNames(0, 1));
});

test("what was sent leaves before a drained connection closes, and nothing more is taken", async () => {
  const { stream, events, connection } = await up();
  stream.reading = false;
  for (const seq of [0, 1]) assert.deepEqual(send(connection, seq), { kind: "sent" });
  let closed = 0;
  connection.drain(() => (closed += 1));
  assert.equal(refusal(send(connection, 2)).code, "IPC_PEER_GONE");
  await turns();
  assert.deepEqual([stream.got, closed, stream.destroyed], [[], 0, false]);
  stream.readOne();
  await turns();
  assert.equal(closed, 0, "the second message is still on its way");
  stream.readOne();
  await turns();
  assert.deepEqual([stream.got.map(about), closed, stream.destroyed], [beatNames(0, 2), 1, true]);
  assert.deepEqual([events, connection.report().unsentFrames], [[], 0]);
});

test("a drain is over at once when nothing is on its way or the peer has gone", async () => {
  const idle = await up();
  let closed = 0;
  idle.connection.drain(() => (closed += 1));
  await turns();
  assert.deepEqual([closed, idle.stream.destroyed, idle.events], [1, true, []]);

  // The peer goes while a message is on its way to it.
  const left = await up();
  left.stream.reading = false;
  send(left.connection, 0);
  left.connection.drain(() => (closed += 1));
  left.stream.push(null);
  await turns();
  assert.deepEqual([closed, left.events], [2, []]);

  // It went before.
  const gone = await up();
  gone.stream.push(null);
  await turns();
  assert.ok(ended(gone.events));
  gone.connection.drain(() => (closed += 1));
  assert.equal(closed, 3);
});

test("a drained connection that core does not read closes by the limit of the write or by a close", async () => {
  for (const isClosed of [false, true]) {
    const { stream, events, connection } = await up();
    stream.reading = false;
    send(connection, 0);
    let closed = 0;
    connection.drain(() => (closed += 1));
    await turns();
    assert.equal(closed, 0);
    if (isClosed) connection.close();
    else pass(WRITE_TIMEOUT_MS);
    await turns();
    assert.deepEqual([closed, stream.destroyed, events], [1, true, []]);
  }
});

test("a close while the pipe opens leaves core without a hello", async (t) => {
  const got: Buffer[] = [];
  const { name, sockets } = await pipe(t, (socket) => socket.on("data", (chunk) => got.push(chunk)));
  const { stream, events, connection } = open(net.connect(name));
  connection.close();
  await once(stream, "close");
  // A later connection shows that core has seen this one.
  const other = net.connect(name).end();
  await until(() => sockets.length === 2);
  await once(other, "close");
  assert.deepEqual([got, events], [[], []]);
  assert.equal(connection.report().unsentFrames, 0);
});

test("two hundred connections do not leak handles", async (t) => {
  const { name, sockets } = await pipe(t, (socket) => {
    greet(socket);
    socket.on("data", (chunk: Buffer) => chunk.includes(TASK_LIST) && socket.destroy());
  });
  const held = () => process.getActiveResourcesInfo().filter((name) => name !== "Immediate");
  const timers = () => held().filter((name) => name === "Timeout").length;
  mock.timers.reset();
  const before = [held().length, timers()] as const;
  for (let round = 0; round < 200; round++) {
    const { stream, events, connection } = open(net.connect(name));
    const closed = once(stream, "close");
    // Closed while it opens, when it is ready, after a message, and by core.
    if (round % 4 > 0) await until(() => events.length > 0);
    if (round % 4 === 2) send(connection, round);
    if (round % 4 === 3) connection.request(TASK_LIST, {});
    else connection.close();
    await closed;
    assert.equal(timers(), before[1], `round ${round}`);
  }
  // The other ends close a little later.
  await until(() => held().length <= before[0]);
  assert.ok(sockets.length >= 150);
});

test("link report preserves each distinct counter", async () => {
  const { stream, connection } = open(new Wire());
  stream.reading = false;
  stream.emit("connect");
  const refused = frame({ id: 0, error: rpcError(-32600, gone("no")) });
  const invalid = frame({ method: SESSION_HEARTBEAT, params: { seq: -1 } });
  const cut = "Content-Length: 10\r\n\r\nabcde";
  stream.push(Buffer.concat([refused, beats(0, 3), invalid, Buffer.from(cut)]));
  await turns();
  const { stats, ...counts } = connection.report();
  assert.deepEqual(counts, {
    unsentFrames: 1,
    inboundWaits: 0,
    discardedEvents: 3,
    panickedThreads: 0,
    uncountedFrames: 2,
    uncountedBytes: bodyBytes(invalid) + 5,
  });
  assert.deepEqual(Object.keys(stats.byMethod).sort(), [SESSION_HEARTBEAT, SESSION_HELLO]);
});

test("a closed connection exposes uncounted bodies and final counters", async () => {
  const { stream, connection } = await up();
  const invalid = frame({ method: SESSION_HEARTBEAT, params: { seq: -1, sentQpc: 0 } });
  stream.push(Buffer.concat([CLOCK_FRAME, invalid, frame({ id: 9, method: SESSION_STATS, params: {} })]));
  await turns();
  assert.deepEqual(stream.got.map(about), ["9 result"]);
  connection.close();
  const report = connection.report();
  assert.deepEqual([report.uncountedFrames, report.uncountedBytes], [2, 128 + bodyBytes(invalid)]);
  assert.equal(report.stats.byMethod[SESSION_STATS]?.msgsOut, 1);
  assert.equal(send(connection, 1).kind, "refused");
  assert.deepEqual(connection.report(), report);
});

test("a partial body is counted before peer and local close return", async () => {
  for (const local of [false, true]) {
    const { stream, events, connection } = await up();
    stream.push("Content-Length: 10\r\n\r\nabcde");
    await turns();
    if (!local) {
      stream.push(null);
      await turns();
      assert.equal(reason(events).name, "truncatedFrame");
    }
    for (let round = 0; round < 2; round++) {
      connection.close();
      const { uncountedFrames, uncountedBytes } = connection.report();
      assert.deepEqual([uncountedFrames, uncountedBytes], [1, 5], `local close: ${local}`);
    }
  }
});

test("a notification of core is handed over as it is", async () => {
  const { stream, events } = await up();
  const params = { key: "core", value: 1 };
  stream.push(frame({ method: SETTINGS_CHANGED, params }));
  await turns();
  const message = { kind: "notification", method: SETTINGS_CHANGED, params };
  assert.deepEqual(events, [{ kind: "received", event: { kind: "message", message } }]);
});
