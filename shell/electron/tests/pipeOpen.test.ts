// SPDX-License-Identifier: GPL-3.0-or-later
// The link to core and the relay as main wires them, but without main's hop between them, which only passes the
// link's events and the page's messages on. The pipe module is made up: its answers in JSON, a socket for its
// descriptor that lives in memory. The relay writes core.connected, core.unreachable and core.linkFailed and answers
// the page. Timers and the date are made up.
import assert from "node:assert/strict";
import { Duplex } from "node:stream";
import test, { afterEach, beforeEach, mock } from "node:test";
import { SESSION_HELLO } from "../../../ui/src/generated/protocol/methods.ts";
import type { ErrorObject, Hello } from "../../../ui/src/generated/protocol/types.ts";
import { QpcClock } from "../src/plain/clock.ts";
import { CoreRelay } from "../src/plain/coreRelay.ts";
import type { Action } from "../src/plain/coreRelay.ts";
import type { Reply } from "../src/plain/endpoint.ts";
import { rpcError } from "../src/plain/envelope.ts";
import type { Envelope } from "../src/plain/envelope.ts";
import { errorObject } from "../src/plain/errors.ts";
import { encodeFrame } from "../src/plain/framing.ts";
import { Link } from "../src/plain/link.ts";
import { pipeOpen } from "../src/plain/pipeOpen.ts";
import type { PipeModule } from "../src/plain/pipeOpen.ts";
import { config } from "../src/plain/settings.ts";

const RUN = "0123456789abcdef0123456789abcdef";
/** This process as the pipe module and the hello see it: a FILETIME, more than 2^53, as a decimal string. */
const PID = 4711;
const START = "134098765432109876";
/** The pid of the pipe's server, which the module reads from the handle, and the one that core's hello claims. */
const SERVER_PID = 4242;
const HELLO_PID = 2;
const FD = 3;
const REFUSED_MS = 5000;
const LONG_MS = 15_000;
const DATE = 1_700_000_000_000;

const DENIED = { component: "core", os_error: 5 };
const OWNER = errorObject("IPC_CONNECTION_FAILED", DENIED, "pipe owner is not the current user: Win32 5");
const LABEL = errorObject("IPC_CONNECTION_FAILED", DENIED, "pipe integrity is below this process: Win32 5");
const BUSY = errorObject("IPC_TIMEOUT", { component: "core", timeout_ms: 0 }, "pipe connect deadline exceeded");
const BAD_RUN_TEXT = "run id must be 32 lowercase hexadecimal digits";
const BAD_RUN = errorObject("IPC_FRAME_MALFORMED", { component: "shell" }, BAD_RUN_TEXT);

beforeEach(() => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: DATE });
  const date = Date.now.bind(Date);
  mock.method(performance, "now", () => date() - DATE);
});
afterEach(() => {
  mock.timers.reset();
  mock.restoreAll();
});

/** The module's answers. */
const opened = (fd = FD, serverPid = SERVER_PID) => JSON.stringify({ fd, serverPid });
const refused = (error: ErrorObject) => JSON.stringify({ error });

/** The socket of a descriptor, in memory: it keeps what the shell writes and emits no "connect" by itself. */
class Socket extends Duplex {
  readonly got: { method: string; params: Hello }[] = [];
  connects = 0;

  constructor() {
    super();
    this.on("connect", () => (this.connects += 1));
  }

  override _read(): void {}

  override _write(chunk: Buffer, _encoding: BufferEncoding, done: () => void): void {
    this.got.push(JSON.parse(chunk.subarray(chunk.indexOf("\r\n\r\n") + 4).toString()));
    done();
  }
}

