// SPDX-License-Identifier: GPL-3.0-or-later
// The relay of the clock records on streams in memory. Timers and performance.now() go on only when a test says so.
import assert from "node:assert/strict";
import { Duplex } from "node:stream";
import test, { afterEach, beforeEach, mock } from "node:test";
import { CLOCK_CONTENT_TYPE } from "../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject } from "../../../ui/src/generated/protocol/types.ts";
import { numbered } from "../../../ui/tests/bridge/records.ts";
import { ClockRelay } from "../src/plain/clockRelay.ts";
import { errorObject } from "../src/plain/errors.ts";
import { encodeFrame } from "../src/plain/framing.ts";

const REPEAT_MS = 50;
const REFUSED_MS = 5000;
const LONG_MS = 15_000;
const DATE = 1_700_000_000_000;
const SERVER_PID = 7;
const MISSING = errorObject("IPC_CONNECTION_FAILED", { component: "audio", os_error: 2 }, "CreateFileW: Win32 2");
const DENIED = errorObject("IPC_CONNECTION_FAILED", { component: "audio", os_error: 5 }, "CreateFileW: Win32 5");
const NO_RECORD = errorObject("IPC_PEER_GONE", { component: "audio" }, "the pipe ended without a clock record");

beforeEach(() => {
  mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"], now: DATE });
  const date = Date.now.bind(Date);
  mock.method(performance, "now", () => date() - DATE);
});
afterEach(() => {
  mock.timers.reset();
  mock.restoreAll();
});

/** The shell's end of a pipe in memory. Audio ends its own with push(null), as the end of the process does. */
class Pipe extends Duplex {
  override _read(): void {}
  override _write(): void {
    assert.fail("audio drops a client that writes");
  }
}

/** The frame in which audio sends the record of this number. */
const frame = (sequence: number, contentType: string = CLOCK_CONTENT_TYPE) =>
  Buffer.concat([
    Buffer.from(`Content-Length: 128\r\nContent-Type: ${contentType}\r\n\r\n`),
    new Uint8Array(numbered(sequence).buffer),
  ]);

/** A relay that was started, and what it does. An attempt meets a pipe, or this error while there is one. */
function started(error?: ErrorObject) {
  const state = { error };
  const pipes: Pipe[] = [];
  const attempts: number[] = [];
  const sent: ArrayBuffer[] = [];
  const logged: [string, object][] = [];
  const relay = new ClockRelay(
    () => {
      attempts.push(performance.now());
      if (state.error !== undefined) return { error: state.error };
      const stream = new Pipe();
      pipes.push(stream);
      return { stream, serverPid: SERVER_PID };
    },
    (record) => void sent.push(record),
    (event, fields) => void logged.push([event, fields]),
  );
  relay.start();
  const pipe = () => pipes.at(-1) ?? assert.fail("no pipe was opened");
  return {
    relay,
    state,
    pipe,
    pipes,
    attempts,
    sent,
    /** The numbers of the records sent since the last call. */
    numbers: () => sent.splice(0).map((record) => new DataView(record).getUint32(84, true)),
    /** The lines since the last call. */
    lines: () => logged.splice(0),
    async push(...chunks: (Buffer | null)[]) {
      for (const chunk of chunks) pipe().push(chunk);
      await turns();
    },
  };
}

async function turns(): Promise<void> {
  for (let i = 0; i < 5; i++) await new Promise((resolve) => void setImmediate(resolve));
}
/** Lets time pass in steps, so that a timer which another one sets counts from its own time. */
function pass(ms: number): void {
  for (let i = 0; i < ms; i++) mock.timers.tick(1);
}

test("each record is sent at once, as an ArrayBuffer with the 128 bytes and nothing more", async () => {
  const { relay, push, sent, numbers } = started();
  // Both records come in one chunk, so Node's buffer is larger than each of them.
  await push(Buffer.concat([frame(1), frame(2)]));
  for (const [index, record] of sent.entries()) {
    assert.ok(record instanceof ArrayBuffer);
    assert.deepEqual(new Uint8Array(record), new Uint8Array(numbered(index + 1).buffer));
  }
  assert.deepEqual(numbers(), [1, 2]);
  await push(frame(3).subarray(0, 100));
  assert.deepEqual(numbers(), [], "not before the record is whole");
  await push(frame(3).subarray(100));
  assert.deepEqual(numbers(), [3]);
  relay.stop();
});

test("the newest record comes again 20 times a second, and no longer when audio is gone or the relay stopped", async () => {
  const { relay, push, numbers, lines } = started();
  mock.timers.tick(1000);
  assert.deepEqual(numbers(), [], "nothing to repeat yet");
  await push(frame(1));
  assert.deepEqual(numbers(), [1]);
  mock.timers.tick(1000);
  assert.deepEqual(numbers(), Array(1000 / REPEAT_MS).fill(1));
  await push(frame(2));
  mock.timers.tick(REPEAT_MS);
  assert.deepEqual(numbers(), [2, 2], "only the newest");
  await push(null);
  // Shorter than the pause before the next attempt.
  mock.timers.tick(99);
  assert.deepEqual(numbers(), [], "a page sees that audio is gone");
  mock.timers.tick(1);
  await push(frame(3));
  assert.deepEqual(numbers(), [3]);
  assert.deepEqual(lines().map(([event]) => event), ["clock.connected", "clock.lost", "clock.connected"]);
  relay.stop();
  mock.timers.tick(LONG_MS);
  await turns();
  assert.deepEqual([numbers(), lines()], [[], []]);
});

