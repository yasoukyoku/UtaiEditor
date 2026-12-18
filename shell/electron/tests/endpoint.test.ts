// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { errorCodes } from "../../../ui/src/generated/error-codes.ts";
import type { ErrorCode } from "../../../ui/src/generated/error-codes.ts";
import { CLOCK_CONTENT_TYPE } from "../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject, HelloResult } from "../../../ui/src/generated/protocol/types.ts";
import { Endpoint, negotiate } from "../src/plain/endpoint.ts";
import type { Encoded, EndpointEvent, Refused, Reply } from "../src/plain/endpoint.ts";
import { QpcClock } from "../src/plain/clock.ts";
import { decode, parse, rpcError } from "../src/plain/envelope.ts";
import type { Envelope, Id } from "../src/plain/envelope.ts";
import { encodeFrame } from "../src/plain/framing.ts";

const TOO_LARGE = "IPC_MESSAGE_TOO_LARGE";
const MALFORMED = "IPC_FRAME_MALFORMED";
const FATAL = Buffer.from("Content-Length: no\r\n\r\n");

const frame = (body: object | string) => encodeFrame(typeof body === "string" ? body : JSON.stringify(body));
/** A frame of these exact bytes, which need not be UTF-8. */
const rawFrame = (body: Buffer) => Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]);
const zero = () => 0;
const core = (maxBytes = 10_000, since = zero) => new Endpoint(maxBytes, since, "core", "audio");

function hello(role: string, major = 0, minor = 1, maxMessageBytes = 10_000): HelloResult {
  return {
    protocol: { major, minor },
    role,
    instance: "one",
    pid: 1,
    processStartTime: "1",
    buildId: "test",
    capabilities: ["common"],
    maxMessageBytes,
    qpcFrequency: 10_000_000,
    runId: "0123456789abcdef0123456789abcdef",
  };
}
const helloRequest = (id: Id, role: string, major = 0) =>
  ({ jsonrpc: "2.0", id, method: "session.hello", params: hello(role, major) }) as const;
const request = (id: Id, method: string, params: unknown = {}) => ({ jsonrpc: "2.0", id, method, params });
const note = (method: string, params: unknown = {}) => ({ jsonrpc: "2.0", method, params });
const heartbeat = { seq: 1, sentQpc: 2 };

const ask = (endpoint: Endpoint, id: Id, method = "task.cancel", params: unknown = { taskId: "t" }) =>
  endpoint.send({ kind: "request", id, method, params });
const accept = (endpoint: Endpoint, id: Id) => endpoint.send({ kind: "response", id, result: { accepted: true } });
const gone = (component: string) =>
  rpcError(1, { code: "IPC_PEER_GONE", params: { component }, englishDetail: "refused" });

/** The frame of a message that had to be sent. */
function sent(result: Encoded | Refused): Buffer {
  assert.ok(!("error" in result), JSON.stringify(result));
  assert.equal(result.bytes, Buffer.byteLength(result.text));
  return encodeFrame(result.text);
}
function refusal(result: object | Refused): ErrorObject {
  assert.ok("error" in result, JSON.stringify(result));
  return result.error;
}
/** An event in a few words. */
function words(event: EndpointEvent): string {
  switch (event.kind) {
    case "clock":
      return `clock ${event.record.length}`;
    case "unknownNotification":
      return `unknown ${event.method} ${event.first}`;
    case "protocolError":
      return `fault ${event.error.englishDetail}`;
    case "message":
      return `message ${about(event.message)}`;
    case "reply":
      return `reply ${about(event.reply)}`;
  }
}
function about(message: Envelope): string {
  if (message.kind === "error") {
    return `${JSON.stringify(message.id)} ${message.error.code} ${message.error.data.englishDetail}`;
  }
  if (message.kind === "response") return `${JSON.stringify(message.id)} result`;
  const id = message.kind === "request" ? `${JSON.stringify(message.id)} ` : "";
  return `${id}${message.method}`;
}
const told = (events: EndpointEvent[]) => events.map(words);
const faults = (events: EndpointEvent[]) =>
  events.flatMap((event) => (event.kind === "protocolError" ? event.error : []));
function reply(events: EndpointEvent[]): Reply {
  const found = events.find((event) => event.kind === "reply");
  assert.ok(found !== undefined, JSON.stringify(events));
  return found.reply;
}
/** What a fresh endpoint says to these bytes in two chunks, for every split. */
function everySplit(wire: Buffer, fresh: () => Endpoint, check: (events: EndpointEvent[], endpoint: Endpoint) => void) {
  for (let split = 0; split <= wire.length; split++) {
    const endpoint = fresh();
    check([...endpoint.feed(wire.subarray(0, split)), ...endpoint.feed(wire.subarray(split))], endpoint);
  }
}

test("json rpc protocol failures use standard codes", () => {
  const endpoint = core();
  for (const [body, id, code] of [
    ["{", null, -32700],
    ["42", null, -32600],
    [request(9, "task.cancel", { taskId: null }), 9, -32602],
  ] as const) {
    const answer = reply(endpoint.feed(frame(body)));
    assert.ok(answer.kind === "error");
    assert.deepEqual([answer.id, answer.error.code], [id, code]);
    assert.equal(answer.error.message, answer.error.data.englishDetail);
    assert.ok(endpoint.sendReply(answer).sent !== undefined);
  }
  assert.deepEqual(told(endpoint.feed(frame(note("session.heartbeat", { seq: null })))), [
    "fault missing or null required field seq",
  ]);
});

test("different minors across processes both ways", () => {
  for (const [clientMinor, serverMinor] of [
    [0, 1],
    [1, 0],
  ] as const) {
    const ours = hello("shell", 0, clientMinor, 5000);
    assert.deepEqual(negotiate(ours, hello("core", 0, serverMinor, 4000)), { minor: 0, maxMessageBytes: 4000 });
    assert.deepEqual(negotiate(ours, hello("core", 0, serverMinor, 6000)), { minor: 0, maxMessageBytes: 5000 });
  }
});

