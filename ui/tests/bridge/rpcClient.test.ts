// SPDX-License-Identifier: GPL-3.0-or-later
// The window's JSON-RPC client against a scripted shell. Messages are written out by hand, not with the client's code.
import assert from "node:assert/strict";
import { mock, test } from "node:test";
import { RpcClient, ShellError } from "../../src/bridge/rpcClient.ts";
import type { ShellPort } from "../../src/bridge/rpcClient.ts";
import type { ParamsOf } from "../../src/generated/protocol/methods.ts";
import type { ErrorObject, JsonValue } from "../../src/generated/protocol/types.ts";

const LIMIT = 1_048_576;

/** A short time limit by default, so that requests left open on purpose do not keep the test process alive. */
function setup(options: { send?: ShellPort["send"]; usualLimit?: boolean } = {}) {
  const sent: string[] = [];
  const reports: ErrorObject[] = [];
  let deliver: (message: string) => void = () => assert.fail("no receiver");
  const port: ShellPort = {
    send: options.send ?? (async (message) => void sent.push(message)),
    receive: (cb) => (deliver = cb),
  };
  const client = new RpcClient(port, {
    report: (error) => reports.push(error),
    firstId: 7,
    ...(options.usualLimit === true ? {} : { timeoutMs: 1000 }),
  });
  return { client, sent, reports, deliver: (message: unknown) => deliver(typeof message === "string" ? message : JSON.stringify(message)) };
}

/** The coded error that a request ended with. */
const failure = async (request: Promise<unknown>): Promise<ErrorObject> => {
  const error = await request.then(() => assert.fail("the request succeeded"), (reason: unknown) => reason);
  assert.ok(error instanceof ShellError, String(error));
  return error.error;
};
const settled = () => new Promise((resolve) => setImmediate(resolve));

test("a request carries its id, method and params, and the answer with that id ends it", async () => {
  const { client, sent, deliver, reports } = setup();
  const first = client.request("doc.apply", { clientSeq: 1, command: { op: "x", fields: {} } });
  const second = client.request("shell.qpcSync", {});
  const third = client.request("shell.qpcSync", {});
  assert.deepEqual(sent.map((message) => JSON.parse(message) as unknown), [
    { jsonrpc: "2.0", id: 7, method: "doc.apply", params: { clientSeq: 1, command: { op: "x", fields: {} } } },
    { jsonrpc: "2.0", id: 8, method: "shell.qpcSync", params: {} },
    { jsonrpc: "2.0", id: 9, method: "shell.qpcSync", params: {} },
  ]);
  deliver({ jsonrpc: "2.0", id: 9, result: { qpc: 2, qpcFrequency: 10 } });
  deliver({ jsonrpc: "2.0", id: 8, result: { qpc: 1, qpcFrequency: 10, later: "ignored" } });
  deliver({ jsonrpc: "2.0", id: 7, result: { revision: 1, committed: true } });
  assert.deepEqual(await second, { qpc: 1, qpcFrequency: 10 });
  assert.deepEqual(await third, { qpc: 2, qpcFrequency: 10 });
  assert.deepEqual(await first, { revision: 1, committed: true });
  assert.deepEqual(reports, []);
});

test("ids start at a random safe integer, so a reloaded page does not reuse them", () => {
  const starts = Array.from({ length: 50 }, () => {
    const sent: string[] = [];
    const client = new RpcClient({ send: async (m) => void sent.push(m), receive: () => {} }, { report: () => {}, timeoutMs: 1 });
    client.request("shell.qpcSync", {}).catch(() => {});
    return JSON.parse(sent[0]!).id as number;
  });
  assert.ok(starts.every((id) => Number.isSafeInteger(id + 2 ** 30) && id >= 0));
  assert.equal(new Set(starts).size, 50);
  assert.ok(Math.max(...starts) > 2 ** 45, "the range is wide");
});

test("an error answer rejects with its error object", async () => {
  const { client, deliver, reports } = setup();
  const data = { code: "STORAGE_CORRUPT", params: { path: "a" }, englishDetail: "bad file" };
  const request = client.request("doc.getSnapshot", {});
  deliver({ jsonrpc: "2.0", id: 7, error: { code: 1, message: "bad file", data } });
  assert.deepEqual(await failure(request), data);
  assert.deepEqual(reports, []);
});

