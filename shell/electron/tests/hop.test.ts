// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { MAX_MESSAGE_BYTES } from "../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject, SessionStatsResult, WindowLost } from "../../../ui/src/generated/protocol/types.ts";
import { QpcClock } from "../src/plain/clock.ts";
import type { CoreSender } from "../src/plain/connection.ts";
import { CoreRelay } from "../src/plain/coreRelay.ts";
import type { Envelope, Id } from "../src/plain/envelope.ts";
import { FROM_CORE, Hop, target } from "../src/plain/hop.ts";
import type { Effect, SenderFrame } from "../src/plain/hop.ts";

const OURS = "utai-ui://app/index.html?window=main&kind=main&params=%7B%7D";
const FRAME: SenderFrame = { detached: false, parent: null, url: OURS };
const TOO_LARGE = "IPC_MESSAGE_TOO_LARGE";

interface Method {
  name: string;
  route: string;
  notification: boolean;
  diagnostic: boolean;
}
const schema = new URL("../../../protocol/schema/protocol.json", import.meta.url);
const { methods } = JSON.parse(readFileSync(schema, "utf8")) as { methods: Method[] };

/** A hop with the windows main:1 and w2:1 and a core that is up, and what that core gets. */
function linked(clock = new QpcClock(() => 7700n)): [Hop, string[]] {
  const sent: string[] = [];
  const sender: CoreSender = {
    request: (method) => ({ id: sent.push(method), sending: { kind: "sent" } }),
    notify: (method) => {
      sent.push(method);
      return { kind: "sent" };
    },
    refuse: () => ({ kind: "sent" }),
  };
  const hop = new Hop(new CoreRelay(null), clock);
  hop.opened("main:1");
  hop.opened("w2:1");
  hop.onLink(0, { kind: "up", generation: 1, sender, peer: {}, attempts: 1 });
  return [hop, sent];
}
/** One whose link is not up yet. */
function waiting(): Hop {
  const hop = new Hop(new CoreRelay(null), new QpcClock(() => 7700n));
  hop.opened("main:1");
  return hop;
}

const request = (id: Id, method: string, params: unknown = {}) =>
  JSON.stringify({ jsonrpc: "2.0", id, method, params });
const note = (method: string, params: unknown = {}) => JSON.stringify({ jsonrpc: "2.0", method, params });
const LIST = request(1, "task.list");
/** A message of a page of the main window. That a new page hears of the link has a test of its own. */
const say = (hop: Hop, page: string, text: string) =>
  hop
    .receive(0, "main:1", FRAME, page, text)
    .filter((effect) => effect.kind !== "post" || !effect.text.includes('"method":"shell.coreLink"'));
const fromCore = (hop: Hop, message: Envelope) =>
  hop.onLink(0, { kind: "core", generation: 1, event: { kind: "message", message } });
const CHANGED: Envelope = { kind: "notification", method: "doc.changed", params: { revision: 7 } };
const navigation = { url: OURS, isMainFrame: true, isSameDocument: false };

interface Sent {
  id?: Id | null;
  method?: string;
  params?: { error?: ErrorObject; state?: string; revision?: number };
  result?: unknown;
  error?: { code: number; message: string; data: ErrorObject };
}
/** The messages that pages get. */
const posts = (effects: Effect[]) =>
  effects.flatMap((effect) => (effect.kind === "post" ? (JSON.parse(effect.text) as Sent) : []));
const post = (effects: Effect[]): Sent => {
  const [only, ...more] = posts(effects);
  assert.ok(only !== undefined && more.length === 0, JSON.stringify(effects).slice(0, 500));
  return only;
};
/** An effect in a few words: a post by its window and page, a line by its event, with the detail of its error. */
function words(effect: Effect): string {
  if (effect.kind === "load") return `load ${effect.label}`;
  if (effect.kind !== "log") return `${effect.kind} ${effect.label} ${effect.page}`;
  const { error } = effect.fields as { error?: ErrorObject };
  return error ? `${effect.event}: ${error.englishDetail}` : effect.event;
}
const told = (effects: Effect[]) => effects.map(words);
/** The fields of the only line of an event. */
function fields(effects: Effect[], event: string): Record<string, unknown> {
  const lines = effects.flatMap((effect) => (effect.kind === "log" && effect.event === event ? effect.fields : []));
  assert.equal(lines.length, 1, event);
  return lines[0] as Record<string, unknown>;
}