test("handshake exchange compatibility and timeout", () => {
  assert.deepEqual(negotiate(hello("shell"), hello("core", 1)), {
    error: {
      code: "PROTOCOL_VERSION_MISMATCH",
      params: { component: "core", expected_version: "0", actual_version: "1" },
      englishDetail: "peer uses a different major protocol version",
    },
  });
});

test("endpoint announces oversize and keeps connection usable", () => {
  const endpoint = core(512);
  const events = endpoint.feed(Buffer.concat([frame("x".repeat(600)), frame(request(7, "session.stats"))]));
  const detail = "message exceeds configured maximum";
  assert.deepEqual(told(events), ["reply session.protocolError", `fault ${detail}`, "reply 7 result"]);
  const error = { code: TOO_LARGE, params: { size_bytes: 600, limit_bytes: 512 }, englishDetail: detail };
  assert.deepEqual(faults(events), [error]);
  const notice = reply(events);
  assert.deepEqual(notice, { kind: "notification", method: "session.protocolError", params: { error } });
  assert.ok(endpoint.sendReply(notice).sent !== undefined);
  assert.equal(endpoint.finish(), undefined);
  assert.equal(endpoint.fatal, undefined);
});

test("envelopes unknown messages fields errors and stats", () => {
  const endpoint = core(10_000, () => 7);
  const answer = reply(endpoint.feed(frame(request(1, "future.request"))));
  assert.ok(answer.kind === "error" && answer.error.code === -32601);
  const answerBytes = endpoint.sendReply(answer).sent?.bytes;
  const unknown = frame(note("future.notification"));
  assert.deepEqual(told(endpoint.feed(unknown)), ["unknown future.notification true"]);
  assert.deepEqual(told(endpoint.feed(unknown)), ["unknown future.notification false"]);
  const beat = { ...note("session.heartbeat", { ...heartbeat, busy: null, added: true }), added: true };
  assert.deepEqual(endpoint.feed(frame(beat)), [
    { kind: "message", message: { kind: "notification", method: "session.heartbeat", params: heartbeat } },
  ]);
  const stats = reply(endpoint.feed(frame(request(3, "session.stats"))));
  assert.ok(stats.kind === "response");
  const size = (body: object) => Buffer.byteLength(JSON.stringify(body));
  const row = (msgsIn: number, body: object, out: number | undefined = undefined) => ({
    msgsIn,
    bytesIn: msgsIn * size(body),
    msgsOut: out === undefined ? 0 : 1,
    bytesOut: out ?? 0,
    maxBytes: Math.max(size(body), out ?? 0),
  });
  const rows = {
    "future.request": row(1, request(1, "future.request"), answerBytes),
    "future.notification": row(2, note("future.notification")),
    "session.heartbeat": row(1, beat),
    "session.stats": row(1, request(3, "session.stats")),
  };
  assert.deepEqual(stats.result, { sinceQpc: 7, byMethod: rows });
  const statsBytes = endpoint.sendReply(stats).sent?.bytes;
  // The answer keeps the numbers of its moment; the endpoint goes on counting.
  assert.deepEqual(stats.result, { sinceQpc: 7, byMethod: rows });
  assert.deepEqual(endpoint.stats().byMethod["session.stats"], row(1, request(3, "session.stats"), statsBytes));
  for (const code of [1, -32603]) {
    const data = { code: "IPC_TIMEOUT", params: { component: "x", timeout_ms: 10 }, englishDetail: "timed out" };
    const error: Envelope = { kind: "error", id: 4, error: rpcError(code, data) };
    const other = core();
    other.feed(frame(request(4, "task.cancel", { taskId: "a" })));
    const wire = other.sendReply(error).sent;
    assert.deepEqual(decode(parse(wire?.text ?? ""), undefined), error);
  }
});

test("the start of a connection counts in the ticks that the hello of core gives", () => {
  let nanoseconds = 2_000_000_000n;
  const clock = new QpcClock(() => nanoseconds);
  const endpoint = new Endpoint(10_000, clock.since(), "shell", "core");
  nanoseconds = 5_000_000_000n;
  assert.equal(endpoint.stats().sinceQpc, 20_000_000);
  clock.frequency = 24_000_000;
  assert.equal(endpoint.stats().sinceQpc, 48_000_000);
});