test("a request without an answer ends at its time limit, and a late answer is ignored", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const { client, deliver, reports } = setup({ usualLimit: true });
    const ended: string[] = [];
    const usual = client.request("doc.getSnapshot", {});
    const short = client.request("shell.qpcSync", {}, { timeoutMs: 50 });
    usual.catch(() => ended.push("usual"));
    short.catch(() => ended.push("short"));
    mock.timers.tick(49);
    await settled();
    assert.deepEqual(ended, []);
    mock.timers.tick(1);
    await settled();
    assert.deepEqual(ended, ["short"]);
    assert.deepEqual(await failure(short), {
      code: "IPC_TIMEOUT",
      params: { component: "shell", timeout_ms: 50 },
      englishDetail: "no answer to shell.qpcSync within 50 ms",
    });
    mock.timers.tick(9949);
    await settled();
    assert.deepEqual(ended, ["short"]);
    mock.timers.tick(1);
    await settled();
    assert.deepEqual(ended, ["short", "usual"]);
    assert.equal((await failure(usual)).code, "IPC_TIMEOUT");
    deliver({ jsonrpc: "2.0", id: 8, result: { qpc: 1, qpcFrequency: 1 } });
    deliver({ jsonrpc: "2.0", id: 7, result: "malformed, but nobody waits for it" });
    assert.deepEqual(reports, []);
  } finally {
    mock.timers.reset();
  }
});

test("every request has a time limit that the timer can keep", async () => {
  const { client, sent } = setup();
  for (const timeoutMs of [0, -1, Number.NaN, Number.POSITIVE_INFINITY, 2 ** 31]) {
    await assert.rejects(client.request("shell.qpcSync", {}, { timeoutMs }), RangeError, String(timeoutMs));
  }
  assert.deepEqual(sent, []);
});

test("a settled request leaves no timer behind", async () => {
  const clear = mock.method(globalThis, "clearTimeout");
  try {
    const { client, deliver } = setup();
    const request = client.request("shell.qpcSync", {});
    deliver({ jsonrpc: "2.0", id: 7, result: { qpc: 1, qpcFrequency: 1 } });
    await request;
    assert.equal(clear.mock.callCount(), 1);
  } finally {
    clear.mock.restore();
  }
});

test("params outside the contract and messages above the limit are not sent", async () => {
  const { client, sent } = setup();
  const bad = await failure(client.request("doc.getRange", { trackId: "t", kind: "notes", tickStart: 0, tickEnd: 2 ** 53 }));
  assert.equal(bad.code, "IPC_FRAME_MALFORMED");
  assert.deepEqual(bad.params, { component: "ui" });
  assert.match(bad.englishDetail, /^doc\.getRange: integer outside/);

  // Three bytes per character: the limit counts UTF-8 bytes, not characters.
  const open = (length: number) => client.request("shell.openWindow", { kind: "k", params: { text: "\u3042".repeat(length) } });
  const overhead = JSON.stringify({ jsonrpc: "2.0", id: 7, method: "shell.openWindow", params: { kind: "k", params: { text: "" } } }).length;
  const fits = Math.floor((LIMIT - overhead) / 3);
  open(fits).catch(() => {});
  assert.equal(sent.length, 1);
  assert.ok(Buffer.byteLength(sent[0]!) <= LIMIT && Buffer.byteLength(sent[0]!) > LIMIT - 3);
  const large = await failure(open(fits + 1));
  assert.equal(large.code, "IPC_MESSAGE_TOO_LARGE");
  assert.equal(large.params.limit_bytes, LIMIT);
  assert.equal(large.params.size_bytes, overhead + 3 * (fits + 1));
  assert.equal(sent.length, 1);
});

test("a message that the port could not deliver ends its request at once", async () => {
  const { client, reports } = setup({ send: () => Promise.reject(new Error("port broken")) });
  const error = await failure(client.request("doc.getSnapshot", {}));
  assert.equal(error.code, "IPC_PEER_GONE");
  assert.match(error.englishDetail, /doc\.getSnapshot .*port broken/);
  assert.deepEqual(reports, []);
  client.notify("audition.stop", { ownerToken: "o", voiceId: "v" });
  await settled();
  assert.deepEqual(reports.map(({ code }) => code), ["IPC_PEER_GONE"]);
});