test("every method of the ui has a target and no other is passed on", () => {
  // The shell and core may speak to audio for a page; core and the shell own these messages.
  const own = ["engine.loadProject", "clock.describe", "audition.keepAlive", "transport.stopAll"];
  const expected = ({ name, route, diagnostic }: Method) => {
    const [from = "", to = from] = route.split("->");
    // Shell B serves no diagnostic method, also not those of shell A.
    if (from === "ui") return diagnostic ? "refused" : to === "shell" ? "shell" : "core";
    if (from.includes("shell") && to === "audio" && !own.includes(name)) return "core";
    return ["task.cancel", "task.list"].includes(name) ? "core" : "refused";
  };
  const counts = { shell: 0, core: 0, refused: 0 };
  for (const method of methods) {
    assert.equal(target(method.name), expected(method), `${method.name} (${method.route})`);
    counts[target(method.name)] += 1;
  }
  assert.deepEqual([counts.shell, counts.core], [2, 22]);
  for (const name of ["shell.unknown", "constructor", "doc.newTestProject"]) assert.equal(target(name), "refused");
});

test("every notification of core for the ui reaches the pages and no other", () => {
  const expected = methods.filter(({ name, route, notification }) => {
    const [from, to = ""] = route.split("->");
    // The shell makes its own.
    return name === "task.updated" || (notification && from !== "shell" && to.split(",").includes("ui"));
  });
  assert.deepEqual([...FROM_CORE].sort(), expected.map(({ name }) => name).sort());
});

test("a retired page gets nothing and its late batches are turned away", () => {
  const [hop, sent] = linked();
  say(hop, "p1", LIST);
  const delivered = (page: string) => {
    const effects = fromCore(hop, CHANGED);
    assert.deepEqual(told(effects), [`post main:1 ${page}`]);
    assert.deepEqual([post(effects).method, post(effects).params?.revision], ["doc.changed", 7]);
  };
  delivered("p1");
  assert.deepEqual(told(hop.navigationStarted("main:1", navigation)), ["page.replaced"]);
  assert.deepEqual(hop.navigationStarted("main:1", navigation), []);
  for (let n = 0; n < 2; n++) assert.deepEqual(fromCore(hop, CHANGED), []);
  assert.deepEqual(say(hop, "p1", LIST), []);
  assert.equal(sent.length, 1);
  const first = say(hop, "p2", LIST);
  assert.deepEqual(first, [
    { kind: "log", event: "page.notificationsMissed", fields: { view: "main:1", count: 2 } },
  ]);
  assert.equal(sent.length, 2);
  delivered("p2");
  // The count starts again, and the other window has its own.
  hop.navigationStarted("main:1", navigation);
  assert.deepEqual(say(hop, "p3", LIST), []);
  assert.equal(fields(hop.receive(0, "w2:1", FRAME, "q", LIST), "page.notificationsMissed").count, 4);
});

test("each page hears of the link at its start and at every change, and misses nothing of it", () => {
  const hop = waiting();
  hop.opened("w2:1");
  const sender: CoreSender = {
    request: () => ({ id: 1, sending: { kind: "sent" } }),
    notify: () => ({ kind: "sent" }),
    refuse: () => ({ kind: "sent" }),
  };
  /** What the pages get: the window, the page and the state. */
  const heard = (effects: Effect[]) =>
    effects.flatMap((effect) => {
      if (effect.kind !== "post") return [];
      const { method, params } = JSON.parse(effect.text) as Sent;
      return method === "shell.coreLink" ? `${effect.label} ${effect.page} ${params?.state}` : [];
    });
  const start = (label: string, page: string) => hop.receive(0, label, FRAME, page, request(1, "shell.qpcSync"));
  const down = { kind: "down", generation: 1, reason: "peerClosed", error: null, longestDelayMs: 0 } as const;

  // Before the first link, and before the answer to its first message.
  const first = start("main:1", "p1");
  assert.deepEqual(heard(first), ["main:1 p1 starting"]);
  assert.deepEqual(posts(first).map(({ id }) => id), [undefined, 1]);
  const [second] = hop.receive(0, "main:1", FRAME, "p1", request(2, "shell.qpcSync"));
  assert.ok(second !== undefined && heard([second]).length === 0, "only once");
  assert.deepEqual(heard(hop.onLink(0, { kind: "up", generation: 1, sender, peer: {}, attempts: 1 })), ["main:1 p1 up"]);
  assert.deepEqual(heard(start("w2:1", "q1")), ["w2:1 q1 up"]);
  assert.deepEqual(heard(hop.onLink(0, down)), ["main:1 p1 away", "w2:1 q1 away"]);
  // A new page while core is away. What its window was told without a page is not counted as missed.
  hop.navigationStarted("main:1", navigation);
  const error = { code: "C", params: {}, englishDetail: "no pipe" };
  const lost = hop.onLink(0, { kind: "unreachable", error, permanent: false, attempts: 1 });
  assert.deepEqual(heard(lost), ["w2:1 q1 away"]);
  const next = start("main:1", "p2");
  assert.deepEqual(told(next), ["post main:1 p2", "post main:1 p2"]);
  assert.deepEqual(posts(next)[0]?.params, { state: "away", error });
  const link = { state: "away", error: { code: "PROC_STAYS_OFF", params: {}, englishDetail: "core stays off" } };
  assert.deepEqual(posts(hop.coreStaysOff(link.error)).map(({ params }) => params), [link, link]);
});