const answerOf = (id: unknown, code: number | string, message: string, englishDetail = message) => ({
  jsonrpc: "2.0",
  id,
  error: { code, message, data: { code: "C", params: {}, englishDetail } },
});
/** A refused message, which is answered as well as told. */
const refused = (id: Id | null, code: number, detail: string) => [
  `reply ${JSON.stringify(id)} ${code} ${detail}`,
  `fault ${detail}`,
];
const TASK = '"method":"task.cancel","params":{"taskId":"a"}';
const VALUE = '{"jsonrpc":"2.0","id":9,"method":"settings.set","params":{"key":"k","value":';
/** A message of every class and what it leads to. */
const CORPUS: [body: string | object, ...expected: string[]][] = [
  ["{", ...refused(null, -32700, "JSON parse error: not valid JSON in UTF-8")],
  ["42", ...refused(null, -32600, "JSON-RPC must be an object")],
  ["[]", ...refused(null, -32600, "JSON-RPC must be an object")],
  ["null", ...refused(null, -32600, "JSON-RPC must be an object")],
  [`{"jsonrpc":"1.0","id":1,${TASK}}`, ...refused(1, -32600, "JSON-RPC version must be 2.0")],
  [`{"id":1,${TASK}}`, ...refused(1, -32600, "JSON-RPC version must be 2.0")],
  [
    '{"jsonrpc":"2.0","id":1,"method":"task.cancel","params":{"taskId":null}}',
    ...refused(1, -32602, "missing or null required field taskId"),
  ],
  [
    '{"jsonrpc":"2.0","id":1,"method":"task.cancel"}',
    ...refused(1, -32602, "missing or null required field taskId"),
  ],
  ['{"jsonrpc":"2.0","id":1,"method":"task.cancel","result":1}', "fault ambiguous request envelope"],
  ['{"jsonrpc":"2.0","id":1,"method":"task.cancel","error":{}}', "fault ambiguous request envelope"],
  ['{"jsonrpc":"2.0","id":1,"method":5}', ...refused(1, -32600, "method must be a string")],
  [`{"jsonrpc":"2.0",${TASK}}`, "fault method direction mismatch"],
  [request(2, "session.heartbeat", { seq: 1, sentQpc: 1 }), ...refused(2, -32602, "method direction mismatch")],
  [request(3, "future.method", 5), ...refused(3, -32600, "invalid unknown method params")],
  [`{"jsonrpc":"2.0","id":9007199254740992,${TASK}}`, ...refused(null, -32600, "unsafe request identifier")],
  [`{"jsonrpc":"2.0","id":1.5,${TASK}}`, ...refused(null, -32600, "unsafe request identifier")],
  [`{"jsonrpc":"2.0","id":null,${TASK}}`, ...refused(null, -32600, "invalid request identifier")],
  ['{"jsonrpc":"2.0","id":true,"method":"future.x","params":{}}', ...refused(null, -32600, "invalid request identifier")],
  ['{"jsonrpc":"2.0","id":4}', ...refused(4, -32600, "response requires exactly one result or error")],
  ['{"jsonrpc":"2.0","result":1}', "fault response requires id"],
  ['{"jsonrpc":"2.0","id":4,"result":1,"error":{}}', "fault response requires exactly one result or error"],
  ['{"jsonrpc":"2.0","id":4,"error":5}', "fault error must be an object"],
  ['{"jsonrpc":"2.0","id":4,"error":null}', "fault error must be an object"],
  ['{"jsonrpc":"2.0","id":4,"error":{"code":-32600,"message":"x"}}', "fault error requires data"],
  [`{"jsonrpc":"2.0","id":"a",${TASK},"result":null}`, "fault ambiguous request envelope"],
  [note("session.heartbeat", { seq: -1, sentQpc: 1 }), "fault integer outside width or safe JSON range"],
  [note("future.note", [1]), "unknown future.note true"],
  [note("future.note", [1]), "unknown future.note false"],
  [note("future.note", "no"), "fault invalid unknown method params"],
  [request("s", "future.req"), 'reply "s" -32601 unknown request method'],
  [`{"jsonrpc":"2.0","id":"s",${TASK}}`, "fault duplicate incoming request id"],
  [request(5, "session.stats"), "reply 5 result"],
  ['{"jsonrpc":"2.0","id":6,"method":"task.cancel","params":{"taskId":"a","more":1},"extra":1}', "message 6 task.cancel"],
  [`{"jsonrpc":"2.0","id":-5,${TASK}}`, "message -5 task.cancel"],
  [
    '{"jsonrpc":"2.0","id":7,"method":"settings.set","params":{"key":"k","value":1e400}}',
    ...refused(null, -32700, "JSON parse error: number out of range"),
  ],
  [
    '{"jsonrpc":"2.0","id":8,"method":"settings.set","params":{"key":"k","value":9007199254740993}}',
    ...refused(8, -32602, "unsafe JSON number"),
  ],
  [
    String.raw`{"jsonrpc":"2.0","id":10,"method":"settings.get","params":{"key":"\ud83c"}}`,
    ...refused(null, -32700, "JSON parse error: unpaired surrogate in a string"),
  ],
  [
    note("session.protocolError", { error: { code: "X", params: { n: 1 }, englishDetail: "d" } }),
    "message session.protocolError",
  ],
  ['{"jsonrpc":"2.0","id":77,"result":{}}', "fault unsolicited response"],
  ['{"jsonrpc":"2.0","id":50,"result":{"accepted":"no"}}', "fault expected boolean"],
  ['{"jsonrpc":"2.0","id":51,"result":{"accepted":true,"more":2}}', "message 51 result"],
  [
    '{"jsonrpc":"2.0","id":52,"error":{"code":1,"message":"m",' +
      '"data":{"code":"C","params":{},"englishDetail":"m","x":1}}}',
    "message 52 1 m",
  ],
  [request("", "future.req"), 'reply "" -32601 unknown request method'],
  ['{"jsonrpc":"2.0","id":11,"method":"future.req","params":{},"jsonrpc2":1}', "reply 11 -32601 unknown request method"],
  [answerOf(4, -32600, "x", "y"), "fault error message must equal English detail"],
  [answerOf(4, 7, "x"), "fault unsupported JSON-RPC error mapping"],
  [answerOf(4, "x", "x"), "fault unsupported JSON-RPC error mapping"],
  [answerOf(1.5, 1, "x"), "fault unsafe request identifier"],
  [answerOf(true, 1, "x"), "fault invalid request identifier"],
  [answerOf(4, -32600, "x"), "message 4 -32600 x"],
  [answerOf(null, -32700, "x"), "message null -32700 x"],
  [answerOf(77, -32700, "x"), "fault unsolicited error response"],
  [
    `${VALUE}${"[".repeat(130)}${"]".repeat(130)}}}`,
    ...refused(null, -32700, "JSON parse error: recursion limit exceeded"),
  ],
  ["   ", ...refused(null, -32700, "JSON parse error: not valid JSON in UTF-8")],
];
const corpusText = (body: string | object) => (typeof body === "string" ? body : JSON.stringify(body));
/** With four open requests, which the corpus answers. */
function asking(): Endpoint {
  const endpoint = core(10_000, () => 3);
  for (const id of [4, 50, 51, 52]) sent(ask(endpoint, id));
  return endpoint;
}

