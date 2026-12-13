// SPDX-License-Identifier: GPL-3.0-or-later
// Shell A's message port against a simulated shell that fails requests before or after it has handled them.
import assert from "node:assert/strict";
import { test } from "node:test";
import { createShellBridge } from "../../src/bridge/shellBridge.ts";
import { ClockRecordReader } from "../../src/bridge/clockReader.ts";
import { RETRY_DELAYS_MS, WebView2Port } from "../../src/bridge/webView2Port.ts";
import type { WebMessages } from "../../src/bridge/webView2Port.ts";
import type { ErrorObject } from "../../src/generated/protocol/types.ts";

/** What happens to one request: it fails before the shell sees it, or after the shell has handled it. */
type Fate = "ok" | "lostBefore" | "lostAfter" | "refused";

/** Handles batches by the rule the port relies on: a batch number that was handled before is only acknowledged. */
function shell(fate: (request: number) => Fate) {
  const state = {
    handled: [] as string[],
    batches: [] as string[],
    requests: 0,
    underWay: 0,
    mostUnderWay: 0,
    waits: [] as number[],
    listener: (() => {}) as Parameters<WebMessages["addEventListener"]>[1],
  };
  const last = new Map<string, number>();
  const answer = async (url: unknown, init?: RequestInit): Promise<Response> => {
    const request = ++state.requests;
    state.mostUnderWay = Math.max(state.mostUnderWay, ++state.underWay);
    await new Promise((resolve) => setImmediate(resolve));
    state.underWay--;
    assert.equal(url, "/.rpc");
    assert.equal(init?.method, "POST");
    const headers = new Headers(init.headers);
    const page = headers.get("x-utai-page")!;
    const batch = Number(headers.get("x-utai-batch"));
    assert.ok(page.length > 0 && Number.isInteger(batch));
    const what = fate(request);
    if (what === "lostBefore") throw new TypeError("Failed to fetch");
    if (what === "refused") return new Response("no", { status: 413 });
    if (batch > (last.get(page) ?? 0)) {
      last.set(page, batch);
      state.batches.push(String(init.body));
      state.handled.push(...String(init.body).split("\n"));
    }
    if (what === "lostAfter") throw new TypeError("Failed to fetch");
    return new Response(null, { status: 204 });
  };
  const port = (pageId?: string) =>
    new WebView2Port({
      messages: { addEventListener: (_type, listener) => void (state.listener = listener) },
      fetch: answer as typeof fetch,
      wait: async (ms) => void state.waits.push(ms),
      ...(pageId === undefined ? {} : { pageId }),
    });
  return { state, port };
}

const numbers = (count: number) => Array.from({ length: count }, (_, index) => `{"n":${index}}`);

test("messages arrive once and in call order, one request at a time", async () => {
  const { state, port } = shell(() => "ok");
  const sender = port();
  const messages = numbers(50);
  await Promise.all(messages.slice(0, 30).map((message) => sender.send(message)));
  await Promise.all(messages.slice(30).map((message) => sender.send(message)));
  assert.deepEqual(state.handled, messages);
  assert.equal(state.mostUnderWay, 1);
  // The first of a burst goes alone, the rest of it together.
  assert.deepEqual(state.batches.map((batch) => batch.split("\n").length), [1, 29, 1, 19]);
});

test("a failed request is repeated without doubling or losing a message, wherever it failed", async () => {
  const kinds: readonly Fate[] = ["ok", "lostBefore", "lostAfter"];
  // Every pattern of fates that leaves a batch one attempt; later requests succeed.
  const failing = RETRY_DELAYS_MS.length;
  for (let pattern = 0; pattern < kinds.length ** failing; pattern++) {
    const fates = Array.from({ length: failing }, (_, digit) => kinds[Math.floor(pattern / kinds.length ** digit) % kinds.length]!);
    const { state, port } = shell((request) => fates[request - 1] ?? "ok");
    const sender = port();
    const messages = numbers(9);
    await Promise.all(messages.slice(0, 4).map((message) => sender.send(message)));
    await Promise.all(messages.slice(4).map((message) => sender.send(message)));
    assert.deepEqual(state.handled, messages, fates.join(" "));
  }
});

