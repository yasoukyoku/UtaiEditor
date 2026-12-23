// SPDX-License-Identifier: GPL-3.0-or-later
// The readings and the buttons of the clock test page in both shells, with a page, a web view and a shell made up here.
// The bridge, the reader and the module that holds the shared buffer are those of the product.
import assert from "node:assert/strict";
import path from "node:path";
import { mock, test } from "node:test";
import type { TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import type { ComponentType } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";
import { ClockRecordReader } from "../../src/bridge/clockReader.ts";
import { createShellBridge } from "../../src/bridge/shellBridge.ts";
import { WebView2Clock } from "../../src/bridge/webView2Clock.ts";
import type { SharedBufferEvent, SharedBuffers } from "../../src/bridge/webView2Clock.ts";
import { pattern } from "../../test-pages/clock/pattern.ts";
import { ClockProbe } from "../../test-pages/clock/probe.ts";
import type { Button } from "../../test-pages/clock/probe.ts";
import { Tally } from "../../test-pages/clock/tally.ts";
import { DISTINCT, numbered, write } from "../bridge/records.ts";

type Answer = { result: unknown } | { error: object };
const FREQUENCY = 10_000_000;

/** What a shell answers to a method that it does not know. */
const refusal = (method: string): Answer => ({
  error: {
    code: -32601,
    message: "unknown request method",
    data: { code: "IPC_METHOD_NOT_FOUND", params: { component: "shell", method }, englishDetail: "unknown request method" },
  },
});

/** A record of the pattern of k under a number of the shell's own. */
const copied = (k: number, sequence: number) => write({ ...pattern(k), seqBegin: sequence }).buffer;

/** What shell B sends if it forgets to copy a record into an ArrayBuffer of its own. */
const view = (sequence: number) => new Uint8Array(numbered(sequence).buffer) as unknown as ArrayBuffer;

/** Puts a value in the place of a global one until the test ends. */
function replace(t: TestContext, name: string, value: unknown) {
  const before = Object.getOwnPropertyDescriptor(globalThis, name);
  Object.defineProperty(globalThis, name, { value, configurable: true });
  t.after(() => {
    if (before === undefined) Reflect.deleteProperty(globalThis, name);
    else Object.defineProperty(globalThis, name, before);
  });
}

/** A page in shell A, or in shell B with `b`. `answers` are those of the shell by method. */
async function open(t: TestContext, { b = false, answers = {} }: { b?: boolean; answers?: Record<string, Answer> } = {}) {
  const page = new EventTarget();
  const frames: (() => void)[] = [];
  const records: ((record: ArrayBuffer) => void)[] = [];
  const callbacks: ((sent: { message?: unknown }) => void)[] = [];
  const requests: { method: string; params: unknown }[] = [];
  const document = Object.assign(new EventTarget(), { visibilityState: "visible" });
  // The page never closes its channel, and an open one keeps this process.
  class Channel extends BroadcastChannel {
    constructor(name: string) {
      super(name);
      t.after(() => this.close());
    }
  }
  const faked: Record<string, unknown> = {
    document,
    BroadcastChannel: Channel,
    addEventListener: page.addEventListener.bind(page),
    requestAnimationFrame: (callback: () => void) => frames.push(callback),
    cancelAnimationFrame: (id: number) => void (frames[id - 1] = () => {}),
    utaiShell: b ? { clock: (deliver: (record: ArrayBuffer) => void) => records.push(deliver) } : undefined,
    __TAURI_INTERNALS__: b ? undefined : { transformCallback: (callback: (typeof callbacks)[0]) => callbacks.push(callback) + 6 },
  };
  for (const [name, value] of Object.entries(faked)) replace(t, name, value);

  let toPage: (message: string) => void = () => {};
  const known: Record<string, Answer> = {
    "shell.qpcSync": { result: { qpc: 1_000_000, qpcFrequency: FREQUENCY } },
    ...answers,
  };
  const port = {
    receive: (deliver: typeof toPage) => void (toPage = deliver),
    send: async (message: string) => {
      const { id, method, params } = JSON.parse(message) as { id: number; method: string; params: unknown };
      if (method !== "shell.qpcSync") requests.push({ method, params });
      const answer = known[method] ?? refusal(method);
      queueMicrotask(() => toPage(JSON.stringify({ jsonrpc: "2.0", id, ...answer })));
    },
  };
  let post: (event: SharedBufferEvent) => void = () => {};
  const webview: SharedBuffers = {
    addEventListener: (_type, listener) => void (post = listener),
    releaseBuffer: (buffer) => void structuredClone(buffer, { transfer: [buffer] }),
  };
  const clock = new ClockRecordReader();
  records.push((record) => clock.accept(record));
  const sharedClock = b ? null : new WebView2Clock(webview, clock);
  const reported: string[] = [];
  const report = ({ englishDetail }: { englishDetail: string }) => void reported.push(englishDetail);
  const bridge = createShellBridge({ windowId: "w2", port, clock, report });
  const probe = new ClockProbe({ bridge, kind: "clock", params: { from: "main" }, sharedClock });
  // The page asked for this measurement too, so its result is in the readings when this goes on.
  const mapping = bridge.qpc.resync();
  await Promise.allSettled([mapping]);
  // Only a measurement that the shell refuses is reported.
  t.after(() => assert.equal(reported.length, "error" in known["shell.qpcSync"]! ? 1 : 0, reported.join("; ")));
  return {
    probe,
    /** What the page measured. */
    mapping,
    requests,
    callbacks,
    document,
    bridge,
    pagehide: () => page.dispatchEvent(new Event("pagehide")),
    frame: () => frames.splice(0).forEach((callback) => callback()),
    /** Shell A posts a buffer of this length. Gives what is in it. */
    post(length: number) {
      const bytes = new Uint8Array(length);
      post({ additionalData: { utai: "clock" }, getBuffer: () => bytes.buffer });
      return bytes;
    },
    /** Shell B sends a record to every receiver. */
    send: (record: ArrayBuffer) => records.forEach((deliver) => deliver(record)),
    press: (id: string) => {
      const button = probe.buttons.find(([each]) => each === id);
      assert.ok(button !== undefined, id);
      return probe.press(button, () => {});
    },
    /** All readings by their ids. */
    readings: () =>
      Object.fromEntries([
        ...probe.readings().map(([id, , text]) => [id, text]),
        ...probe.sources().flatMap(([source, , each]) => each.map(([id, , text]) => [`${source}-${id}`, text])),
      ]) as Record<string, string>,
  };
}

/** Those readings of one source that the test names. */
const some = (readings: Record<string, string>, source: string, ...ids: string[]) =>
  Object.fromEntries(ids.map((id) => [id, readings[`${source}-${id}`]]));

test("every button, answer and reading has an id of its own, and every output has a text from the start", async (t) => {
  // UI Automation finds them by these ids and waits for an output that has no text.
  const root = fileURLToPath(new URL("../../test-pages/clock", import.meta.url));
  const server = await createServer({
    root,
    configFile: false,
    appType: "custom",
    logLevel: "error",
    server: { middlewareMode: true, ws: false, watch: null, fs: { strict: false } },
    optimizeDeps: { noDiscovery: true },
  });
  t.after(() => server.close());
  const { ClockPage } = (await server.ssrLoadModule(path.join(root, "ClockPage.tsx"))) as {
    ClockPage: ComponentType<{ probe: ClockProbe | null }>;
  };
  const { probe } = await open(t);
  const drawn = renderToStaticMarkup(createElement(ClockPage, { probe }));
  const buttons = [...drawn.matchAll(/<button id="([^"]+)">[^<]+<\/button>/g)].map(([, id]) => id);
  const outputs = [...drawn.matchAll(/<output id="([^"]+)"[^>]*>[^<]+<\/output>/g)].map(([, id]) => id);
  const readings = ["records", "last", "steps-back", "reads", "retries", "bad-sequence", "bad-checksum", "kept"];
  const all = ["open-window", "map", "channel", "stress-copy", "stress-mapped", "read", "release", "write-byte", "reload"];
  assert.deepEqual(buttons, all);
  assert.deepEqual(outputs, [
    ...buttons.map((id) => `${id}-answer`),
    ...["window", "sync", "visibility", "visibility-changes", "frames", "gone"],
    ...["clock", "mapped", "channel"].flatMap((source) =>
      [...readings, "last-good-age", "values"].map((id) => `${source}-${id}`),
    ),
  ]);
  assert.equal(drawn.match(/ id="/g)?.length, buttons.length + outputs.length);
  assert.match(renderToStaticMarkup(createElement(ClockPage, { probe: null })), /runs in the shell only/);
});

test("shell A: both records of the shared buffer are read, each with its own counts", async (t) => {
  const { post, frame, readings } = await open(t);
  frame();
  assert.equal(readings()["clock-values"], "none");
  const bytes = post(256);
  bytes.set(new Uint8Array(numbered(7).buffer));
  frame();
  const ids = ["records", "last", "steps-back", "reads", "retries", "bad-sequence", "bad-checksum", "kept", "values"];
  const first = {
    records: "1",
    last: "sequence 7, epoch 11",
    "steps-back": "0",
    reads: "1",
    retries: "0",
    "bad-sequence": "0",
    "bad-checksum": "0",
    kept: "0",
    values: "ArrayBuffer 256",
  };
  assert.deepEqual(some(readings(), "clock", ...ids), first);
  const nothing = Object.fromEntries(ids.map((id) => [id, id === "last" || id === "values" ? "none" : "0"]));
  assert.deepEqual(some(readings(), "mapped", ...ids), nothing, "bytes that no writer has written count for nothing");

  bytes.set(new Uint8Array(numbered(40).buffer), 128);
  frame();
  assert.deepEqual(some(readings(), "mapped", ...ids), { ...first, last: "sequence 40, epoch 11" });

  // The shell gives an older record: the window stays with the last one, and the page says what it saw.
  bytes.set(new Uint8Array(numbered(6).buffer));
  // The writer's own record is torn, and then its payload is wrong.
  bytes[128 + 124]! ^= 1;
  frame();
  bytes[128 + 124]! ^= 1;
  bytes[128 + 20]! ^= 1;
  frame();
  assert.deepEqual(some(readings(), "clock", "records", "last", "steps-back", "kept"), {
    records: "1",
    last: "sequence 7, epoch 11",
    "steps-back": "1",
    kept: "2",
  });
  assert.deepEqual(some(readings(), "mapped", ...ids), {
    ...first,
    last: "sequence 40, epoch 11",
    reads: "3",
    retries: "4",
    "bad-sequence": "3",
    "bad-checksum": "3",
    kept: "2",
  });
  assert.match(readings()["clock-last-good-age"] ?? "", /^\d+ ms$/);
});

test("shell A: a buffer without a second record, as an ordinary build posts it", async (t) => {
  const { post, frame, readings, press, probe } = await open(t);
  post(128).set(new Uint8Array(numbered(7).buffer));
  frame();
  assert.deepEqual(some(readings(), "clock", "last", "values"), { last: "sequence 7, epoch 11", values: "ArrayBuffer 128" });
  assert.equal(readings()["mapped-reads"], "0");
  await press("stress-mapped");
  assert.match(probe.answer("stress-mapped"), /^1: failed: RangeError/);
});

test("after a release nothing reads the buffer any more, and its length is 0", async (t) => {
  const { post, frame, readings, press, probe } = await open(t);
  const bytes = post(256);
  bytes.set(new Uint8Array(numbered(7).buffer));
  bytes.set(new Uint8Array(numbered(40).buffer), 128);
  frame();
  const writes = t.mock.method(DataView.prototype, "setUint8");
  await press("write-byte");
  assert.equal(probe.answer("write-byte"), "1: written");
  const written = writes.mock.calls.map((call) => [(call.this as DataView).buffer === bytes.buffer, ...call.arguments]);
  assert.deepEqual(written, [[true, 0, "U".charCodeAt(0)]], "the first byte of a record, which was there already");
  await press("release");
  assert.equal(probe.answer("release"), "1: released 256 bytes");
  // A look into a released buffer throws.
  frame();
  assert.deepEqual(some(readings(), "clock", "last", "values"), { last: "sequence 7, epoch 11", values: "ArrayBuffer 0" });
  assert.deepEqual(some(readings(), "mapped", "last", "values"), { last: "sequence 40, epoch 11", values: "ArrayBuffer 0" });
  for (const id of ["release", "write-byte", "stress-copy", "stress-mapped"]) {
    await press(id);
    assert.match(probe.answer(id), /^[12]: failed: Error: there is no shared buffer$/, id);
  }
});

test("shell B: each message is counted by its type and length", async (t) => {
  const { send, readings } = await open(t, { b: true });
  for (const sequence of [7, 7, 8, 6]) send(numbered(sequence).buffer);
  // A lower number still, but in a record that is not whole: that is no step back.
  const damaged = numbered(5);
  damaged.setUint8(20, damaged.getUint8(20) ^ 1);
  for (const other of [damaged.buffer, new ArrayBuffer(127), view(9)]) send(other);
  assert.deepEqual(some(readings(), "clock", "records", "last", "steps-back", "reads", "bad-checksum", "kept", "values"), {
    records: "2",
    last: "sequence 8, epoch 11",
    "steps-back": "1",
    reads: "7",
    "bad-checksum": "1",
    kept: "4",
    values: "ArrayBuffer 128: 5, ArrayBuffer 127: 1, Uint8Array 128: 1",
  });
  send(write({ ...DISTINCT, epoch: 12, seqBegin: 1 }).buffer);
  assert.deepEqual(some(readings(), "clock", "last", "steps-back"), { last: "sequence 1, epoch 12", "steps-back": "1" });
});

test("a shell that does not know the two diagnostic methods refuses them, and the page shows the code", async (t) => {
  for (const b of [false, true]) {
    const { press, probe, requests } = await open(t, { b });
    assert.equal(probe.answer("map"), "none");
    for (const id of ["map", "channel", "map"]) await press(id);
    assert.equal(probe.answer("map"), "2: failed: IPC_METHOD_NOT_FOUND: unknown request method");
    assert.equal(probe.answer("channel"), "1: failed: IPC_METHOD_NOT_FOUND: unknown request method");
    assert.deepEqual(requests, [
      { method: "diag.clockMapping", params: {} },
      { method: "diag.clockChannel", params: { channel: `__CHANNEL__:${b ? 0 : 7}` } },
      { method: "diag.clockMapping", params: {} },
    ]);
  }
});

test("a shell that knows them: the handle is shown, and the channel is a source of its own", async (t) => {
  const answers = { "diag.clockMapping": { result: { handle: "512", writerPid: 4 } }, "diag.clockChannel": { result: {} } };
  const { press, probe, callbacks, readings } = await open(t, { answers });
  const pressed = press("map");
  assert.equal(probe.answer("map"), "1: waiting");
  await pressed;
  assert.equal(probe.answer("map"), '1: {"handle":"512","writerPid":4}');
  await press("channel");
  assert.equal(probe.answer("channel"), "1: {}");
  // As Tauri calls it: with each message and its place, and once without one at the end.
  const messages = [numbered(7).buffer, numbered(8).buffer, "text", undefined];
  messages.forEach((message, index) => callbacks[0]?.(message === undefined ? {} : ({ message, index } as object)));
  assert.deepEqual(some(readings(), "channel", "records", "last", "reads", "values"), {
    records: "2",
    last: "sequence 8, epoch 11",
    reads: "2",
    values: "ArrayBuffer 128: 2, String 4: 1",
  });
  assert.equal(readings()["clock-records"], "0");
});

test("each new answer is shown at once, and an earlier press does not answer after a later one", async (t) => {
  const { probe } = await open(t);
  const answers: ((text: string) => void)[] = [];
  const button: Button = ["map", "", () => new Promise((resolve) => answers.push(resolve))];
  const shown: string[] = [];
  const presses = [1, 2].map(() => probe.press(button, () => shown.push(probe.answer("map"))));
  answers[1]?.("the second");
  await presses[1];
  answers[0]?.("the first");
  await presses[0];
  assert.deepEqual(shown, ["1: waiting", "2: waiting", "2: the second"]);
  assert.equal(probe.answer("map"), "2: the second");
});

test("reload loads the page again", async (t) => {
  const { press, probe } = await open(t);
  const reload = t.mock.fn();
  replace(t, "location", { reload });
  await press("reload");
  assert.equal(reload.mock.callCount(), 1);
  assert.equal(probe.answer("reload"), "1: asked for");
});

test("a clock mapping that could not be measured is said with its error, and no reading is computed with it", async (t) => {
  const { press, probe, post, readings } = await open(t, { answers: { "shell.qpcSync": refusal("shell.qpcSync") } });
  assert.equal(readings()["sync"], "failed: Error: no QPC synchronisation round trip succeeded");
  post(128).set(new Uint8Array(numbered(7).buffer));
  await press("read");
  assert.equal(probe.answer("read"), "1: failed: Error: the clock mapping is not measured");
});

test("a reading is computed at the press, from the record that is there then", async (t) => {
  const { press, probe, post, bridge, mapping } = await open(t);
  await press("read");
  assert.equal(probe.answer("read"), "1: failed: Error: there is no record");
  const bytes = post(128);
  const before = bridge.qpc.toQpc(performance.now());
  // No frame has read this one yet.
  const anchor = { anchorTimelineFrame: 4800n, anchorQpc: BigInt(before), qpcFrequency: 10_000_000n, rate: 48_000 };
  bytes.set(new Uint8Array(write({ ...DISTINCT, ...anchor, flags: 0 }).buffer));
  await press("read");
  const after = bridge.qpc.toQpc(performance.now());
  const answer = /^2: (.*), counter (\d+), playhead ([\d.]+), roundTripUs (\d+)$/.exec(probe.answer("read"));
  assert.ok(answer !== null, probe.answer("read"));
  const [, record, counter, playhead, roundTripUs] = answer;
  assert.equal(roundTripUs, (await mapping).rttUs.toFixed(0));
  assert.equal(record, `anchorTimelineFrame 4800, anchorQpc ${before}, qpcFrequency 10000000, rate 48000`);
  assert.ok(Number(counter) >= before && Number(counter) <= after, "the counter is that of the press");
  assert.equal(Number(playhead), 4800 + ((Number(counter) - before) / FREQUENCY) * 48_000);
});

test("the stress of shell A compares the copy by its epoch and the mapped record by its number", async (t) => {
  const { press, probe, post } = await open(t);
  const bytes = post(256);
  bytes.set(new Uint8Array(copied(500, 3)));
  bytes.set(new Uint8Array(copied(500, 500)), 128);
  // Each look at the time takes 15 ms of it, and a pause takes none, so the 30 s are over after a few thousand looks.
  let now = 0;
  replace(t, "performance", { now: () => (now += 15) });
  replace(t, "setTimeout", (callback: () => void) => setImmediate(callback));
  await Promise.all([press("stress-copy"), press("stress-mapped")]);
  assert.ok(now >= 30_000 && now < 31_000, `both at the same time take 30 s, not ${now} ms`);
  const good = /^1: attempts ([1-9]\d*), accepted \1, different 1, badSequence 0, badChecksum 0, badOther 0, misfits 0$/;
  assert.match(probe.answer("stress-copy"), good);
  assert.match(probe.answer("stress-mapped"), good);
  // Under a number of the shell's own, the mapped record would not fit.
  bytes.set(new Uint8Array(copied(500, 3)), 128);
  await press("stress-mapped");
  assert.match(probe.answer("stress-mapped"), /^2: attempts ([1-9]\d*), accepted \1, .* misfits \1$/);
});

test("a release ends the stress of shell A, which asks for the buffer again after each pause", async (t) => {
  const { press, probe, post } = await open(t);
  post(256).set(new Uint8Array(copied(500, 3)));
  const pressed = press("stress-copy");
  await press("release");
  await pressed;
  assert.equal(probe.answer("stress-copy"), "1: failed: Error: there is no shared buffer");
});

test("the stress of shell B takes every message of its 30 s and none after", async (t) => {
  mock.timers.enable({ apis: ["setTimeout"] });
  t.after(() => mock.timers.reset());
  const { press, probe, send } = await open(t, { b: true });
  const take = t.mock.method(Tally.prototype, "take");
  send(copied(1, 1));
  const pressed = press("stress-copy");
  for (const k of [2, 2, 3]) send(copied(k, k));
  // A record with a field of the one before it, under a right checksum.
  send(write({ ...pattern(4), anchorTimelineFrame: pattern(3).anchorTimelineFrame }).buffer);
  // Not records at all; the readings count them.
  for (const other of [new ArrayBuffer(127), view(4)]) send(other);
  mock.timers.tick(30_000);
  await pressed;
  send(copied(5, 5));
  assert.equal(take.mock.callCount(), 4);
  assert.equal(
    probe.answer("stress-copy"),
    "1: attempts 4, accepted 4, different 3, badSequence 0, badChecksum 0, badOther 0, misfits 1",
  );
  await press("stress-mapped");
  assert.equal(probe.answer("stress-mapped"), "1: failed: Error: there is no shared buffer");
});

test("what the page says about itself, and what it hears of the others", async (t) => {
  const opened = { result: { windowId: "w3", ownerToken: "t" } };
  const { press, probe, requests, document, frame, readings, pagehide, mapping } = await open(t, {
    answers: { "shell.openWindow": opened },
  });
  await press("open-window");
  assert.equal(probe.answer("open-window"), "1: w3");
  assert.deepEqual(requests, [{ method: "shell.openWindow", params: { kind: "clock", params: { from: "w2" } } }]);
  frame();
  frame();
  document.visibilityState = "hidden";
  document.dispatchEvent(new Event("visibilitychange"));
  const { sync, ...others } = Object.fromEntries(probe.readings().map(([id, , text]) => [id, text]));
  const { offsetQpc, rttUs } = await mapping;
  assert.equal(sync, `offset ${offsetQpc}, round trip ${rttUs.toFixed(0)} us`);
  assert.deepEqual(others, {
    window: 'w2 clock {"from":"main"}',
    visibility: "hidden",
    "visibility-changes": "1",
    frames: "2",
    gone: "none",
  });

  const other = new BroadcastChannel("utai-clock-page");
  const heard = new Promise((resolve) => other.addEventListener("message", ({ data }) => resolve(data), { once: true }));
  pagehide();
  assert.equal(await heard, "w2", "a page that goes away says so");
  other.postMessage("w4");
  while (readings().gone === "none") await new Promise((resolve) => setImmediate(resolve));
  assert.equal(readings().gone, "w4");
});