test("a request that reached its time limit is withdrawn from the port, an answered one is not", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const signals: AbortSignal[] = [];
    const { client, deliver } = setup({ send: async (_message, signal) => void signals.push(signal!) });
    const late = client.request("shell.qpcSync", {}, { timeoutMs: 50 });
    const answered = client.request("shell.qpcSync", {}, { timeoutMs: 50 });
    deliver({ jsonrpc: "2.0", id: 8, result: { qpc: 1, qpcFrequency: 10 } });
    await answered;
    mock.timers.tick(49);
    assert.deepEqual(signals.map(({ aborted }) => aborted), [false, false]);
    mock.timers.tick(1);
    assert.equal((await failure(late)).code, "IPC_TIMEOUT");
    assert.deepEqual(signals.map(({ aborted }) => aborted), [true, false]);
  } finally {
    mock.timers.reset();
  }
});

test("a value that is nested too deeply for the shell's decoder is not sent", async () => {
  const nested = (containers: number): JsonValue => (containers === 0 ? 1 : containers % 2 === 0 ? [nested(containers - 1)] : { k: nested(containers - 1) });
  const { client, sent } = setup();
  client.request("settings.set", { key: "k", value: nested(100) }).catch(() => {});
  client.request("settings.set", { key: "k", value: Array.from({ length: 200 }, () => 1) }).catch(() => {});
  assert.equal(sent.length, 2);
  const error = await failure(client.request("settings.set", { key: "k", value: nested(101) }));
  assert.equal(error.code, "IPC_FRAME_MALFORMED");
  assert.match(error.englishDetail, /^settings\.set: .*more than 100 nested containers/);
  assert.equal(sent.length, 2);
});

test("notifications reach every listener of their name with validated params", async () => {
  const { client, deliver, reports } = setup();
  const seen: unknown[] = [];
  const stop = client.onNotification("doc.changed", (params) => seen.push(["a", params]));
  client.onNotification("doc.changed", (params) => seen.push(["b", params]));
  client.onNotification("engine.status", () => seen.push("other"));
  deliver({ jsonrpc: "2.0", method: "doc.changed", params: { revision: 3, refetch: null, newer: 1 } });
  assert.deepEqual(seen, [["a", { revision: 3 }], ["b", { revision: 3 }]]);
  stop();
  deliver({ jsonrpc: "2.0", method: "doc.changed", params: { revision: 4 } });
  assert.deepEqual(seen.slice(2), [["b", { revision: 4 }]]);
  deliver({ jsonrpc: "2.0", method: "doc.changed", params: { revision: -1 } });
  assert.equal(seen.length, 3);
  assert.deepEqual(reports.map(({ code }) => code), ["IPC_FRAME_MALFORMED"]);
});

test("a listener that throws keeps no other listener from the message, and its error surfaces", async () => {
  const { client, deliver } = setup();
  const seen: number[] = [];
  const uncaught: unknown[] = [];
  const catchIt = (error: unknown) => uncaught.push(error);
  const usual = process.listeners("uncaughtException");
  process.removeAllListeners("uncaughtException");
  process.on("uncaughtException", catchIt);
  try {
    client.onNotification("doc.changed", () => {
      throw new Error("listener bug");
    });
    client.onNotification("doc.changed", ({ revision }) => seen.push(revision));
    deliver({ jsonrpc: "2.0", method: "doc.changed", params: { revision: 1 } });
    assert.deepEqual(seen, [1]);
    await settled();
    assert.deepEqual(uncaught.map(String), ["Error: listener bug"]);
  } finally {
    process.removeListener("uncaughtException", catchIt);
    for (const listener of usual) process.on("uncaughtException", listener);
  }
});

test("an unknown notification is reported once per name, an unknown request is answered", async () => {
  const { client, deliver, reports, sent } = setup();
  client.onNotification("doc.changed", () => assert.fail("not for this listener"));
  for (const method of ["new.thing", "new.thing", "other.thing", "toString", "doc.apply"]) deliver({ jsonrpc: "2.0", method, params: {} });
  assert.deepEqual(reports.map(({ englishDetail }) => englishDetail), [
    "unknown notification new.thing",
    "unknown notification other.thing",
    "unknown notification toString",
    "unknown notification doc.apply",
  ]);
  deliver({ jsonrpc: "2.0", id: "s1", method: "doc.getSnapshot", params: {} });
  const answer = JSON.parse(sent[0]!) as { id: string; error: { code: number; message: string; data: ErrorObject } };
  assert.equal(answer.id, "s1");
  assert.equal(answer.error.code, -32601);
  assert.equal(answer.error.data.code, "IPC_METHOD_NOT_FOUND");
  assert.deepEqual(answer.error.data.params, { component: "ui", method: "doc.getSnapshot" });
  assert.equal(answer.error.message, answer.error.data.englishDetail);
});