test("feed answers every class of malformed input as before", () => {
  const endpoint = asking();
  const separately = CORPUS.map(([body, ...expected]) => {
    const events = endpoint.feed(frame(body));
    assert.deepEqual(told(events), expected, corpusText(body).slice(0, 200));
    return events;
  });
  const invalid = rawFrame(Buffer.from('{"jsonrpc":"2.0","method":"\xff"}', "latin1"));
  const notUtf8 = endpoint.feed(invalid);
  assert.deepEqual(told(notUtf8), refused(null, -32700, "JSON parse error: not valid JSON in UTF-8"));
  const last = endpoint.feed(
    Buffer.concat([
      frame("x".repeat(10_001)),
      Buffer.from("Content-Length: 3\r\nContent-Type: text/plain\r\n\r\n{}x"),
      FATAL,
      frame(request(12, "session.stats")),
    ]),
  );
  assert.deepEqual(told(last), [
    "reply session.protocolError",
    "fault message exceeds configured maximum",
    "fault unsupported content type",
    "fault invalid or duplicate content length",
  ]);
  assert.equal(endpoint.fatal, faults(last)[2]);
  for (const { code, params } of faults([...separately.flat(), ...notUtf8, ...last])) {
    if (code !== TOO_LARGE) assert.deepEqual([code, params], [MALFORMED, { component: "audio" }]);
  }
  const row = (msgsIn: number, bytesIn: number, maxBytes: number, msgsOut = 0, bytesOut = 0) =>
    ({ msgsIn, bytesIn, msgsOut, bytesOut, maxBytes });
  assert.deepEqual(endpoint.stats(), {
    sinceQpc: 3,
    byMethod: {
      "<protocol>": row(11, 597, 338),
      "future.method": row(1, 60, 60),
      "future.note": row(2, 106, 53),
      "future.req": row(3, 191, 72),
      "future.x": row(1, 59, 59),
      "session.heartbeat": row(1, 84, 84),
      "session.protocolError": row(1, 119, 119),
      "session.stats": row(1, 61, 61),
      "settings.set": row(1, 94, 94),
      "task.cancel": row(13, 1004, 116, 4, 287),
    },
  });
  // The same in one chunk, and as the texts of a page.
  const bodies = CORPUS.map(([body]) => body);
  assert.deepEqual(asking().feed(Buffer.concat(bodies.map(frame))), separately.flat());
  const page = asking();
  assert.deepEqual(bodies.flatMap((body) => page.receive(corpusText(body))), separately.flat());
});

test("a text of a page is measured and checked like a frame", () => {
  const body = JSON.stringify(note("future.\u20ac"));
  const size = Buffer.byteLength(body);
  assert.ok(size > body.length);
  assert.deepEqual(told(core(size).receive(body)), ["unknown future.\u20ac true"]);
  const endpoint = core(size - 1);
  const [notice, error, ...more] = endpoint.receive(body);
  assert.deepEqual([notice?.kind, more], ["reply", []]);
  assert.ok(error?.kind === "protocolError");
  assert.deepEqual(error.error.params, { size_bytes: size, limit_bytes: size - 1 });
  assert.deepEqual(endpoint.uncounted(), { frames: 1, bytes: size });
  // A frame would have turned it into another character.
  assert.deepEqual(
    told(core().receive('{"jsonrpc":"2.0","method":"\ud83c"}')),
    refused(null, -32700, "JSON parse error: unpaired surrogate in a string"),
  );
});

test("only the first frame can give the peer its role", () => {
  const client = () => {
    const endpoint = new Endpoint(10_000, zero, "shell", "guardian");
    sent(ask(endpoint, 0, "session.hello", hello("shell")));
    return endpoint;
  };
  const answer = frame({ jsonrpc: "2.0", id: 0, result: hello("core") });
  everySplit(answer, client, (_, endpoint) => assert.equal(endpoint.peerRole, "core"));
  // Behind any other frame the same result gives no role, and no hello of the peer does.
  for (const first of [
    frame(note("session.heartbeat", heartbeat)),
    frame(request(5, "session.stats")),
    frame(helloRequest(7, "core")),
    frame("{"),
    frame("x".repeat(10_001)),
  ]) {
    everySplit(Buffer.concat([first, answer, frame("{")]), client, (events, endpoint) => {
      assert.equal(endpoint.peerRole, "guardian");
      const named = faults(events).filter((error) => error.code === MALFORMED);
      assert.ok(named.length > 0 && named.every((error) => error.params.component === "guardian"));
    });
  }
  // The answer to another request is no hello, and neither is the refusal of ours.
  const other = new Endpoint(10_000, zero, "shell", "guardian");
  sent(ask(other, 0));
  assert.deepEqual(told(other.feed(frame({ jsonrpc: "2.0", id: 0, result: { accepted: true } }))), ["message 0 result"]);
  assert.equal(other.peerRole, "guardian");
  const refusedClient = client();
  refusedClient.feed(frame(answerOf(0, 1, "x")));
  assert.equal(refusedClient.peerRole, "guardian");
});

test("a hello refused for its major version still fixes the role", () => {
  const client = new Endpoint(10_000, zero, "shell", "guardian");
  sent(ask(client, 0, "session.hello", hello("shell")));
  const result = hello("server", 1);
  const events = client.feed(
    Buffer.concat([frame({ jsonrpc: "2.0", id: 0, result }), frame(helloRequest(5, "core"))]),
  );
  assert.deepEqual(events[0], { kind: "message", message: { kind: "response", id: 0, result } });
  assert.equal(refusal(negotiate(hello("shell"), result)).params.component, "server");
  assert.deepEqual(faults(events)[0]?.params, { component: "server" });
  assert.equal(client.peerRole, "server");
});