test("a batch that fails every time is given up, and the next one still goes", async () => {
  const attempts = RETRY_DELAYS_MS.length + 1;
  const { state, port } = shell((request) => (request <= attempts ? "lostBefore" : "ok"));
  const sender = port();
  const lost = sender.send('{"n":0}');
  const kept = sender.send('{"n":1}');
  await assert.rejects(lost, /Failed to fetch/);
  await kept;
  assert.deepEqual(state.handled, ['{"n":1}']);
  assert.deepEqual(state.waits, [0, 20, 100, 500]);
  assert.equal(state.requests, 6);
});

test("a message that was withdrawn before it left is not sent, and no batch is empty", async () => {
  const { state, port } = shell(() => "ok");
  const sender = port();
  const [first, second, third] = [new AbortController(), new AbortController(), new AbortController()];
  const sends = [
    sender.send('{"n":0}', first.signal),
    sender.send('{"n":1}', second.signal),
    sender.send('{"n":2}', third.signal),
  ];
  // The first one is on its way already, so it cannot be taken back.
  first.abort();
  second.abort(new Error("time limit"));
  await assert.rejects(sends[1]!, /time limit/);
  await Promise.all([sends[0], sends[2]]);
  assert.deepEqual(state.handled, ['{"n":0}', '{"n":2}']);
  assert.equal(state.requests, 2);

  const [alone, withdrawn] = [sender.send('{"n":3}'), sender.send('{"n":4}', AbortSignal.abort(new Error("gone")))];
  await assert.rejects(withdrawn, /gone/);
  await alone;
  await sender.send('{"n":5}');
  assert.deepEqual(state.batches.slice(2), ['{"n":3}', '{"n":5}']);
});

test("a refused batch is not repeated", async () => {
  const { state, port } = shell((request) => (request === 1 ? "refused" : "ok"));
  const sender = port();
  await assert.rejects(sender.send('{"n":0}'), /status 413/);
  await sender.send('{"n":1}');
  assert.equal(state.requests, 2);
  assert.deepEqual(state.handled, ['{"n":1}']);
});

test("each page load counts its batches from the start", async () => {
  const { state, port } = shell(() => "ok");
  await port().send('{"page":1}');
  await port().send('{"page":2}');
  assert.deepEqual(state.handled, ['{"page":1}', '{"page":2}']);
});

test("a batch stays within the message limit unless one message fills it alone", async () => {
  const { state, port } = shell(() => "ok");
  const sender = port();
  const half = "x".repeat(500_000);
  const full = "y".repeat(1_048_576);
  const messages = ["a", half, half, half, full, "b", "c"];
  await Promise.all(messages.map((message) => sender.send(message)));
  assert.deepEqual(state.handled, messages);
  assert.deepEqual(state.batches.map((batch) => batch.split("\n").map(({ length }) => length)), [[1], [500_000, 500_000], [500_000], [1_048_576], [1, 1]]);
});