test("a connection counts from its first good record on, and what went wrong before it is told once", async () => {
  const { relay, push, lines, numbers } = started();
  await turns();
  assert.deepEqual(lines(), [], "an open pipe is not a clock yet");
  const broken = frame(1);
  broken[broken.length - 20] = 0xff;
  await push(broken, broken, encodeFrame("{}"), encodeFrame("x".repeat(129)));
  const sizes = { size_bytes: 129, limit_bytes: 128 };
  const causes = [
    errorObject("IPC_FRAME_MALFORMED", { component: "audio" }, "invalid clock snapshot: Crc"),
    errorObject("IPC_MESSAGE_TOO_LARGE", sizes, "message exceeds configured maximum"),
  ];
  assert.deepEqual(lines(), causes.map((cause) => ["clock.unreachable", { cause }]), "each code once");
  assert.deepEqual(numbers(), [], "no page gets a broken record");
  await push(frame(1), broken, frame(2));
  assert.deepEqual(lines(), [["clock.connected", { attempts: 1, serverPid: SERVER_PID }]]);
  assert.deepEqual(numbers(), [1, 2]);
  await push(null);
  assert.deepEqual(lines(), [["clock.lost", { records: 2, frameErrors: 5 }]]);
  relay.stop();
});

test("each cause has one line until a record came, and the next one counts the attempts", async () => {
  const { relay, state, push, attempts, lines } = started(MISSING);
  pass(LONG_MS);
  assert.deepEqual(lines(), [["clock.unreachable", { cause: MISSING }]]);
  // 100, 250 and 500 ms, and a second from then on.
  assert.deepEqual(attempts.slice(0, 6), [0, 100, 350, 850, 1850, 2850]);
  state.error = DENIED;
  pass(1000);
  assert.deepEqual(lines(), [["clock.unreachable", { cause: DENIED }]], "another number is another cause");
  delete state.error;
  pass(REFUSED_MS);
  const count = attempts.length;
  await push(null);
  assert.deepEqual(lines(), [["clock.unreachable", { cause: NO_RECORD }]]);
  pass(1000);
  await push(frame(1));
  assert.deepEqual(lines(), [["clock.connected", { attempts: count + 1, serverPid: SERVER_PID }]]);
  // Audio goes away and stays away.
  state.error = MISSING;
  await push(null);
  pass(LONG_MS);
  assert.deepEqual(lines(), [
    ["clock.lost", { records: 1, frameErrors: 0 }],
    ["clock.unreachable", { cause: MISSING }],
  ]);
  relay.stop();
});

test("the pauses start over after a connection that stayed up, and a refusal waits longer", async () => {
  const { relay, state, push, attempts, pipes } = started();
  /** Lets time pass until the next attempt, and tells how long that took. */
  const pause = () => {
    const [before, count] = [performance.now(), attempts.length];
    while (attempts.length === count && performance.now() < before + LONG_MS) mock.timers.tick(1);
    return performance.now() - before;
  };
  const pauses: number[] = [];
  for (const up of [0, 0, 4999, 5000]) {
    await push(frame(1));
    mock.timers.tick(up);
    await push(null);
    pauses.push(pause());
  }
  assert.deepEqual(pauses, [100, 250, 500, 100]);
  state.error = DENIED;
  await push(null);
  pause();
  assert.equal(pause(), REFUSED_MS);
  delete state.error;
  pause();
  // Nothing that follows on such a stream can be read, and the next one of this audio is no better.
  await push(Buffer.from("Content-Length: bad\r\n\r\n"));
  assert.ok(pipes.at(-1)?.destroyed);
  assert.equal(pause(), REFUSED_MS);
  relay.stop();
});

test("a read error is told by its code only, and a stop leaves no pipe open", async () => {
  const { relay, pipe, lines, attempts } = started();
  const failure = Object.assign(new Error("read EPIPE \\\\.\\pipe\\name"), { code: "EPIPE" });
  pipe().destroy(failure);
  await turns();
  const cause = errorObject("IPC_PEER_GONE", { component: "audio" }, "stream read failed: EPIPE");
  assert.deepEqual(lines(), [["clock.unreachable", { cause }]]);
  mock.timers.tick(100);
  assert.equal(attempts.length, 2);
  relay.stop();
  assert.ok(pipe().destroyed);
  await turns();
  mock.timers.tick(LONG_MS);
  assert.deepEqual([lines(), attempts.length], [[], 2]);
});