test("a connection refuses a second hello and keeps the checked role", () => {
  const client = new Endpoint(10_000, zero, "shell", "guardian");
  sent(ask(client, 0, "session.hello", hello("shell")));
  client.feed(frame({ jsonrpc: "2.0", id: 0, result: hello("core") }));
  const events = client.feed(frame(helloRequest(77, "audio")));
  assert.deepEqual(told(events), refused(77, -32600, "session.hello that cannot start the session"));
  const answer = reply(events);
  assert.ok(answer.kind === "error");
  assert.deepEqual(answer.error.data, { ...faults(events)[0], params: { component: "core" } });
  assert.ok(client.sendReply(answer).sent !== undefined);
  assert.equal(client.peerRole, "core");
});

test("unknown method names are kept up to a bound", () => {
  const tell = (endpoint: Endpoint, name: string) => {
    const [event, ...more] = endpoint.feed(frame(note(name)));
    assert.ok(event?.kind === "unknownNotification" && event.method === name && more.length === 0);
    return event.first;
  };
  const endpoint = core(2 ** 21);
  const names = Array.from({ length: 40 }, (_, i) => `future.n${i}`);
  // Every kept name once, then once the first name that is not kept, and never again.
  assert.deepEqual(names.map((name) => tell(endpoint, name)), names.map((_, i) => i < 33));
  assert.equal(tell(endpoint, "future.n0"), false);
  assert.equal(tell(endpoint, "x".repeat(1_000_000)), false);
  assert.equal(tell(endpoint, "<x>"), false);
  const fresh = core(2 ** 21);
  assert.equal(tell(fresh, "x".repeat(128)), true);
  assert.equal(tell(fresh, "y".repeat(129)), true);
  assert.equal(tell(fresh, "z".repeat(129)), false);
  assert.equal(tell(fresh, "\u20ac".repeat(43)), false);
  // Names in angle brackets are never rows of their own, so they cannot pass for the collective rows.
  assert.equal(tell(fresh, "<x>"), true);
  assert.equal(tell(fresh, "<unknown>"), true);
  const rows = fresh.stats().byMethod;
  assert.deepEqual(Object.keys(rows).sort(), ["<unknown>", "x".repeat(128)]);
  assert.equal(rows["<unknown>"]?.msgsIn, 5);
  // Unknown requests: no new rows, and every message and its answer counted in the collective row.
  for (let id = 0; id < 10; id++) {
    const events = endpoint.feed(frame(request(id, `future.r${id}`)));
    assert.ok(endpoint.sendReply(reply(events)).sent !== undefined);
  }
  const bounded = endpoint.stats().byMethod;
  assert.equal(Object.keys(bounded).filter((name) => name.startsWith("future.")).length, 32);
  // Eight new names after the bound, the long name, the bracketed name and ten requests.
  assert.deepEqual([bounded["<unknown>"]?.msgsIn, bounded["<unknown>"]?.msgsOut], [8 + 1 + 1 + 10, 10]);
  // A known method still gets its row.
  endpoint.feed(frame(note("session.heartbeat", heartbeat)));
  assert.equal(endpoint.stats().byMethod["session.heartbeat"]?.msgsIn, 1);
});

test("method names that every object has are unknown and get their rows", () => {
  const endpoint = core();
  for (const name of ["constructor", "toString", "__proto__"]) {
    assert.deepEqual(told(endpoint.feed(frame(note(name)))), [`unknown ${name} true`]);
    assert.deepEqual(told(endpoint.feed(frame(request(name, name)))), [
      `reply "${name}" -32601 unknown request method`,
    ]);
  }
  const { byMethod } = endpoint.stats();
  assert.deepEqual(Object.keys(byMethod).sort(), ["__proto__", "constructor", "toString"]);
  assert.ok(Object.values(byMethod).every((row) => row.msgsIn === 2));
});

test("long request ids are refused and not kept", () => {
  const endpoint = core(2 ** 21);
  const longest = "i".repeat(256);
  assert.deepEqual(told(endpoint.feed(frame(request(longest, "task.cancel", { taskId: "a" })))), [
    `message "${longest}" task.cancel`,
  ]);
  for (const [id, params, detail] of [
    ["i".repeat(257), { taskId: "a" }, "request identifier exceeds 256 bytes"],
    ["\u20ac".repeat(86), { taskId: "a" }, "request identifier exceeds 256 bytes"],
    ["i".repeat(257), { taskId: null }, "missing or null required field taskId"],
    ["i".repeat(1_000_000), { taskId: "a" }, "request identifier exceeds 256 bytes"],
  ] as const) {
    const events = endpoint.feed(frame(request(id, "task.cancel", params)));
    assert.deepEqual(told(events), refused(null, -32600, detail));
    assert.equal(refusal(accept(endpoint, id)).englishDetail, "unknown reply id");
  }
  sent(accept(endpoint, longest));
  // An id that the peer would refuse is not sent either.
  const error = refusal(ask(endpoint, "i".repeat(257)));
  assert.deepEqual([error.code, error.params], [MALFORMED, { component: "core" }]);
  sent(ask(endpoint, longest));
});

test("a reply that is given up releases its request", () => {
  const endpoint = core();
  const id = "x".repeat(200);
  const stats = reply(endpoint.feed(frame(request(id, "session.stats"))));
  endpoint.setSendLimit(300);
  const before = endpoint.stats();
  const { sent: none, error } = endpoint.sendReply(stats);
  assert.equal(none, undefined);
  assert.deepEqual([error?.code, error?.params.limit_bytes], [TOO_LARGE, 300]);
  assert.deepEqual(endpoint.stats(), before, "nothing was sent, so nothing is counted");
  // The host cannot answer a request that was given up.
  assert.equal(refusal(endpoint.sendError(id, gone("x"))).englishDetail, "unknown response id");
  // An answer with a fault of our own making is given up as well.
  const bad = reply(endpoint.feed(frame(request(1, "session.stats"))));
  assert.ok(bad.kind === "response");
  const result = endpoint.sendReply({ ...bad, result: NaN });
  assert.equal(result.sent, undefined);
  assert.deepEqual(result.error?.params, { component: "core" });
  assert.equal(refusal(accept(endpoint, 1)).englishDetail, "unknown reply id");
});