test("a page that starts later hears what core last said of audio, and misses nothing of it", () => {
  const [hop] = linked();
  const tell = (method: string, params: unknown) => fromCore(hop, { kind: "notification", method, params });
  const engine = { state: "running", epoch: 1 };
  const transport = { seq: 1, state: "playing", frame: 0, epoch: 1, stops: 0 };
  assert.deepEqual([tell("engine.status", engine), tell("transport.stateChanged", transport)], [[], []], "no page");
  const first = hop.receive(0, "main:1", FRAME, "p", request(1, "shell.qpcSync"));
  assert.deepEqual(told(first), Array.from({ length: 4 }, () => "post main:1 p"));
  assert.deepEqual(
    posts(first).map(({ id, method, params }) => id ?? [method, params]),
    [["shell.coreLink", { state: "up" }], ["engine.status", engine], ["transport.stateChanged", transport], 1],
  );
});

test("only the current page may get answers", () => {
  const [hop] = linked();
  const answer = (label: string, page: string) => told(hop.answer(label, page, { kind: "response", id: 1, result: {} }));
  assert.deepEqual(answer("main:1", "p1"), ["page.answerDropped"]);
  say(hop, "p1", LIST);
  assert.deepEqual(answer("w2:1", "p1"), ["page.answerDropped"]);
  assert.deepEqual(answer("main:1", "p1"), ["post main:1 p1"]);
  say(hop, "p1", request("a", "task.list"));
  hop.navigationStarted("main:1", navigation);
  const late = fromCore(hop, { kind: "response", id: 2, result: { tasks: [] } });
  assert.deepEqual(late, [
    { kind: "log", event: "page.answerDropped", fields: { view: "main:1", page: "p1", id: "a" } },
  ]);
  say(hop, "p2", LIST);
  // A page that takes the window's place without a retirement ends the one before it too.
  say(hop, "p3", LIST);
  assert.deepEqual(answer("main:1", "p2"), ["page.answerDropped"]);
  assert.deepEqual(answer("main:1", "p3"), ["post main:1 p3"]);
});

test("each window gets its own answers and its own copy of a notification", () => {
  const [hop, sent] = linked();
  say(hop, "p", LIST);
  hop.receive(0, "w2:1", FRAME, "q", LIST);
  assert.deepEqual(told(fromCore(hop, CHANGED)), ["post main:1 p", "post w2:1 q"]);
  // Both pages asked with the id 1; core knows the requests by ids of its own.
  assert.deepEqual(sent, ["task.list", "task.list"]);
  const answered = (id: number) => fromCore(hop, { kind: "response", id, result: { tasks: [] } });
  const second = answered(2);
  assert.deepEqual([told(second), post(second).id], [["post w2:1 q"], 1]);
  assert.deepEqual(told(answered(1)), ["post main:1 p"]);
});

test("a notification too large for the page becomes a protocol error", () => {
  const [hop] = linked();
  say(hop, "p", LIST);
  const params = { key: "x".repeat(MAX_MESSAGE_BYTES), value: 1 };
  const effects = fromCore(hop, { kind: "notification", method: "settings.changed", params });
  assert.deepEqual(told(effects), ["page.messageDropped: outbound message exceeds maximum", "post main:1 p"]);
  const { view, error } = fields(effects, "page.messageDropped") as { view: string; error: ErrorObject };
  assert.deepEqual([view, error.code], ["main:1", TOO_LARGE]);
  assert.deepEqual(post(effects), { jsonrpc: "2.0", method: "session.protocolError", params: { error } });
});

