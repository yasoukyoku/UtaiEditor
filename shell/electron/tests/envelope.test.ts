// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { decode, encode, Malformed, parse, unknownRequest } from "../src/plain/envelope.ts";
import type { Envelope, Id } from "../src/plain/envelope.ts";

/** The rule that `run` finds broken, or undefined. */
function fault(run: () => unknown): string | undefined {
  try {
    run();
    return undefined;
  } catch (error) {
    assert.ok(error instanceof Malformed, String(error));
    return error.message;
  }
}

const nested = (levels: number) => JSON.parse("[".repeat(levels) + "]".repeat(levels)) as unknown;
const request = (id: Id, method: string, params: unknown): Envelope => ({ kind: "request", id, method, params });
const notification = (method: string, params: unknown): Envelope => ({ kind: "notification", method, params });
const response = (id: Id, result: unknown): Envelope => ({ kind: "response", id, result });
const error = (id: Id | null, code: number, message: string, params: Record<string, never>): Envelope => ({
  kind: "error",
  id,
  error: { code, message, data: { code: "IPC_PEER_GONE", params, englishDetail: "gone" } },
});
const cancel = { taskId: "a" };

test("nesting stops where serde json stops reading", () => {
  for (const levels of [126, 127, 128]) {
    // The message itself is one of the containers.
    const text = `{"result":${"[".repeat(levels - 1)}${"]".repeat(levels - 1)}}`;
    const limit = "recursion limit exceeded";
    const readable = levels < 128;
    assert.equal(fault(() => parse(text)), readable ? undefined : `JSON parse error: ${limit}`, `${levels}`);
    assert.equal(fault(() => encode(response(1, nested(levels - 1)))), readable ? undefined : limit, `${levels}`);
  }
  // A text of any depth is refused and does not overflow the stack.
  assert.notEqual(fault(() => parse("[".repeat(200_000) + "]".repeat(200_000))), undefined);
});

test("encode writes the bytes of the round trip and refuses what it refused", () => {
  const unsafe = "integer outside safe JSON range";
  const refused: [Envelope, string | RegExp][] = [
    [request(3, "task.cancel", { taskId: null }), "missing or null required field taskId"],
    [request(4, "settings.get", null), /./],
    [request(5, "task.cancel", { taskId: "a", x: 2 ** 53 }), unsafe],
    [request(7, "future.method", {}), "outbound method is not generated"],
    [notification("future.note", []), "outbound method is not generated"],
    [request(9, "session.heartbeat", { seq: 1, sentQpc: 1 }), "method direction mismatch"],
    [notification("task.cancel", cancel), "method direction mismatch"],
    [response(11, { n: 2 ** 53 }), unsafe],
    [error(14, 7, "gone", {}), "unsupported JSON-RPC error mapping"],
    [error(15, -32600, "other", {}), "error message must equal English detail"],
    [error(16, -32600, "gone", { n: 1e300 as never }), unsafe],
    [error(17, -32603, "gone", { deep: nested(130) as never }), "recursion limit exceeded"],
    [request(2 ** 53, "task.cancel", cancel), unsafe],
    [response(2 ** 53, { accepted: true }), unsafe],
    [request(1.5, "task.cancel", cancel), "unsafe request identifier"],
    [request("i".repeat(257), "task.cancel", cancel), "request identifier exceeds 256 bytes"],
    [request("\u20ac".repeat(90), "task.cancel", cancel), "request identifier exceeds 256 bytes"],
    // JSON.stringify would write these as null or as an escape that the peer cannot read.
    [response(18, { n: NaN }), "number out of range"],
    [response(19, [-Infinity]), "number out of range"],
    [response(20, "\ud83c"), "unpaired surrogate in a string"],
    [response(21, { "\udf3c": 1 }), "unpaired surrogate in a string"],
    // It would leave out the result, and write null for an item.
    [response(22, undefined), "response requires a result"],
    [response(23, { list: [1, undefined] }), "undefined item of an array"],
  ];
  for (const [message, detail] of refused) {
    assert.match(fault(() => encode(message)) ?? "", typeof detail === "string" ? new RegExp(`^${detail}$`) : detail);
  }
  for (const [message, text] of [
    [request(1, "task.cancel", { taskId: "\u20ac\n" }), '"id":1,"method":"task.cancel","params":{"taskId":"\u20ac\\n"}'],
    [request("i", "task.cancel", { ...cancel, x: -1.5e-300 }), '"id":"i","method":"task.cancel","params":{"taskId":"a"}'],
    [request(2, "settings.get", { key: null, extra: [1, 2] }), '"id":2,"method":"settings.get","params":{}'],
    [
      notification("session.heartbeat", { seq: 1, sentQpc: -2 }),
      '"method":"session.heartbeat","params":{"seq":1,"sentQpc":-2}',
    ],
    [request(3, "settings.get", { key: undefined }), '"id":3,"method":"settings.get","params":{}'],
    [response(4, { left: undefined, n: 1 }), '"id":4,"result":{"n":1}'],
    [response("", { n: -(2 ** 53 - 1), x: null }), '"id":"","result":{"n":-9007199254740991,"x":null}'],
    [
      error(null, 1, "gone", {}),
      '"id":null,"error":{"code":1,"message":"gone","data":{"code":"IPC_PEER_GONE","params":{},"englishDetail":"gone"}}',
    ],
  ] as const) {
    assert.equal(encode(message), `{"jsonrpc":"2.0",${text}}`);
  }
  // Only a request makes the peer keep its id, so only there the length matters.
  assert.equal(fault(() => encode(response("i".repeat(257), null))), undefined);
  assert.equal(fault(() => encode(request("i".repeat(256), "task.cancel", cancel))), undefined);
});