test("a standalone reply too large is replaced or released", () => {
  // Replaced: the answer to an unknown method repeats its long name; the replacement does not.
  const endpoint = new Endpoint(10_000, zero, "shell", "ui");
  const answer = reply(endpoint.feed(frame(request(4, "x".repeat(2000)))));
  endpoint.setSendLimit(1000);
  const replaced = endpoint.sendReply(answer);
  assert.equal(replaced.error?.code, TOO_LARGE);
  assert.ok(replaced.sent !== undefined);
  assert.deepEqual(decode(parse(replaced.sent.text), undefined), {
    kind: "error",
    id: 4,
    error: { code: -32603, message: "outbound message exceeds maximum", data: replaced.error },
  });
  assert.equal(refusal(accept(endpoint, 4)).englishDetail, "unknown reply id");
  // Released: with a long id the replacement does not fit either.
  const id = "y".repeat(200);
  const stats = reply(endpoint.feed(frame(request(id, "session.stats"))));
  endpoint.setSendLimit(200);
  const released = endpoint.sendReply(stats);
  assert.equal(released.sent, undefined);
  assert.equal(released.error?.code, TOO_LARGE);
  assert.equal(refusal(accept(endpoint, id)).englishDetail, "unknown reply id");
});

test("an error that belongs to no request is given up when it is too large", () => {
  const endpoint = core();
  // Room enough for the error that replaces an answer.
  endpoint.setSendLimit(400);
  const error = { code: "C", params: {}, englishDetail: "m".repeat(500) };
  for (const unasked of [
    { kind: "notification", method: "session.protocolError", params: { error } },
    { kind: "error", id: null, error: rpcError(1, error) },
  ] as const) {
    const result = endpoint.sendReply(unasked);
    assert.deepEqual([result.sent, result.error?.code], [undefined, TOO_LARGE], unasked.kind);
  }
  assert.deepEqual(endpoint.stats().byMethod, {});
});

test("every protocol error has exact declared parameters", () => {
  const errors = [
    refusal(negotiate(hello("shell"), hello("core", 1))),
    refusal(ask(core(16), 1)),
    ...faults(core().feed(FATAL)),
  ];
  const unknown = reply(core().feed(frame(request(1, "future.method"))));
  assert.ok(unknown.kind === "error");
  assert.deepEqual(unknown.error.data.params, { component: "core", method: "future.method" });
  errors.push(unknown.error.data);
  for (const { code, params } of errors) {
    assert.deepEqual(Object.keys(params).sort(), [...errorCodes[code as ErrorCode].params].sort(), code);
  }
  assert.deepEqual(
    errors.map((error) => error.code),
    ["PROTOCOL_VERSION_MISMATCH", TOO_LARGE, MALFORMED, "IPC_METHOD_NOT_FOUND"],
  );
});

test("error validation preserves answerability and peer objects", () => {
  const endpoint = core();
  const cancel = frame(request(1, "task.cancel", { taskId: "one" }));
  endpoint.feed(cancel);
  let checked = 0;
  for (const [code, { params: declared }] of Object.entries(errorCodes)) {
    for (const missing of declared) {
      const params = Object.fromEntries(declared.filter((name) => name !== missing).map((name) => [name, 1]));
      const error = refusal(endpoint.sendError(1, rpcError(1, { code, params, englishDetail: "test refusal" })));
      assert.deepEqual(error, {
        code: MALFORMED,
        params: { component: "core" },
        englishDetail: `${code} requires parameter ${missing}`,
      });
      checked++;
    }
  }
  assert.ok(checked > 10);
  const receiver = new Endpoint(10_000, zero, "audio", "core");
  sent(ask(receiver, 1));
  const refusalOfHost = gone("unchanged");
  Object.assign(refusalOfHost.data.params, { extra: { any: true } });
  const received = receiver.feed(sent(endpoint.sendError(1, refusalOfHost)));
  assert.deepEqual(received, [{ kind: "message", message: { kind: "error", id: 1, error: refusalOfHost } }]);
  // A code that nobody declared needs no parameters, also if every object has its name.
  for (const code of ["CUSTOM_ERROR", "constructor"]) {
    endpoint.feed(cancel);
    sent(endpoint.sendError(1, rpcError(1, { code, params: {}, englishDetail: "custom detail" })));
  }
  // Error objects inside a message are data of the peer and are not checked.
  const params = { error: { code: "IPC_TIMEOUT", params: {}, englishDetail: "peer perspective" } };
  const message = { kind: "notification", method: "session.protocolError", params } as const;
  assert.deepEqual(receiver.feed(sent(endpoint.send(message))), [{ kind: "message", message }]);
});

test("hello adopts open role before later frames in any chunking", () => {
  const client = () => {
    const endpoint = new Endpoint(10_000, zero, "shell", "guardian");
    sent(ask(endpoint, 1, "session.hello", hello("shell")));
    return endpoint;
  };
  const wire = Buffer.concat([frame({ jsonrpc: "2.0", id: 1, result: hello("futureServer") }), frame("{"), FATAL]);
  everySplit(wire, client, (events, endpoint) => {
    assert.deepEqual(
      faults(events).map((error) => error.params.component),
      ["futureServer", "futureServer"],
    );
    assert.equal(endpoint.peerRole, "futureServer");
  });
  // A result that is no hello gives no role, and mistakes of this side name this side.
  const endpoint = client();
  const broken = endpoint.feed(frame({ jsonrpc: "2.0", id: 1, result: { role: "futureServer" } }));
  assert.equal(faults(broken)[0]?.params.component, "guardian");
  assert.deepEqual(refusal(accept(endpoint, 99)).params, { component: "shell" });
});