test("a first measurement of the clock that fails is reported once", async () => {
  const gone: ErrorObject = { code: "IPC_PEER_GONE", params: { component: "core" }, englishDetail: "not sent" };
  const cases: [(id: number) => object, (report: ErrorObject) => void][] = [
    [
      (id) => ({ jsonrpc: "2.0", id, error: { code: 1, message: "gone", data: gone } }),
      (report) => assert.deepEqual(report, gone),
    ],
    [
      (id) => ({ jsonrpc: "2.0", id, result: { qpc: 1, qpcFrequency: 0 } }),
      (report) => {
        assert.equal(report.code, "IPC_FRAME_MALFORMED");
        assert.match(report.englishDetail, /invalid QPC frequency 0/);
      },
    ],
  ];
  for (const [answer, check] of cases) {
    let deliver: (message: string) => void = () => assert.fail("nobody listens");
    let asked = 0;
    const reports: ErrorObject[] = [];
    const port = {
      receive: (listener: (message: string) => void) => {
        deliver = listener;
      },
      send: async (message: string) => {
        const { id } = JSON.parse(message) as { id: number };
        asked++;
        queueMicrotask(() => deliver(JSON.stringify(answer(id))));
      },
    };
    createShellBridge({ windowId: "main", port, clock: new ClockRecordReader(), report: (error) => reports.push(error) });
    for (let turn = 0; reports.length === 0; turn++) {
      assert.ok(turn < 100, "no report");
      await new Promise((resolve) => setImmediate(resolve));
    }
    assert.equal(asked, 8);
    assert.equal(reports.length, 1);
    check(reports[0]!);
  }
});

test("the bridge sends its typed calls through the port and takes the shell's messages", async () => {
  const { state, port } = shell(() => "ok");
  const reports: ErrorObject[] = [];
  const bridge = createShellBridge({ windowId: "main", port: port(), clock: new ClockRecordReader(), report: (error) => reports.push(error) });
  // The bridge measures the clock at once by itself, so that the shell knows the page.
  for (let answered = 0, turn = 0; answered < 8; turn++) {
    assert.ok(turn < 100, `the bridge sent ${answered} requests of its own`);
    await new Promise((resolve) => setImmediate(resolve));
    for (; answered < state.handled.length; answered++) {
      const { id, method } = JSON.parse(state.handled[answered]!) as { id: number; method: string };
      assert.equal(method, "shell.qpcSync");
      state.listener({ data: JSON.stringify({ jsonrpc: "2.0", id, result: { qpc: 5_000_000, qpcFrequency: 10_000_000 } }) });
    }
  }
  // toQpc throws until the mapping is measured.
  const synchronised = () => Number.isFinite((() => { try { return bridge.qpc.toQpc(0); } catch { return Number.NaN; } })());
  for (let turn = 0; !synchronised(); turn++) {
    assert.ok(turn < 100, "the bridge's measurement did not end");
    await new Promise((resolve) => setImmediate(resolve));
  }
  assert.equal(state.handled.length, 8);

  const changes: number[] = [];
  bridge.onNotification("doc.changed", ({ revision }) => changes.push(revision));
  state.listener({ data: '{"jsonrpc":"2.0","method":"doc.changed","params":{"revision":5}}' });
  state.listener({ data: { jsonrpc: "2.0", method: "doc.changed", params: { revision: 6 } } });
  assert.deepEqual(changes, [5]);

  const opened = bridge.windows.open({ kind: "mixer", params: {} });
  bridge.audition.stop({ ownerToken: "o", voiceId: "v" });
  for (let turn = 0; state.handled.length < 10; turn++) {
    assert.ok(turn < 100, `the bridge sent ${state.handled.length - 8} of its two calls`);
    await new Promise((resolve) => setImmediate(resolve));
  }
  const [open, stop] = state.handled.slice(8).map((message) => JSON.parse(message) as { id?: number; method: string; params: unknown });
  assert.deepEqual([open!.method, open!.params], ["shell.openWindow", { kind: "mixer", params: {} }]);
  assert.deepEqual(stop, { jsonrpc: "2.0", method: "audition.stop", params: { ownerToken: "o", voiceId: "v" } });
  state.listener({ data: JSON.stringify({ jsonrpc: "2.0", id: open!.id, result: { windowId: "w2", ownerToken: "t" } }) });
  assert.deepEqual(await opened, { windowId: "w2", ownerToken: "t" });
  assert.equal(bridge.windowId, "main");
  assert.equal(bridge.diag, undefined);
  assert.deepEqual(reports, []);
});