test("a batch is handled once and in order", () => {
  const [hop, sent] = linked();
  const effects = [
    request(5, "shell.qpcSync"),
    request(6, "task.list"),
    note("preview.stop", { ownerToken: "o" }),
    request(7, "shell.qpcSync"),
    request(8, "doc.getSnapshot"),
  ].flatMap((text) => say(hop, "p1", text));
  assert.deepEqual(posts(effects).map(({ id }) => id), [5, 7]);
  assert.deepEqual(sent, ["task.list", "preview.stop", "doc.getSnapshot"]);
});

test("core gets a page's message with its params, also one that waited for the link", () => {
  const got: [string, unknown][] = [];
  const sender: CoreSender = {
    request: (method, params) => ({ id: got.push([method, params]), sending: { kind: "sent" } }),
    notify: (method, params) => {
      got.push([method, params]);
      return { kind: "sent" };
    },
    refuse: () => ({ kind: "sent" }),
  };
  const hop = waiting();
  say(hop, "p1", request(1, "settings.get", { key: "held" }));
  say(hop, "p1", note("preview.stop", { ownerToken: "held" }));
  hop.onLink(0, { kind: "up", generation: 1, sender, peer: {}, attempts: 1 });
  say(hop, "p1", request(2, "settings.get", { key: "at once" }));
  say(hop, "p1", note("preview.stop", { ownerToken: "at once" }));
  assert.deepEqual(got, [
    ["settings.get", { key: "held" }],
    ["preview.stop", { ownerToken: "held" }],
    ["settings.get", { key: "at once" }],
    ["preview.stop", { ownerToken: "at once" }],
  ]);
});

test("a new page starts over and the old one is turned away", () => {
  const [hop, sent] = linked();
  say(hop, "p0", LIST);
  const started = say(hop, "p1", LIST);
  assert.deepEqual(told(started), ["page.replaced"]);
  // A new page that speaks first is told without a reason. The counts and the ids are those of one page each.
  const { view, stats, ...more } = fields(started, "page.replaced") as { view: string; stats: SessionStatsResult };
  assert.deepEqual([view, more], ["main:1", {}]);
  assert.equal(stats.byMethod["task.list"]?.msgsIn, 1);
  assert.equal(sent.length, 2);
  assert.deepEqual(say(hop, "p0", LIST), []);
  assert.deepEqual(told(say(hop, "p1", LIST)), ["page.messageDropped: duplicate incoming request id"]);
  for (let n = 2; n < 40; n++) assert.deepEqual(told(say(hop, `p${n}`, LIST)), ["page.replaced"]);
  assert.equal(sent.length, 40);
  // A handful of former pages is remembered, not all of them: a late message is at most a reload or two old.
  for (const page of ["p31", "p35", "p38"]) assert.deepEqual(say(hop, page, LIST), [], page);
  assert.deepEqual(told(say(hop, "p30", LIST)), ["page.replaced"]);
  // What the page before left waiting for the link is given up.
  const held = waiting();
  say(held, "p0", LIST);
  assert.deepEqual(told(say(held, "p1", LIST)), ["page.replaced", "page.heldDropped"]);
});

test("the lines about a new page come before what its first message leads to", () => {
  const [hop] = linked();
  fromCore(hop, CHANGED);
  const ask = request(1, "shell.qpcSync");
  assert.deepEqual(told(say(hop, "p", ask)), ["page.notificationsMissed", "post main:1 p"]);
  assert.deepEqual(told(say(hop, "q", ask)), ["page.replaced", "post main:1 q"]);
});

test("malformed batches are refused without touching the page", () => {
  const [hop, sent] = linked();
  const refused = ["page.messageDropped: a message without a valid page id or without a text"];
  for (const [page, text] of [
    ["", LIST],
    ["p".repeat(65), LIST],
    [undefined, LIST],
    [7, LIST],
    [["p"], LIST],
    ["p", undefined],
    ["p", JSON.parse(LIST)],
    ["p", Buffer.from(LIST)],
  ] as const) {
    assert.deepEqual(told(hop.receive(0, "main:1", FRAME, page, text)), refused, `${String(page)} ${String(text)}`);
  }
  assert.equal(sent.length, 0);
  assert.deepEqual(fromCore(hop, CHANGED), [], "no page");
  const longest = "p".repeat(64);
  assert.deepEqual(told(say(hop, longest, LIST)), ["page.notificationsMissed"]);
  hop.receive(0, "main:1", FRAME, "", LIST);
  assert.deepEqual(told(fromCore(hop, CHANGED)), [`post main:1 ${longest}`]);
});