test("endpoint frees answered ids and refuses open duplicates", () => {
  const server = new Endpoint(10_000, zero, "core", "shell");
  const shell = new Endpoint(10_000, zero, "shell", "core");
  // An open id is refused a second time on both sides.
  const first = sent(ask(shell, 1));
  assert.deepEqual(told(server.feed(first)), ["message 1 task.cancel"]);
  assert.equal(refusal(ask(shell, 1)).englishDetail, "duplicate outstanding request id");
  assert.deepEqual(told(server.feed(first)), ["fault duplicate incoming request id"]);
  // A number and the same number as a text are two ids.
  assert.deepEqual(told(server.feed(sent(ask(shell, "1")))), ['message "1" task.cancel']);
  // A response closes the request on both sides, once.
  const answer = sent(accept(server, 1));
  assert.equal(refusal(accept(server, 1)).englishDetail, "unknown reply id");
  assert.deepEqual(told(shell.feed(answer)), ["message 1 result"]);
  assert.deepEqual(told(server.feed(sent(ask(shell, 1)))), ["message 1 task.cancel"]);
  // So does an error response.
  const refusalOfHost = sent(server.sendError(1, gone("shell")));
  assert.equal(refusal(server.sendError(1, gone("shell"))).englishDetail, "unknown response id");
  assert.deepEqual(told(shell.feed(refusalOfHost)), ["message 1 1 refused"]);
  assert.deepEqual(told(server.feed(sent(ask(shell, 1)))), ["message 1 task.cancel"]);
  // And an automatic reply, for a known and an unknown method.
  for (let round = 0; round < 2; round++) {
    for (const [id, method] of [
      [2, "session.stats"],
      [3, "future.method"],
    ] as const) {
      const events = server.feed(frame(request(id, method)));
      assert.equal(events.length, 1, `round ${round}`);
      assert.equal(server.sendReply(reply(events)).error, undefined);
    }
  }
  const stats = reply(server.feed(frame(request(2, "session.stats"))));
  assert.equal(server.sendReply(stats).error, undefined);
  assert.equal(server.sendReply(stats).error?.englishDetail, "unknown reply id");
});

test("both sides can ask with the same id at once", () => {
  const server = new Endpoint(10_000, zero, "core", "shell");
  const shell = new Endpoint(10_000, zero, "shell", "core");
  assert.deepEqual(told(shell.feed(sent(ask(server, 1)))), ["message 1 task.cancel"]);
  assert.deepEqual(told(server.feed(sent(ask(shell, 1)))), ["message 1 task.cancel"]);
  const answers = [sent(accept(server, 1)), sent(accept(shell, 1))] as const;
  assert.deepEqual(told(shell.feed(answers[0])), ["message 1 result"]);
  assert.deepEqual(told(server.feed(answers[1])), ["message 1 result"]);
});

test("responses are accepted once", () => {
  const server = new Endpoint(10_000, zero, "core", "shell");
  const shell = new Endpoint(10_000, zero, "shell", "core");
  for (const id of [1, 2]) server.feed(sent(ask(shell, id)));
  const answer = sent(accept(server, 1));
  const refusalOfHost = sent(server.sendError(2, gone("shell")));
  assert.deepEqual(told(shell.feed(answer)), ["message 1 result"]);
  assert.deepEqual(told(shell.feed(refusalOfHost)), ["message 2 1 refused"]);
  // The same answers again and one for an id never asked are diagnostics only.
  const stranger = frame({ jsonrpc: "2.0", id: 99, result: { accepted: true } });
  for (const [wire, detail] of [
    [answer, "unsolicited response"],
    [refusalOfHost, "unsolicited error response"],
    [stranger, "unsolicited response"],
  ] as const) {
    assert.deepEqual(told(shell.feed(wire)), [`fault ${detail}`]);
  }
});

test("a request stays open when its answer is broken", () => {
  const endpoint = core();
  sent(ask(endpoint, 1));
  const broken = endpoint.feed(frame({ jsonrpc: "2.0", id: 1, result: { accepted: "no" } }));
  assert.deepEqual(told(broken), ["fault expected boolean"]);
  const good = endpoint.feed(frame({ jsonrpc: "2.0", id: 1, result: { accepted: true } }));
  assert.deepEqual(told(good), ["message 1 result"]);
});

test("messages of exactly the limit pass", () => {
  const message = { kind: "notification", method: "session.heartbeat", params: heartbeat } as const;
  const wire = sent(core().send(message));
  const size = Buffer.byteLength(JSON.stringify(note("session.heartbeat", heartbeat)));
  assert.deepEqual(sent(core(size).send(message)), wire);
  const small = core(size - 1);
  assert.deepEqual(refusal(small.send(message)), {
    code: TOO_LARGE,
    params: { size_bytes: size, limit_bytes: size - 1 },
    englishDetail: "outbound message exceeds maximum",
  });
  assert.deepEqual(small.stats().byMethod, {});
  // A receiver with exactly that limit takes it; one byte less refuses it and goes on.
  assert.deepEqual(told(core(size).feed(wire)), ["message session.heartbeat"]);
  const events = small.feed(Buffer.concat([wire, frame(request(4, "session.stats"))]));
  assert.deepEqual(told(events), [
    "reply session.protocolError",
    "fault message exceeds configured maximum",
    "reply 4 result",
  ]);
});