/** Main's wiring with a made-up module that gives these answers, one for each attempt; the link has started. */
function wired(...answers: string[]) {
  const runs: string[] = [];
  const sockets: { fd: number; socket: Socket }[] = [];
  const module: PipeModule = {
    connect: (run) => {
      runs.push(run);
      return answers.shift() ?? assert.fail("no answer left");
    },
    processStartTime: () => START,
  };
  const clock = new QpcClock(process.hrtime.bigint);
  const own = { pid: PID, buildId: "test", qpcFrequency: 10_000_000, processStartTime: module.processStartTime() };
  const core = config({ UTAI_RUN_ID: RUN }, own);
  assert.ok(core.kind === "pipe");
  const makeSocket = (fd: number) => {
    const socket = new Socket();
    sockets.push({ fd, socket });
    return socket;
  };
  const relay = new CoreRelay(null);
  const logged: { event: string; fields: object }[] = [];
  const replies: Reply[] = [];
  const reports: { peerPid?: unknown }[] = [];
  const act = (actions: Action[]) => {
    for (const action of actions) {
      if (action.kind === "log") logged.push({ event: action.event, fields: action.fields });
      if (action.kind === "answer") replies.push(action.message);
    }
  };
  const link = new Link(
    () => pipeOpen(module.connect(core.run, "core"), makeSocket),
    core.hello,
    core.run,
    clock,
    (event) => act(relay.onLink(performance.now(), event)),
    (stats) => reports.push(stats),
  );
  link.start();
  /** A page's message for core, as the window main sends it. */
  const page = (message: Envelope & { kind: "request" | "notification" }) =>
    act(relay.onPage(performance.now(), "main:1", "p1", message));
  return { link, runs, sockets, logged, replies, reports, page, hello: core.hello };
}

const turn = () => new Promise<void>((resolve) => void setImmediate(resolve));
async function turns(): Promise<void> {
  for (let i = 0; i < 5; i++) await turn();
}
/** Lets time pass until the module is asked again, and tells how long that took. */
async function pause({ runs }: { runs: string[] }): Promise<number> {
  const before = Date.now();
  const asked = runs.length;
  while (runs.length === asked && Date.now() < before + LONG_MS) mock.timers.tick(1);
  await turns();
  return Date.now() - before;
}
/** Core's answer to the hello, with the pid that core claims. */
const answer = (hello: Hello) =>
  encodeFrame(
    JSON.stringify({
      jsonrpc: "2.0",
      id: 0,
      result: { ...hello, role: "core", instance: "c1", pid: HELLO_PID, runId: RUN },
    }),
  );

test("the socket says hello after its connect on the next turn, and core.connected has the server's pid", async () => {
  const { link, runs, sockets, logged, reports, hello } = wired(opened());
  // The module was asked for the run, and its descriptor went to the socket maker.
  assert.deepEqual([runs, sockets.map(({ fd }) => fd)], [[RUN], [FD]]);
  const { socket } = sockets[0] ?? assert.fail("no socket");
  // Nothing is written before the next turn, when the socket is said to be open.
  assert.deepEqual([socket.connects, socket.got], [0, []]);
  await turn();
  assert.equal(socket.connects, 1);
  await turns();
  assert.deepEqual(
    socket.got.map(({ method, params }) => [method, params.pid, params.processStartTime]),
    [[SESSION_HELLO, PID, START]],
  );
  socket.push(answer(hello));
  await turns();
  const connected = logged.find(({ event }) => event === "core.connected");
  const peer = (connected?.fields as { peer?: { pid?: number } } | undefined)?.peer;
  // The pid of the pipe's server, not the one that the hello claims; that one stays in the counts.
  assert.equal(peer?.pid, SERVER_PID);
  assert.equal(link.stop(), true);
  assert.deepEqual(reports.map(({ peerPid }) => peerPid), [HELLO_PID]);
  assert.ok(socket.destroyed);
});

test("another owner, a lower label and a bad run id are permanent and reach core.unreachable unchanged", async () => {
  for (const error of [OWNER, LABEL, BAD_RUN]) {
    const { link, runs, sockets, logged } = wired(refused(error), refused(error));
    // Told while the link starts, before anything else, and no socket is made.
    assert.deepEqual(logged, [{ event: "core.unreachable", fields: { error, permanent: true, attempts: 1 } }]);
    assert.deepEqual(sockets, []);
    assert.equal(await pause({ runs }), REFUSED_MS, error.englishDetail);
    link.stop();
  }
});

test("a busy pipe is tried again after the normal pause", async () => {
  const { link, runs, sockets, logged } = wired(refused(BUSY), opened());
  assert.deepEqual(logged, [{ event: "core.unreachable", fields: { error: BUSY, permanent: false, attempts: 1 } }]);
  assert.equal(await pause({ runs }), 100);
  assert.deepEqual(sockets.map(({ fd }) => fd), [FD]);
  link.stop();
});