test("a message counts only from the main frame of a document of ours", () => {
  const [hop, sent] = linked();
  const dropped = (page: string) => {
    for (const frame of [
      null,
      { ...FRAME, detached: true },
      { ...FRAME, parent: FRAME },
      { ...FRAME, url: "" },
      { ...FRAME, url: "about:blank" },
      { ...FRAME, url: "https://app/index.html" },
      { ...FRAME, url: "utai-ui://other/index.html" },
    ]) {
      const effects = hop.receive(0, "main:1", frame, page, LIST);
      assert.deepEqual(told(effects), ["page.messageDropped: a message that is not from the page of the window"]);
      const error = { code: "IPC_FRAME_MALFORMED", params: { component: "ui" } };
      assert.partialDeepStrictEqual(fields(effects, "page.messageDropped"), { view: "main:1", error });
    }
  };
  dropped("p");
  assert.equal(sent.length, 0);
  // A page can change its path without a navigation.
  assert.deepEqual(told(hop.receive(0, "main:1", { ...FRAME, url: "utai-ui://app/other" }, "p", LIST)), [
    "post main:1 p",
  ]);
  assert.equal(sent.length, 1);
  // Such a message with a new id does not end the page that is there.
  dropped("x");
  assert.deepEqual(say(hop, "p", request(2, "task.list")), []);
  assert.equal(sent.length, 2);
});

test("an unknown window and a former page are ignored before anything else is looked at", () => {
  const [hop, sent] = linked();
  say(hop, "p1", LIST);
  say(hop, "p2", LIST);
  assert.deepEqual(hop.receive(0, "w3:1", null, undefined, undefined), []);
  assert.deepEqual(hop.receive(0, "main:1", null, "p1", undefined), []);
  // The shape comes before the sender.
  assert.deepEqual(told(hop.receive(0, "main:1", null, "p3", undefined)), [
    "page.messageDropped: a message without a valid page id or without a text",
  ]);
  assert.equal(sent.length, 2);
});

test("a page reads its own counters and no other message between processes", () => {
  const [hop, sent] = linked();
  hop.receive(0, "w2:1", FRAME, "q", LIST);
  const { result } = post(say(hop, "p", request(1, "session.stats")));
  const { byMethod } = result as SessionStatsResult;
  assert.deepEqual(Object.keys(byMethod).sort(), ["session.stats", "shell.coreLink"]);
  assert.equal(byMethod["session.stats"]?.msgsIn, 1);
  assert.deepEqual(say(hop, "p", request(2, "engine.counters")), []);
  assert.deepEqual(sent, ["task.list", "engine.counters"]);
  // These are known and well formed, and one of them would be for core in a diagnostic build of shell A.
  for (const [method, params] of [
    ["job.processes", {}],
    ["engine.describe", {}],
    ["doc.newTestProject", { template: "notes5000", seed: 1, params: {} }],
  ] as const) {
    const effects = say(hop, "p", request(3, method, params));
    assert.deepEqual(told(effects), ["post main:1 p"], method);
    const { id, error } = post(effects);
    assert.deepEqual([id, error?.code, error?.data.params], [3, -32601, { component: "shell", method }]);
  }
  assert.deepEqual(told(say(hop, "p", note("session.done"))), [
    "page.messageDropped: session.done is not a notification for the shell",
  ]);
  assert.equal(sent.length, 2);
});