test("a malformed answer ends its request at once; messages that fit nothing are reported", async () => {
  for (const body of [
    { id: 7, result: { qpc: "1", qpcFrequency: 1 } },
    { id: 7 },
    { id: 7, result: { qpc: 1, qpcFrequency: 1 }, error: null },
    { id: 7, error: { code: 1, message: "no data" } },
    { id: 7, error: "text" },
  ]) {
    const { client, deliver, reports } = setup();
    const request = client.request("shell.qpcSync", {});
    deliver({ jsonrpc: "2.0", ...body });
    assert.equal((await failure(request)).code, "IPC_FRAME_MALFORMED", JSON.stringify(body));
    assert.equal(reports.length, 1);
  }
  const { client, deliver, reports } = setup();
  let ended = false;
  client.request("shell.qpcSync", {}).then(() => (ended = true), () => (ended = true));
  const good = { qpc: 1, qpcFrequency: 1 };
  const misfits = ["{", "[]", "null", { id: 7, result: good }, { jsonrpc: "1.0", id: 7, result: good }];
  const answers = [6, 8, "7", null, 7.5].map((id) => ({ jsonrpc: "2.0", id, result: good }));
  for (const message of [...misfits, ...answers]) deliver(message);
  assert.deepEqual(new Set(reports.map(({ code }) => code)), new Set(["IPC_FRAME_MALFORMED"]));
  assert.equal(reports.length, misfits.length + answers.length);
  deliver(`{"jsonrpc":"2.0","id":7,"result":{"qpc":1,"qpcFrequency":1,"pad":"${"x".repeat(LIMIT)}"}}`);
  assert.equal(reports.at(-1)!.code, "IPC_MESSAGE_TOO_LARGE");
  await settled();
  assert.equal(ended, false);
});

test("an unpaired surrogate is refused wherever text goes, a pair is not", async () => {
  const { client, sent, reports, deliver } = setup();
  const half = "a\ud83c";
  const apply = (command: ParamsOf<"doc.apply">["command"]) => client.request("doc.apply", { clientSeq: 1, command });
  for (const request of [
    client.request("settings.get", { key: half }),
    apply({ op: half, fields: {} }),
    apply({ op: "x", fields: { [half]: 1 } }),
    apply({ op: "x", fields: { list: [{ deep: "\udfb5\ud83c" }] } }),
    apply({ op: "x", fields: { list: [{ [half]: null }] } }),
  ]) {
    const error = await failure(request);
    assert.equal(error.code, "IPC_FRAME_MALFORMED");
    assert.match(error.englishDetail, /: unpaired surrogate in a string$/);
  }
  assert.deepEqual(sent, []);
  client.request("settings.get", { key: "\ud83c\udfb5" }).catch(() => {});
  assert.deepEqual(JSON.parse(sent[0]!).params, { key: "\ud83c\udfb5" });
  client.onNotification("preview.stop", () => assert.fail("delivered"));
  deliver('{"jsonrpc":"2.0","method":"preview.stop","params":{"ownerToken":"\\ud83c"}}');
  assert.deepEqual(reports.map(({ englishDetail }) => englishDetail), ["preview.stop: unpaired surrogate in a string"]);
});

test("an error that the shell reports about our messages is passed on", () => {
  const { deliver, reports, client } = setup();
  const error = { code: "IPC_MESSAGE_TOO_LARGE", params: {}, englishDetail: "too large" };
  const seen: unknown[] = [];
  client.onNotification("session.protocolError", (params) => seen.push(params));
  deliver({ jsonrpc: "2.0", method: "session.protocolError", params: { error } });
  assert.deepEqual(reports, [error]);
  assert.deepEqual(seen, [{ error }]);
  // The answer to a message that the shell could not read far enough to find its id.
  const unread = { code: "IPC_FRAME_MALFORMED", params: {}, englishDetail: "invalid JSON" };
  deliver({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "invalid JSON", data: unread } });
  assert.deepEqual(reports.slice(1), [unread]);
  deliver({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "invalid JSON" } });
  assert.match(reports[2]!.englishDetail, /an error without an id/);
});