test("a stop between the open and the next turn sends nothing and tells nothing", async () => {
  const { link, sockets, logged, reports } = wired(opened());
  const { socket } = sockets[0] ?? assert.fail("no socket");
  assert.equal(link.stop(), false);
  assert.ok(socket.destroyed);
  await turns();
  mock.timers.tick(LONG_MS);
  await turns();
  assert.deepEqual([socket.connects, socket.got, logged, reports, sockets.length], [0, [], [], [], 1]);
});

test("an answer of the module that is no JSON or of another shape fails the link, which the relay logs", async () => {
  for (const [given, message] of [
    ["not JSON", /^SyntaxError: /],
    ["{}", /^Error: the pipe module gave an answer of another shape$/],
  ] as const) {
    const { link, runs, sockets, logged } = wired(given);
    // Not from start(), but on the next turn.
    assert.equal(logged.length, 0);
    await turn();
    assert.deepEqual(logged.map(({ event }) => event), ["core.linkFailed"]);
    const fields = logged[0]?.fields as { message: string; location: string };
    assert.match(fields.message, message);
    assert.match(fields.location, /^pipeOpen\.ts:\d+:\d+$/);
    // The module is not asked again.
    assert.equal(await pause({ runs }), LONG_MS);
    assert.deepEqual([runs.length, sockets.length, link.stop(), logged.length], [1, 0, false, 1]);
  }
});

test("held messages of which the first breaks the link end as not sent, and core.linkFailed follows", async () => {
  const { link, sockets, logged, replies, reports, page, hello } = wired(opened());
  // While the pipe opens a page sends three messages; the params of the first break the connection's encoder.
  const breaking = {
    get key(): string {
      throw new Error("a getter that breaks");
    },
  };
  page({ kind: "request", id: 1, method: "settings.get", params: breaking });
  page({ kind: "notification", method: "preview.stop", params: { ownerToken: "t" } });
  page({ kind: "request", id: 2, method: "settings.get", params: { key: "k" } });
  const { socket } = sockets[0] ?? assert.fail("no socket");
  await turns();
  assert.deepEqual(socket.got.map(({ method }) => method), [SESSION_HELLO]);
  // Core answers the hello, and the relay sends what waited.
  assert.doesNotThrow(() => socket.emit("data", answer(hello)));
  // The messages wait for the news of the end, which comes on the next turn.
  assert.deepEqual([replies.length, logged.map(({ event }) => event), reports.length], [0, ["core.connected"], 1]);
  await turn();
  const error = errorObject("IPC_PEER_GONE", { component: "core" }, "not sent: the shell's link to core failed");
  assert.deepEqual(replies, [1, 2].map((id) => ({ kind: "error", id, error: rpcError(1, error) })));
  assert.deepEqual(logged.map(({ event }) => event), ["core.connected", "core.linkFailed", "page.messageDropped"]);
  assert.deepEqual(logged[2]?.fields, { view: "main:1", method: "preview.stop", error });
  const { message, location } = logged[1]?.fields as { message: string; location: string };
  assert.equal(message, "Error: a getter that breaks");
  assert.match(location, /^pipeOpen\.test\.ts:\d+:\d+$/);
  // Nothing went out but the hello, the socket is closed, and its counts were reported at the fault.
  assert.deepEqual([socket.got.length, socket.destroyed, link.stop(), reports.length], [1, true, false, 1]);
});

test("an answer of another shape is a fault of ours, and so is one that is no JSON", () => {
  let made = 0;
  const makeSocket = () => {
    made += 1;
    return new Socket();
  };
  const shapes = ["{}", "[]", opened(-1), opened(1.5), JSON.stringify({ fd: 3 }), JSON.stringify({ error: "no" })];
  for (const answer of shapes) {
    assert.throws(() => pipeOpen(answer, makeSocket), { message: "the pipe module gave an answer of another shape" });
  }
  assert.throws(() => pipeOpen("not JSON", makeSocket), SyntaxError);
  assert.equal(made, 0);
  // What the socket maker throws goes through as well.
  assert.throws(
    () =>
      pipeOpen(opened(), () => {
        throw new Error("no socket");
      }),
    { message: "no socket" },
  );
});