test("a bad message is answered and does not stop the batch", () => {
  const [hop, sent] = linked();
  // The largest message that a page may send goes on, and one byte more does not.
  const sized = (id: Id, bytes: number) => {
    const empty = request(id, "settings.get", { key: "" });
    return request(id, "settings.get", { key: "k".repeat(bytes - empty.length) });
  };
  const effects = [
    request(1, "doc.getRange", { trackId: 5 }),
    String.raw`{"jsonrpc":"2.0","id":2,"method":"settings.get","params":{"key":"\ud83c"}}`,
    sized(3, MAX_MESSAGE_BYTES + 1),
    "not json",
    request(4, "no.suchMethod"),
    request(5, "task.list"),
    sized(6, MAX_MESSAGE_BYTES),
  ].flatMap((text) => say(hop, "p", text));
  const answers = posts(effects);
  assert.deepEqual(answers.map(({ id, error }) => [id, error?.code]), [
    [1, -32602],
    [null, -32700],
    [undefined, undefined],
    [null, -32700],
    [4, -32601],
  ]);
  // The faults are the page's, and a method that nobody has is the shell's to refuse.
  assert.deepEqual(answers.map(({ error }) => error?.data.params.component), ["ui", "ui", undefined, "ui", "shell"]);
  // The oversized message has no readable id; the page is told in a notification and its request times out.
  assert.equal(answers[2]?.method, "session.protocolError");
  assert.equal(answers[2]?.params?.error?.code, TOO_LARGE);
  assert.deepEqual(sent, ["task.list", "settings.get"]);
  // Each of the four that broke the protocol has its line in the page's window, behind the answer.
  const where = effects.map((effect) =>
    effect.kind === "log" ? fields([effect], "page.messageDropped").view : effect.kind,
  );
  assert.deepEqual(where, ["post", "main:1", "post", "main:1", "post", "main:1", "post", "main:1", "post"]);
  // An unknown notification is told once, and an error that belongs to no request not at all.
  const unknown = () => told(say(hop, "p", note("no.suchNote")));
  assert.deepEqual([unknown(), unknown()], [["page.messageDropped: unknown notification no.suchNote"], []]);
  const data = { code: "C", params: {}, englishDetail: "d" };
  const error = JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: 1, message: "d", data } });
  assert.deepEqual(say(hop, "p", error), []);
});

test("an answer too large for the page is replaced and its request released", () => {
  const [hop, sent] = linked();
  // The automatic answer to an unknown method repeats its name, so it does not fit where the request did.
  const effects = say(hop, "p", request(5, "x".repeat(MAX_MESSAGE_BYTES - 100)));
  assert.deepEqual(told(effects), ["page.messageDropped: outbound message exceeds maximum", "post main:1 p"]);
  assert.equal(fields(effects, "page.messageDropped").view, "main:1");
  const { id, error } = post(effects);
  assert.deepEqual([id, error?.code, error?.data.code], [5, -32603, TOO_LARGE]);
  // So does an answer of core that only fits under a short id.
  const long = "i".repeat(256);
  assert.deepEqual(say(hop, "p", request(long, "settings.get", { key: "k" })), []);
  const result = { value: "x".repeat(MAX_MESSAGE_BYTES - 100) };
  const late = fromCore(hop, { kind: "response", id: sent.length, result });
  assert.deepEqual([post(late).id, post(late).error?.code], [long, -32603]);
  // The ids are free again.
  for (const id of [5, long]) assert.deepEqual(say(hop, "p", request(id, "task.list")), []);
});

test("the page gets bare json and the traffic is counted", () => {
  let now = 7700n;
  const clock = new QpcClock(() => now);
  const [hop] = linked(clock);
  const asked = request(9, "task.list");
  say(hop, "p", asked);
  now = 9900n;
  const effects = fromCore(hop, { kind: "response", id: 1, result: { tasks: [] } });
  assert.deepEqual(post(effects), { jsonrpc: "2.0", id: 9, result: { tasks: [] } });
  const text = effects[0]?.kind === "post" ? effects[0].text : "";
  const again = hop.answer("main:1", "p", { kind: "response", id: 9, result: { tasks: [] } });
  assert.deepEqual(told(again), ["page.messageDropped: unknown reply id"], "a request has one answer");
  const { stats } = hop.closed("main:1");
  const row = { msgsIn: 1, bytesIn: asked.length, msgsOut: 1, bytesOut: text.length };
  assert.equal(stats?.sinceQpc, 77);
  assert.deepEqual(stats.byMethod["task.list"], { ...row, maxBytes: Math.max(asked.length, text.length) });
  assert.equal(stats.byMethod["shell.coreLink"]?.msgsOut, 1);
});

test("the start of a page counts in the ticks that the hello of core gives", () => {
  let now = 2_000_000_000_100n;
  const clock = new QpcClock(() => now);
  const [hop] = linked(clock);
  say(hop, "p", LIST);
  clock.frequency = 3_579_545;
  now += 1_000_000_000n;
  hop.receive(0, "w2:1", FRAME, "q", LIST);
  const since = (label: string) => hop.closed(label).stats?.sinceQpc;
  assert.deepEqual([since("main:1"), since("w2:1")], [7_159_090_000, 7_162_669_545]);
});