test("the send limit leaves open requests and the receive limit alone", () => {
  const endpoint = core();
  endpoint.setSendLimit(80);
  // A request that was not sent waits for no answer, so its id is free.
  assert.equal(refusal(ask(endpoint, 1, "task.cancel", { taskId: "t".repeat(80) })).code, TOO_LARGE);
  sent(ask(endpoint, 1));
  assert.deepEqual(told(endpoint.feed(frame(request(1, "task.cancel", { taskId: "t".repeat(5000) })))), [
    "message 1 task.cancel",
  ]);
  assert.deepEqual(faults(endpoint.feed(frame("x".repeat(10_001))))[0]?.params, {
    size_bytes: 10_001,
    limit_bytes: 10_000,
  });
});

test("every frame without an incoming stats row is counted", () => {
  const endpoint = core(1024);
  sent(ask(endpoint, 1));
  let frames = 0;
  let bytes = 0;
  const uncounted = (wire: Buffer, size: number) => {
    endpoint.feed(wire);
    frames += 1;
    bytes += size;
    assert.deepEqual(endpoint.uncounted(), { frames, bytes });
  };
  const broken = note("session.heartbeat", { seq: -1, sentQpc: 0 });
  for (const body of [
    broken,
    { jsonrpc: "2.0", id: 1, result: { accepted: "invalid" } },
    { jsonrpc: "2.0", id: 2, result: {} },
    answerOf(3, -32603, "x"),
    answerOf(null, -32603, "x"),
  ]) {
    uncounted(frame(body), JSON.stringify(body).length);
  }
  const record = readFileSync(new URL("../../../protocol/vectors/clock-good.bin", import.meta.url));
  const clock = Buffer.concat([
    Buffer.from(`Content-Length: 128\r\nContent-Type: ${CLOCK_CONTENT_TYPE}\r\n\r\n`),
    record,
  ]);
  uncounted(clock, 128);
  uncounted(Buffer.from(`Content-Length: 3\r\nContent-Type: ${CLOCK_CONTENT_TYPE}\r\n\r\nabc`), 3);
  uncounted(frame(" ".repeat(1025)), 1025);
  // Each frame of a chunk counts for itself.
  const valid = (id: number) => request(id, "task.cancel", { taskId: "task" });
  const mixed = endpoint.feed(Buffer.concat([frame(valid(4)), clock, frame(broken), frame(valid(5))]));
  assert.deepEqual(told(mixed).slice(0, 2), ["message 4 task.cancel", "clock 128"]);
  frames += 2;
  bytes += 128 + JSON.stringify(broken).length;
  uncounted(Buffer.from("Broken header\r\n\r\n"), 0);
  const row = endpoint.stats().byMethod["task.cancel"];
  assert.deepEqual([row?.msgsIn, row?.bytesIn], [2, 2 * JSON.stringify(valid(4)).length]);
});

test("unfinished frames are counted once when the reader ends", () => {
  for (const [name, wire, frames, bytes, truncated] of [
    ["half body", "Content-Length: 10\r\n\r\nabcde", 1, 5, true],
    ["half header", "Content-Leng", 1, 0, true],
    ["clean end", frame(request(1, "task.cancel", { taskId: "task" })), 0, 0, false],
    ["empty stream", "", 0, 0, false],
    ["oversized cut off", "Content-Length: 1025\r\n\r\nabcde", 1, 1025, true],
    ["fatal header", "Broken header\r\n\r\nabcde", 1, 0, false],
  ] as const) {
    const endpoint = core(1024);
    endpoint.feed(Buffer.from(wire));
    const error = { code: MALFORMED, params: { component: "audio" }, englishDetail: "truncated frame at end of stream" };
    assert.deepEqual(endpoint.finish(), truncated ? error : undefined, name);
    assert.deepEqual(endpoint.uncounted(), { frames, bytes }, name);
    assert.equal(endpoint.finish(), undefined, name);
    assert.deepEqual(endpoint.uncounted(), { frames, bytes }, name);
  }
});

test("a fault of this program is not reported as a broken message", () => {
  const params = {
    get seq(): number {
      throw new TypeError("a fault");
    },
  };
  assert.throws(() => core().send({ kind: "notification", method: "session.heartbeat", params }), TypeError);
});

test("a bad request leaves nothing behind once it is answered", () => {
  const endpoint = core();
  const answer = reply(endpoint.feed(frame(request(1, "task.cancel", { taskId: null }))));
  // Until then its id is open, so a second request with it is told and not answered twice.
  const again = endpoint.feed(frame(request(1, "task.cancel", { taskId: "a" })));
  assert.deepEqual(told(again), ["fault duplicate incoming request id"]);
  const size = endpoint.sendReply(answer).sent?.bytes;
  assert.equal(endpoint.stats().byMethod["task.cancel"]?.bytesOut, size);
  assert.deepEqual(told(endpoint.feed(frame(request(1, "task.cancel", { taskId: "a" })))), ["message 1 task.cancel"]);
  // It counts for the request that has the id, also when that one is not the bad one.
  const bad = reply(endpoint.feed(frame(request(1, "settings.set", { key: null }))));
  assert.ok(endpoint.sendReply(bad).sent !== undefined);
  const { byMethod } = endpoint.stats();
  assert.deepEqual([byMethod["task.cancel"]?.msgsOut, byMethod["settings.set"]?.msgsOut], [2, 0]);
  // So does the refusal of a request that breaks a rule of every message.
  const unversioned = core();
  const refusalOfAny = reply(unversioned.feed(frame({ id: 1, method: "task.cancel", params: { taskId: "a" } })));
  assert.ok(unversioned.sendReply(refusalOfAny).sent !== undefined);
  assert.deepEqual(Object.keys(unversioned.stats().byMethod), ["task.cancel"]);
  assert.equal(unversioned.stats().byMethod["task.cancel"]?.msgsOut, 1);
  // An error without an id belongs to no method.
  const nobody = endpoint.sendReply(reply(endpoint.feed(frame("{")))).sent?.bytes;
  const row = endpoint.stats().byMethod["<protocol>"];
  assert.deepEqual([row?.msgsIn, row?.msgsOut, row?.bytesOut], [1, 1, nobody]);
});