test("what only JSON.parse takes is no JSON, also in names", () => {
  for (const [text, detail] of [
    [String.raw`{"a":"\ud83c"}`, "unpaired surrogate in a string"],
    [String.raw`{"a":["\udf3c\ud83c"]}`, "unpaired surrogate in a string"],
    [String.raw`{"a":{"\ud83c":1}}`, "unpaired surrogate in a string"],
    ['{"a":1e400}', "number out of range"],
    ['{"a":[-1e400]}', "number out of range"],
  ] as const) {
    assert.equal(fault(() => parse(text)), `JSON parse error: ${detail}`, text);
    assert.equal(fault(() => parse(Buffer.from(text))), `JSON parse error: ${detail}`, text);
  }
  for (const bytes of ['{"\xff":1}', '"\xed\xa0\xbc"', '\xef\xbb\xbf{}']) {
    assert.equal(
      fault(() => parse(Buffer.from(bytes, "latin1"))),
      "JSON parse error: not valid JSON in UTF-8",
      JSON.stringify(bytes),
    );
  }
  // A text that came without bytes can hold a surrogate that is not even escaped.
  assert.equal(fault(() => parse('"\ud83c"')), "JSON parse error: unpaired surrogate in a string");
  const good = String.raw`{"\ud83c\udf3c":"\ud83c\udf3c","n":[1e300,9007199254740993,-0.5]}`;
  assert.deepEqual(parse(good), { "\u{1f33c}": "\u{1f33c}", n: [1e300, 9007199254740992, -0.5] });
});

test("the text about a broken message does not quote it", () => {
  for (const text of ['{"path": /secret/song}', "secret", '{"secret":"\\ud83c"}']) {
    assert.doesNotMatch(fault(() => parse(text)) ?? "secret", /secret/);
  }
});

test("a method has only the types of its own name", () => {
  // Every object answers to these names.
  for (const method of ["constructor", "toString", "__proto__", "hasOwnProperty"]) {
    const raw = { jsonrpc: "2.0", id: 1, method, params: { a: 1 } };
    assert.deepEqual(decode(raw, undefined), request(1, method, { a: 1 }));
    assert.equal(fault(() => encode(request(1, method, {}))), "outbound method is not generated");
  }
});

test("a member counts as there when it is null", () => {
  const decoded = (body: object, method?: string) => fault(() => decode({ jsonrpc: "2.0", ...body }, method));
  assert.equal(decoded({ id: 1, result: null, error: null }), "response requires exactly one result or error");
  assert.equal(decoded({ method: "session.heartbeat", id: null, params: {} }), "method direction mismatch");
  assert.equal(decoded({ method: "future.note", params: null }), "invalid unknown method params");
  assert.equal(decoded({ id: 1, result: null }), undefined);
  assert.equal(decoded({ id: null, result: null }), "invalid request identifier");
  assert.deepEqual(decode({ jsonrpc: "2.0", method: "future.note" }, undefined), notification("future.note", {}));
});

test("a result is checked when its method is known, and unknown fields are dropped", () => {
  const raw = { jsonrpc: "2.0", id: 1, result: { accepted: true, more: 1 }, extra: 1 };
  assert.deepEqual(decode(raw, "task.cancel"), response(1, { accepted: true }));
  assert.deepEqual(decode(raw, undefined), response(1, { accepted: true, more: 1 }));
  assert.notEqual(fault(() => decode({ ...raw, result: {} }, "task.cancel")), undefined);
});

test("the data of an error is checked, and unknown fields are dropped", () => {
  const data = { code: "C", params: { a: 1 }, englishDetail: "x" };
  const raw = (more: object) => ({ jsonrpc: "2.0", id: 1, error: { code: 1, message: "x", data: { ...data, ...more } } });
  assert.deepEqual(decode(raw({ more: 1 }), undefined), { kind: "error", id: 1, error: { code: 1, message: "x", data } });
  assert.notEqual(fault(() => decode(raw({ params: 5 }), undefined)), undefined);
});

test("a fault of this program is not taken for a broken message", () => {
  const params = {
    get taskId(): string {
      throw new TypeError("a fault");
    },
  };
  assert.throws(() => decode({ jsonrpc: "2.0", id: 1, method: "task.cancel", params }, undefined), TypeError);
});

test("the refusal of an unknown request is one that the peer can read", () => {
  const refusal = unknownRequest("a", "future.method", "shell");
  assert.equal(refusal.error.code, -32601);
  assert.deepEqual(refusal.error.data, {
    code: "IPC_METHOD_NOT_FOUND",
    params: { component: "shell", method: "future.method" },
    englishDetail: "unknown request method",
  });
  assert.deepEqual(decode(parse(encode(refusal)), undefined), refusal);
});