test("the shell answers with the counter of its machine", () => {
  let now = 123_456_700n;
  const [hop] = linked(new QpcClock(() => now));
  const result = { qpc: 1_234_567, qpcFrequency: 10_000_000 };
  assert.deepEqual(post(say(hop, "p", request("q", "shell.qpcSync"))), { jsonrpc: "2.0", id: "q", result });
  // It is read for each question.
  now += 1_000_000_000n;
  assert.deepEqual(post(say(hop, "p", request("r", "shell.qpcSync"))).result, { ...result, qpc: 11_234_567 });
});

test("a window is opened for a page only with a plain kind and small parameters", () => {
  const [hop] = linked();
  const open = (id: number, kind: string, params: unknown) =>
    say(hop, "p", request(id, "shell.openWindow", { kind, params }));
  for (const [kind, params, text] of [
    ["mixer", { n: 1 }, '{"n":1}'],
    ["a-Z0".padEnd(64, "9"), {}, "{}"],
    // The limit is 16 384 bytes; a euro sign has three.
    ["mixer", { n: `${"\u20ac".repeat(5458)}xx` }, `{"n":"${"\u20ac".repeat(5458)}xx"}`],
  ] as const) {
    const window = { kind, params: text };
    assert.deepEqual(open(1, kind, params), [{ kind: "openWindow", label: "main:1", page: "p", id: 1, window }]);
    const opened = { windowId: "w3", ownerToken: "t" };
    const answered = hop.answer("main:1", "p", { kind: "response", id: 1, result: opened });
    assert.deepEqual(post(answered).result, opened);
  }
  for (const [kind, params, detail] of [
    ["", {}, "invalid window kind"],
    ["a".repeat(65), {}, "invalid window kind"],
    ["a b", {}, "invalid window kind"],
    ["mixer\n", {}, "invalid window kind"],
    ["\u00e4", {}, "invalid window kind"],
    ["mixer", { n: `${"\u20ac".repeat(5458)}xxx` }, "window parameters are too large"],
  ] as const) {
    const data = { code: "IPC_FRAME_MALFORMED", params: { component: "ui" }, englishDetail: detail };
    assert.deepEqual(post(open(2, kind, params)).error, { code: 1, message: detail, data }, kind);
  }
});

test("a page ends when its window starts to show another document", () => {
  const hop = waiting();
  say(hop, "p", LIST);
  for (const elsewhere of [
    { ...navigation, isSameDocument: true },
    { ...navigation, isMainFrame: false },
    // Nothing comes of these: the first two are cancelled, another document of ours as any other, and the last is told
    // when it is there.
    { ...navigation, url: "https://example.com/" },
    { ...navigation, url: "utai-ui://app/other.html" },
    { ...navigation, url: "about:blank" },
  ]) {
    assert.deepEqual(hop.navigationStarted("main:1", elsewhere), [], JSON.stringify(elsewhere));
  }
  const ended = hop.navigationStarted("main:1", navigation);
  assert.deepEqual(told(ended), ["page.replaced", "page.heldDropped"]);
  const { view, reason, stats } = fields(ended, "page.replaced");
  assert.deepEqual([view, reason], ["main:1", "navigation"]);
  assert.equal((stats as SessionStatsResult).byMethod["task.list"]?.msgsIn, 1);
  assert.deepEqual(fields(ended, "page.heldDropped"), { view: "main:1", count: 1 });
  assert.deepEqual(hop.navigated("main:1", OURS), []);
});

test("a window that shows a foreign document gets its page again", () => {
  const hop = waiting();
  say(hop, "p", LIST);
  const blank = hop.navigated("main:1", "about:blank");
  assert.deepEqual(told(blank), ["page.replaced", "page.heldDropped", "window.navigationBlocked", "load main:1"]);
  assert.equal(fields(blank, "page.replaced").reason, "navigation");
  assert.deepEqual(fields(blank, "window.navigationBlocked"), { url: "about:blank" });
  assert.deepEqual(say(hop, "p", LIST), [], "the old page is a former one");
  // Also before a page of the window has spoken, and for another document of ours.
  for (const url of ["about:blank", "utai-ui://app/other.html"]) {
    assert.deepEqual(told(hop.navigated("main:1", url)), ["window.navigationBlocked", "load main:1"], url);
  }
});

test("a page ends with its renderer", () => {
  const hop = waiting();
  assert.deepEqual(hop.rendererGone("main:1"), []);
  say(hop, "p", LIST);
  const ended = hop.rendererGone("main:1");
  assert.deepEqual(told(ended), ["page.replaced", "page.heldDropped"]);
  assert.equal(fields(ended, "page.replaced").reason, "rendererGone");
  // A late message of that page does not bring it back, so the load of the page that follows ends nothing more.
  assert.deepEqual(say(hop, "p", LIST), []);
  assert.deepEqual(hop.navigationStarted("main:1", navigation), []);
});

test("the page of the main window hears once of each window that is lost, or the next page of it", () => {
  const [hop] = linked();
  const lost = (windowId: string) => ({ windowId, error: { code: "SHELL_WINDOW_FAILED", params: {}, englishDetail: "why" } });
  const names = (effects: Effect[]) =>
    posts(effects).flatMap(({ method, params }) => (method === "shell.windowLost" ? [(params as WindowLost).windowId] : []));
  hop.receive(0, "w2:1", FRAME, "other", LIST);
  // The main window has no page yet.
  const early = hop.windowLost(lost("w3"));
  assert.deepEqual([told(early), names(early)], [["window.lost: why"], []]);
  hop.windowLost(lost("w4"));
  assert.deepEqual(names(say(hop, "p", LIST)), ["w3", "w4"]);
  assert.deepEqual(names(hop.windowLost(lost("w5"))), ["w5"]);
  hop.rendererGone("main:1");
  assert.deepEqual(names(say(hop, "q", LIST)), []);

  // The page that asked for a window gets the answer. If it is gone, the main window hears that the window did not open.
  const [asked] = hop.receive(0, "w2:1", FRAME, "other", request(7, "shell.openWindow", { kind: "mixer", params: {} }));
  assert.ok(asked?.kind === "openWindow");
  const answered = hop.windowNotOpened(asked, lost("w6"));
  assert.deepEqual([post(answered).error?.data, fields(answered, "window.lost").window], [lost("w6").error, "w6"]);
  hop.rendererGone("w2:1");
  assert.deepEqual(names(hop.windowNotOpened(asked, lost("w7"))), ["w7"]);
});

test("a window that closes tells its counts and gets nothing more", () => {
  const [hop] = linked();
  for (let n = 0; n < 3; n++) fromCore(hop, CHANGED);
  assert.deepEqual(hop.closed("w2:1"), { effects: [], stats: null, missedNotifications: 3 });
  say(hop, "p", LIST);
  const { effects, stats, missedNotifications } = hop.closed("main:1");
  assert.deepEqual([effects, stats?.byMethod["task.list"]?.msgsIn, missedNotifications], [[], 1, 0]);
  assert.deepEqual(fromCore(hop, CHANGED), []);
  assert.deepEqual(say(hop, "p", LIST), []);
  assert.deepEqual(hop.navigated("main:1", "about:blank"), []);
  const late = fromCore(hop, { kind: "response", id: 1, result: { tasks: [] } });
  assert.deepEqual(told(late), ["page.answerDropped"]);
  // What its page left waiting for the link is given up, without a line about another document.
  const held = waiting();
  say(held, "p", LIST);
  assert.deepEqual(told(held.closed("main:1").effects), ["page.heldDropped"]);
});

test("an error of the link comes back to the page that asked, in the order of the lines", () => {
  const hop = waiting();
  say(hop, "p", LIST);
  const error = { code: "C", params: {}, englishDetail: "another version" };
  const effects = hop.onLink(0, { kind: "unreachable", error, permanent: true, attempts: 1 });
  assert.deepEqual(told(effects), ["core.unreachable: another version", "post main:1 p", "post main:1 p"]);
  const [link, answer] = posts(effects);
  assert.deepEqual([link?.method, link?.params?.error], ["shell.coreLink", error]);
  assert.deepEqual(answer?.error, { code: 1, message: "another version", data: error });
  assert.deepEqual(told(say(hop, "p", note("preview.stop", { ownerToken: "o" }))), [
    "page.messageDropped: another version",
  ]);
});

test("a message is held from the time when it came", () => {
  const hop = waiting();
  hop.receive(1000, "main:1", FRAME, "p", LIST);
  assert.deepEqual(hop.onLink(5999, { kind: "tick" }), []);
  const { error } = post(hop.onLink(6000, { kind: "tick" }));
  assert.equal(error?.message, "not sent: core was not reachable for 5000 ms");
});
