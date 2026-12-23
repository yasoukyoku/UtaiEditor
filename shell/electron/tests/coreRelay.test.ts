// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { CORE_AWAY_MS } from "../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject } from "../../../ui/src/generated/protocol/types.ts";
import type { CoreSender, Sending } from "../src/plain/connection.ts";
import { CoreRelay } from "../src/plain/coreRelay.ts";
import type { Action } from "../src/plain/coreRelay.ts";
import { rpcError } from "../src/plain/envelope.ts";
import type { Envelope, Id, RpcError } from "../src/plain/envelope.ts";
import type { LinkEvent } from "../src/plain/link.ts";

/** Records what the relay sends. */
class Fake implements CoreSender {
  readonly sent: string[] = [];
  /** What core got with each of them besides the name: the params, or the error of a refusal. */
  readonly params: unknown[] = [];
  next = 0;
  /** What becomes of each message. */
  fate: () => Sending = () => ({ kind: "sent" });

  request(method: string, params: unknown): { id: Id; sending: Sending } {
    const id = ++this.next;
    return { id, sending: this.#pass(`${method} ${id}`, params) };
  }
  notify(method: string, params: unknown): Sending {
    return this.#pass(method, params);
  }
  refuse(id: Id, error: RpcError): Sending {
    return this.#pass(`refuse ${id} ${error.code} ${error.data.code} ${error.data.params.component}`, error);
  }
  #pass(message: string, params: unknown): Sending {
    const sending = this.fate();
    if (sending.kind === "sent") {
      this.sent.push(message);
      this.params.push(params);
    }
    return sending;
  }
  /** From now on every message waits for room, with tickets from `ticket` on. */
  fill(ticket: number): void {
    this.fate = () => ({ kind: "waits", ticket: ticket++ });
  }
}

const request = (id: Id, method: string, params: unknown = {}) => ({ kind: "request", id, method, params }) as const;
const note = (method: string, params: unknown = {}) => ({ kind: "notification", method, params }) as const;
const failure = (code: string, params: ErrorObject["params"], englishDetail: string): ErrorObject =>
  ({ code, params: { component: "core", ...params }, englishDetail });
const gone = (detail: string) => failure("IPC_PEER_GONE", {}, detail);
const missing = (osError = 2) => failure("IPC_CONNECTION_FAILED", { os_error: osError }, "the pipe does not exist");
const noRoom = failure("IPC_TIMEOUT", { timeout_ms: 100 }, "not sent: the queue to core had no room");

const up = (generation: number, sender: CoreSender): LinkEvent =>
  ({ kind: "up", generation, sender, peer: { role: "core" }, attempts: 3 });
const down = (generation: number): LinkEvent =>
  ({ kind: "down", generation, reason: "peerClosed", error: null, longestDelayMs: 7 });
const fromCore = (message: Envelope, generation = 1): LinkEvent =>
  ({ kind: "core", generation, event: { kind: "message", message } });
const response = (generation: number, id: Id) => fromCore({ kind: "response", id, result: { n: id } }, generation);
const waited = (ticket: number, error: ErrorObject | null, generation = 1): LinkEvent =>
  ({ kind: "waited", generation, ticket, error });
const unreachable = (error: ErrorObject, permanent = false): LinkEvent =>
  ({ kind: "unreachable", error, permanent, attempts: 2 });
const TICK: LinkEvent = { kind: "tick" };
const FAILED = {
  kind: "failed",
  message: "TypeError: x is not a function",
  location: "connection.ts:1:2",
} as const satisfies LinkEvent;
/** What shell A tells when its link thread has failed. */
const LINK_FAILED = "the shell's link to core failed";
const NOT_SENT = `not sent: ${LINK_FAILED}`;

/** An action in a few words: an answer with "ok" or the code and the detail of its error, a line by its event. */
function words(action: Action): string {
  if (action.kind === "log") return action.event;
  const { message } = action;
  if (action.kind === "fanOut") return `all ${action.message.method}`;
  assert.ok(message.kind === "response" || message.kind === "error");
  const { code, englishDetail } = message.kind === "error" ? message.error.data : { code: "ok", englishDetail: "" };
  return `${action.label} ${action.page} ${JSON.stringify(message.id)} ${code} ${englishDetail}`.trimEnd();
}
const told = (actions: Action[]) => actions.map(words);
/** The fields of the only line of an event. */
function fields(actions: Action[], event: string): object {
  const lines = actions.filter((action) => action.kind === "log" && action.event === event);
  assert.equal(lines.length, 1, event);
  return lines[0]?.kind === "log" ? lines[0].fields : {};
}
function connected(): [CoreRelay, Fake] {
  const fake = new Fake();
  const relay = new CoreRelay(null);
  relay.onLink(0, up(1, fake));
  return [relay, fake];
}

test("an answer of core goes back to the page under the page s id", () => {
  const [relay, fake] = connected();
  assert.deepEqual(relay.onPage(0, "main:1", "p1", request(900, "doc.getSnapshot")), []);
  assert.deepEqual(relay.onPage(0, "w2:1", "p2", request(900, "task.list")), []);
  assert.deepEqual(fake.sent, ["doc.getSnapshot 1", "task.list 2"]);
  assert.deepEqual(relay.onLink(0, response(1, 2)), [
    { kind: "answer", label: "w2:1", page: "p2", message: { kind: "response", id: 900, result: { n: 2 } } },
  ]);
  assert.deepEqual(told(relay.onLink(0, response(1, 1))), ["main:1 p1 900 ok"]);
  // A second answer to the same id has no request any more.
  assert.deepEqual(relay.onLink(0, response(1, 1)), []);
  assert.deepEqual(fields(relay.onLink(0, down(1)), "core.lost"), {
    generation: 1,
    reason: "peerClosed",
    error: null,
    failedRequests: 0,
    orphanReplies: 1,
    protocolErrors: 0,
    evicted: 0,
    longestDelayMs: 7,
  });
});

test("an error of core passes unchanged", () => {
  const [relay] = connected();
  relay.onPage(0, "main:1", "p1", request("a", "doc.apply"));
  const error = rpcError(-32602, { code: "SOME_CODE", params: { n: 1 }, englishDetail: "bad edit" });
  assert.deepEqual(relay.onLink(0, fromCore({ kind: "error", id: 1, error })), [
    { kind: "answer", label: "main:1", page: "p1", message: { kind: "error", id: "a", error } },
  ]);
});

test("requests end with their connection only", () => {
  const [relay, fake] = connected();
  for (const id of [10, 20]) relay.onPage(0, "main:1", "p1", request(id, "doc.apply"));
  const lost = relay.onLink(0, down(1));
  const detail = "sent; core ended before answering (peerClosed); it may have been carried out";
  assert.deepEqual(told(lost), ["core.lost", ...[10, 20].map((id) => `main:1 p1 ${id} IPC_PEER_GONE ${detail}`)]);
  assert.deepEqual(lost[1], {
    kind: "answer",
    label: "main:1",
    page: "p1",
    message: { kind: "error", id: 10, error: { code: 1, message: detail, data: gone(detail) } },
  });
  // Ids start again at 1 on the next connection: its answers must not reach the old requests.
  fake.next = 0;
  relay.onLink(0, up(2, fake));
  relay.onPage(0, "main:1", "p2", request(11, "doc.apply"));
  assert.deepEqual(relay.onLink(0, down(1)), [], "an old end");
  assert.deepEqual(relay.onLink(0, response(1, 1)), [], "an old answer");
  assert.deepEqual(relay.onLink(0, response(2, 2)), []);
  assert.deepEqual(told(relay.onLink(0, response(2, 1))), ["main:1 p2 11 ok"]);
  const { failedRequests, orphanReplies } = fields(relay.onLink(0, down(2)), "core.lost") as Record<string, number>;
  assert.deepEqual([failedRequests, orphanReplies], [0, 1]);
});

test("requests wait for the link and go when it is up", () => {
  const fake = new Fake();
  const relay = new CoreRelay(null);
  assert.deepEqual(relay.onPage(1000, "main:1", "p1", request(1, "settings.get")), []);
  assert.deepEqual(relay.onLink(5999, TICK), []);
  const peer = { role: "core" };
  assert.deepEqual(relay.onLink(5999, up(1, fake)), [
    { kind: "log", event: "core.connected", fields: { generation: 1, attempts: 3, peer } },
  ]);
  assert.deepEqual(fake.sent, ["settings.get 1"]);
  assert.deepEqual(told(relay.onLink(5999, response(1, 1))), ["main:1 p1 1 ok"]);
});

test("core gets the params of a page s message, also of one that waited for the link", () => {
  const fake = new Fake();
  const relay = new CoreRelay(null);
  relay.onPage(0, "main:1", "p1", request(1, "settings.get", { key: "held" }));
  relay.onPage(0, "main:1", "p1", note("preview.stop", { ownerToken: "held" }));
  relay.onLink(0, up(1, fake));
  relay.onPage(0, "main:1", "p1", request(2, "settings.get", { key: "at once" }));
  relay.onPage(0, "main:1", "p1", note("preview.stop", { ownerToken: "at once" }));
  assert.deepEqual(fake.params, [{ key: "held" }, { ownerToken: "held" }, { key: "at once" }, { ownerToken: "at once" }]);
});

test("notifications wait with requests and keep their order", () => {
  const fake = new Fake();
  const relay = new CoreRelay(null);
  for (const message of [request(1, "settings.get"), note("preview.stop"), request(2, "task.list")]) {
    assert.deepEqual(relay.onPage(0, "main:1", "p1", message), []);
  }
  relay.onLink(0, up(1, fake));
  assert.deepEqual(fake.sent, ["settings.get 1", "preview.stop", "task.list 2"]);
  // They are gone with that: another connection does not get them again.
  relay.onLink(0, down(1));
  relay.onLink(0, up(2, fake));
  assert.equal(fake.sent.length, 3);
});

// Core gives up what waits in it for its start after the same time.
test("a message waits as long as the contract says", () => {
  const relay = new CoreRelay(null);
  relay.onPage(0, "main:1", "p1", note("preview.stop"));
  assert.deepEqual(relay.onLink(CORE_AWAY_MS - 1, TICK), []);
  assert.deepEqual(told(relay.onLink(CORE_AWAY_MS, TICK)), ["page.messageDropped"]);
});

test("a held notification is dropped when its time is up or the cause is permanent", () => {
  const relay = new CoreRelay(null);
  relay.onPage(0, "main:1", "p1", note("preview.stop"));
  const late = relay.onLink(5000, TICK);
  assert.deepEqual(told(late), ["page.messageDropped"]);
  const error = gone("not sent: core was not reachable for 5000 ms");
  assert.deepEqual(fields(late, "page.messageDropped"), { view: "main:1", method: "preview.stop", error });
  relay.onPage(5000, "main:1", "p1", note("preview.stop"));
  const refused = relay.onLink(5000, unreachable(missing(5), true));
  assert.deepEqual(told(refused), ["core.unreachable", "page.messageDropped"]);
  assert.deepEqual(fields(refused, "page.messageDropped"), {
    view: "main:1",
    method: "preview.stop",
    error: missing(5),
  });
  assert.deepEqual(relay.onLink(50_000, TICK), []);
});

test("the held messages of a page that ended are given up", () => {
  const fake = new Fake();
  const relay = new CoreRelay(null);
  relay.onPage(0, "main:1", "p1", request(1, "settings.get"));
  relay.onPage(0, "main:1", "p1", note("preview.stop"));
  relay.onPage(0, "w2:1", "p2", request(1, "task.list"));
  const line = { kind: "log", event: "page.heldDropped", fields: { view: "main:1", count: 2 } };
  for (const [label, page] of [["main:1", "p2"], ["w2:1", "p1"]] as const) {
    assert.deepEqual(relay.pageEnded(label, page), [], "another page");
  }
  assert.deepEqual(relay.pageEnded("main:1", "p1"), [line]);
  assert.deepEqual(relay.pageEnded("main:1", "p1"), []);
  relay.onLink(0, up(1, fake));
  assert.deepEqual(fake.sent, ["task.list 1"]);
});

test("a request waits for the link no longer than its limit", () => {
  const relay = new CoreRelay(null);
  relay.onPage(100.25, "main:1", "p1", request(1, "settings.get"));
  relay.onPage(100.5, "main:1", "p1", request(2, "settings.get"));
  relay.onPage(101, "main:1", "p1", request(3, "settings.get"));
  relay.onLink(200, unreachable(missing()));
  assert.deepEqual(relay.onLink(5100, TICK), []);
  // All whose time is over go at once, and only those.
  const expired = (id: number) =>
    `main:1 p1 ${id} IPC_PEER_GONE not sent: core was not reachable for 5000 ms: the pipe does not exist`;
  assert.deepEqual(told(relay.onLink(5100.5, TICK)), [expired(1), expired(2)]);
  // The cause that is told is the last one. Also when nothing but another message tells that the time is over, and
  // before that one is looked at.
  relay.onLink(5100.5, unreachable(failure("IPC_TIMEOUT", { timeout_ms: 250 }, "pipe connect deadline exceeded")));
  assert.deepEqual(told(relay.onPage(5200, "main:1", "p1", request(4, "settings.get"))), [
    "main:1 p1 3 IPC_PEER_GONE not sent: core was not reachable for 5099 ms: pipe connect deadline exceeded",
  ]);
  const fake = new Fake();
  assert.deepEqual(told(relay.onLink(10_200, up(1, fake))), [
    "main:1 p1 4 IPC_PEER_GONE not sent: core was not reachable for 5000 ms: pipe connect deadline exceeded",
    "core.connected",
  ]);
  assert.deepEqual(fake.sent, []);
  // After a connection the last cause is the one that ended it.
  relay.onLink(10_200, { kind: "down", generation: 1, reason: "io", error: gone("reset"), longestDelayMs: 0 });
  relay.onPage(10_200, "main:1", "p1", request(4, "settings.get"));
  assert.deepEqual(told(relay.onLink(15_200, TICK)), [
    "main:1 p1 4 IPC_PEER_GONE not sent: core was not reachable for 5000 ms: reset",
  ]);
});

test("a permanent cause is the answer itself", () => {
  const relay = new CoreRelay(null);
  relay.onPage(0, "main:1", "p1", request(1, "settings.get"));
  // It is the last cause that counts.
  relay.onLink(0, unreachable(missing()));
  const refused = failure("PROTOCOL_VERSION_MISMATCH", {}, "another version");
  const held = relay.onLink(0, unreachable(refused, true));
  assert.deepEqual(told(held), ["core.unreachable", "main:1 p1 1 PROTOCOL_VERSION_MISMATCH another version"]);
  const answer = { kind: "error", id: 1, error: rpcError(1, refused) };
  assert.deepEqual(held[1], { kind: "answer", label: "main:1", page: "p1", message: answer });
  assert.deepEqual(told(relay.onPage(0, "main:1", "p1", request(2, "settings.get"))), [
    "main:1 p1 2 PROTOCOL_VERSION_MISMATCH another version",
  ]);
  // A cause that may pass lets messages wait again.
  relay.onLink(0, unreachable(missing()));
  assert.deepEqual(relay.onPage(0, "main:1", "p1", request(3, "settings.get")), []);
});

test("without a link a request gets its answer at once", () => {
  const relay = new CoreRelay("UTAI_RUN_ID is not set");
  const detail = "not sent: no core is configured (UTAI_RUN_ID is not set)";
  assert.deepEqual(told(relay.onPage(0, "main:1", "p1", request(1, "settings.get"))), [
    `main:1 p1 1 IPC_PEER_GONE ${detail}`,
  ]);
  const dropped = relay.onPage(0, "main:1", "p1", note("preview.stop"));
  assert.deepEqual(fields(dropped, "page.messageDropped"), {
    view: "main:1",
    method: "preview.stop",
    error: gone(detail),
  });
});

test("a message that finds no room gets a real wait in its answer", () => {
  const [relay, fake] = connected();
  relay.onPage(0, "main:1", "p1", request(1, "doc.apply"));
  fake.fill(40);
  const messages = [request(2, "doc.apply"), note("preview.stop"), request(3, "task.list"), request(4, "task.list")];
  for (const message of messages) assert.deepEqual(relay.onPage(0, "main:1", "p1", message), []);
  // The answers of core go on meanwhile, and the refusal of a request of core waits too.
  assert.deepEqual(told(relay.onLink(50, response(1, 1))), ["main:1 p1 1 ok"]);
  assert.deepEqual(told(relay.onLink(50, fromCore(request(7, "doc.apply")))), ["core.requestRefused"]);
  assert.deepEqual(relay.onLink(100, waited(40, noRoom)), [
    { kind: "answer", label: "main:1", page: "p1", message: { kind: "error", id: 2, error: rpcError(1, noRoom) } },
  ]);
  assert.deepEqual(relay.onLink(100, waited(41, noRoom)), [
    { kind: "log", event: "core.notSent", fields: { view: "main:1", method: "preview.stop", error: noRoom } },
  ]);
  assert.deepEqual(relay.onLink(100, waited(42, null)), []);
  // A connection that ends has not sent what still waits, and says so before its end.
  const ended = gone("not sent: the connection to core has ended (the peer closed the pipe)");
  assert.deepEqual(told(relay.onLink(101, waited(43, ended))), [`main:1 p1 4 IPC_PEER_GONE ${ended.englishDetail}`]);
  assert.deepEqual(relay.onLink(101, waited(44, ended)), [
    { kind: "log", event: "core.notSent", fields: { method: "doc.apply", error: ended } },
  ]);
  assert.deepEqual(told(relay.onLink(101, down(1))), [
    "core.lost",
    "main:1 p1 3 IPC_PEER_GONE sent; core ended before answering (peerClosed); it may have been carried out",
  ]);
});

test("a message that the connection refuses is told and the next one goes out", () => {
  const [relay, fake] = connected();
  for (const error of [
    failure("IPC_MESSAGE_TOO_LARGE", {}, "outbound message exceeds maximum"),
    gone("not sent: the connection to core has ended (the write failed)"),
  ]) {
    fake.fate = () => ({ kind: "refused", error });
    assert.deepEqual(told(relay.onPage(0, "main:1", "p1", request(1, "task.list"))), [
      `main:1 p1 1 ${error.code} ${error.englishDetail}`,
    ]);
    const notified = relay.onPage(0, "main:1", "p1", note("preview.stop"));
    assert.deepEqual(told(notified), ["core.notSent"]);
    assert.deepEqual(fields(notified, "core.notSent"), { view: "main:1", method: "preview.stop", error });
    // The refusal of a request of core belongs to no window.
    const asked = relay.onLink(0, fromCore(request(4, "doc.apply")));
    assert.deepEqual(told(asked), ["core.requestRefused", "core.notSent"]);
    assert.deepEqual(fields(asked, "core.notSent"), { method: "doc.apply", error });
  }
  fake.fate = () => ({ kind: "sent" });
  assert.deepEqual(relay.onPage(0, "main:1", "p1", request(2, "task.list")), []);
  assert.deepEqual(told(relay.onLink(0, response(1, fake.next))), ["main:1 p1 2 ok"]);
});

test("held messages that core does not take are told after the line about the connection", () => {
  const hold = () => {
    const relay = new CoreRelay(null);
    relay.onPage(0, "main:1", "p1", request(1, "doc.apply"));
    relay.onPage(0, "main:1", "p1", note("preview.stop"));
    return relay;
  };
  const refused = ({ code, englishDetail }: ErrorObject) => [`main:1 p1 1 ${code} ${englishDetail}`, "core.notSent"];
  const fake = new Fake();
  const tooLarge = failure("IPC_MESSAGE_TOO_LARGE", {}, "outbound message exceeds maximum");
  fake.fate = () => ({ kind: "refused", error: tooLarge });
  const atOnce = hold().onLink(0, up(1, fake));
  assert.deepEqual(told(atOnce), ["core.connected", ...refused(tooLarge)]);
  assert.deepEqual(fields(atOnce, "core.notSent"), { view: "main:1", method: "preview.stop", error: tooLarge });
  // The same when they wait for room in vain.
  fake.fill(1);
  const relay = hold();
  assert.deepEqual(told(relay.onLink(0, up(1, fake))), ["core.connected"]);
  const late = [waited(1, noRoom), waited(2, noRoom)].flatMap((event) => relay.onLink(100, event));
  assert.deepEqual(told(late), refused(noRoom));
  assert.deepEqual(fields(late, "core.notSent"), { view: "main:1", method: "preview.stop", error: noRoom });
});

test("a message that waits for room goes out also when its page has ended", () => {
  const [relay, fake] = connected();
  fake.fill(1);
  relay.onPage(0, "main:1", "p1", request(1, "doc.apply"));
  // It is on its way like a request at core: nobody can take it back, so it is not told as given up.
  assert.deepEqual(relay.pageEnded("main:1", "p1"), []);
  assert.deepEqual(relay.onLink(1, waited(1, null)), []);
  assert.deepEqual(told(relay.onLink(2, response(1, 1))), ["main:1 p1 1 ok"]);
});

test("at the cap the oldest request is given up", () => {
  const fake = new Fake();
  const relay = new CoreRelay(null);
  // The oldest one waited for the link, and its age counts from when it came.
  relay.onPage(0, "main:1", "p1", request(0, "task.list"));
  relay.onLink(1000, up(1, fake));
  for (let n = 1; n < 1024; n++) {
    assert.deepEqual(relay.onPage(1000 + n, "main:1", "p1", request(n, "task.list")), []);
  }
  // A request that cannot be sent takes no place, so nothing is given up for it.
  fake.fate = () => ({ kind: "refused", error: noRoom });
  const refused = `IPC_TIMEOUT ${noRoom.englishDetail}`;
  assert.deepEqual(told(relay.onPage(6000, "main:1", "p1", request(-2, "task.list"))), [`main:1 p1 -2 ${refused}`]);
  fake.fill(1);
  for (const id of [-3, -4]) assert.deepEqual(relay.onPage(6000, "main:1", "p1", request(id, "task.list")), []);
  assert.deepEqual(told(relay.onLink(6100, waited(1, noRoom))), [`main:1 p1 -3 ${refused}`]);
  const evicted = relay.onLink(6100.5, waited(2, null));
  const detail = "core did not answer within 6100 ms; the shell gave the request up to make room";
  assert.deepEqual(told(evicted), ["core.evicted", `main:1 p1 0 IPC_TIMEOUT ${detail}`]);
  assert.deepEqual(fields(evicted, "core.evicted"), { method: "task.list", ageMs: 6100 });
  const answer = evicted[1];
  assert.ok(answer?.kind === "answer" && answer.message.kind === "error");
  assert.deepEqual(answer.message.error, rpcError(1, failure("IPC_TIMEOUT", { timeout_ms: 6100 }, detail)));
  fake.fate = () => ({ kind: "sent" });
  assert.deepEqual(told(relay.onPage(6101, "main:1", "p1", request(-1, "task.list")))[0], "core.evicted");
  // An answer makes room again, and the late one to a request that was given up finds none.
  assert.deepEqual(relay.onLink(6102, response(1, 1)), []);
  assert.deepEqual(told(relay.onLink(6102, response(1, 3))), ["main:1 p1 2 ok"]);
  assert.deepEqual(relay.onPage(6103, "main:1", "p1", request(-5, "task.list")), []);
  const counts = fields(relay.onLink(6104, down(1)), "core.lost") as Record<string, number>;
  assert.deepEqual([counts.failedRequests, counts.orphanReplies, counts.evicted], [1024, 1, 2]);
});

test("core s notifications for pages go to every page and others are logged once", () => {
  const [relay, fake] = connected();
  const changed = note("transport.stateChanged", { seq: 1 });
  assert.deepEqual(relay.onLink(0, fromCore(changed)), [{ kind: "fanOut", message: changed }]);
  const shutdown = relay.onLink(0, fromCore(note("session.shutdown")));
  assert.deepEqual(fields(shutdown, "core.notificationDropped"), { method: "session.shutdown" });
  assert.deepEqual(relay.onLink(0, fromCore(note("session.shutdown"))), []);
  assert.deepEqual(told(relay.onLink(0, fromCore(note("session.done")))), ["core.notificationDropped"]);
  // Every report of a message that core could not take is logged.
  for (let n = 0; n < 2; n++) {
    const report = relay.onLink(0, fromCore(note("session.protocolError", { error: noRoom })));
    assert.deepEqual(fields(report, "core.protocolError"), { error: noRoom });
  }
  const asked = relay.onLink(0, fromCore(request(5, "doc.apply")));
  assert.deepEqual(told(asked), ["core.requestRefused"]);
  assert.deepEqual(fields(asked, "core.requestRefused"), { method: "doc.apply" });
  assert.deepEqual(fake.sent, ["refuse 5 -32601 IPC_METHOD_NOT_FOUND shell"]);
  // Once a run, not once a connection.
  relay.onLink(0, down(1));
  relay.onLink(0, up(2, fake));
  assert.deepEqual(relay.onLink(0, fromCore(note("session.shutdown"), 2)), []);
});

test("unreachable is logged at the start on a new cause and then seldom", () => {
  // Whether or not the next attempt would meet it too.
  for (const permanent of [false, true]) {
    const relay = new CoreRelay(null);
    const attempt = (now: number) => relay.onLink(now, unreachable(missing(), permanent));
    assert.deepEqual(fields(attempt(0), "core.unreachable"), { error: missing(), permanent, attempts: 2 });
    assert.deepEqual(attempt(9_999), []);
    // The same cause at each attempt: once more when the quiet time is over, which then starts again.
    const logged: number[] = [];
    for (let now = 10_000; now <= 30_000; now += 1000) if (attempt(now).length > 0) logged.push(now);
    assert.deepEqual(logged, [10_000, 20_000, 30_000], `permanent: ${permanent}`);
    // After a connection the same cause is news.
    relay.onLink(30_000, up(1, new Fake()));
    relay.onLink(30_000, down(1));
    assert.deepEqual(told(attempt(30_000)), ["core.unreachable"], `permanent: ${permanent}`);
  }
  // Another cause is logged at once, whatever part of it differs: the code, the parameters alone, the detail alone, or
  // whether the next attempt would meet it too.
  const relay = new CoreRelay(null);
  relay.onLink(0, unreachable(missing()));
  for (const [n, event] of [
    unreachable(gone("closed in the handshake")),
    unreachable(gone("the read failed")),
    unreachable(gone("the read failed"), true),
    unreachable(missing()),
    unreachable(missing(231)),
  ].entries()) {
    assert.deepEqual(told(relay.onLink(1 + n, event)), ["core.unreachable"], `cause ${n}`);
  }
  assert.deepEqual(relay.onLink(10_004, unreachable(missing(231))), []);
});

test("core s diagnostics are counted and logged within bounds", () => {
  const [relay, fake] = connected();
  for (const id of [1, 2]) relay.onPage(0, "main:1", "p1", request(id, "task.list"));
  let generation = 1;
  const core = (event: Extract<LinkEvent, { kind: "core" }>["event"]) =>
    relay.onLink(0, { kind: "core", generation, event });
  const error: ErrorObject = { code: "IPC_FRAME_MALFORMED", params: { component: "shell" }, englishDetail: "bad frame" };
  const unanswerable = core({ kind: "message", message: { kind: "error", id: null, error: rpcError(-32600, error) } });
  assert.deepEqual(fields(unanswerable, "core.protocolError"), { error });
  assert.deepEqual(fields(core({ kind: "protocolError", error }), "core.protocolError"), { error });
  // Core could not take a message of ours: that counts too, and the request that it belonged to waits on.
  const report = core({ kind: "message", message: note("session.protocolError", { error }) });
  assert.deepEqual(fields(report, "core.protocolError"), { error });
  // An answer with an error is no fault of the protocol.
  const answered = core({ kind: "message", message: { kind: "error", id: 2, error: rpcError(1, error) } });
  assert.deepEqual(told(answered), ["main:1 p1 2 IPC_FRAME_MALFORMED bad frame"]);
  const unknown = (first: boolean) => core({ kind: "unknownNotification", method: "x.new", first });
  assert.deepEqual(fields(unknown(true), "core.notificationDropped"), { method: "x.new", known: false });
  assert.deepEqual(unknown(false), []);
  const clock = () => core({ kind: "clock", record: new Uint8Array(128) });
  assert.deepEqual(clock(), [{ kind: "log", event: "core.clockDropped", fields: {} }]);
  assert.deepEqual(clock(), []);
  const lost = () => fields(relay.onLink(0, down(generation)), "core.lost") as Record<string, number>;
  const { failedRequests, protocolErrors } = lost();
  assert.deepEqual([failedRequests, protocolErrors], [1, 3]);
  // Each connection has its own count, but the clock record is told once a run.
  generation = 2;
  relay.onLink(0, up(generation, fake));
  assert.deepEqual(clock(), []);
  assert.equal(lost().protocolErrors, 0);
});

test("a page s notification goes out while up and a failed send is logged", () => {
  const [relay, fake] = connected();
  assert.deepEqual(relay.onPage(0, "main:1", "p1", note("preview.stop")), []);
  assert.deepEqual(fake.sent, ["preview.stop"]);
  fake.fate = () => ({ kind: "refused", error: noRoom });
  assert.deepEqual(relay.onPage(0, "main:1", "p1", note("preview.stop")), [
    { kind: "log", event: "core.notSent", fields: { view: "main:1", method: "preview.stop", error: noRoom } },
  ]);
});

test("a failure of the link answers the requests at core, ends what waits for room, and is the link's last word", () => {
  const [relay, fake] = connected();
  relay.onPage(0, "main:1", "p1", request(1, "task.list"));
  relay.onPage(1, "w2:1", "p2", request(2, "doc.apply"));
  fake.fill(40);
  relay.onPage(2, "main:1", "p1", request(3, "task.list"));
  relay.onPage(2, "main:1", "p1", note("preview.stop"));
  assert.deepEqual(told(relay.onLink(2, fromCore(request(7, "doc.apply")))), ["core.requestRefused"]);
  const failed = relay.onLink(3, FAILED);
  assert.deepEqual(told(failed), [
    "core.linkFailed",
    `main:1 p1 1 IPC_PEER_GONE ${LINK_FAILED}`,
    `w2:1 p2 2 IPC_PEER_GONE ${LINK_FAILED}`,
    `main:1 p1 3 IPC_PEER_GONE ${NOT_SENT}`,
    "core.notSent",
    "core.notSent",
  ]);
  assert.deepEqual(fields(failed, "core.linkFailed"), { message: FAILED.message, location: FAILED.location });
  const notSent = (about: object) => ({
    kind: "log",
    event: "core.notSent",
    fields: { ...about, error: gone(NOT_SENT) },
  });
  assert.deepEqual(failed.slice(4), [
    notSent({ view: "main:1", method: "preview.stop" }),
    notSent({ method: "doc.apply" }),
  ]);
  // From now on a message for core ends at once, and nothing that the link still tells counts.
  assert.deepEqual(told(relay.onPage(4, "main:1", "p1", request(4, "task.list"))), [
    `main:1 p1 4 IPC_PEER_GONE ${NOT_SENT}`,
  ]);
  const dropped = relay.onPage(4, "main:1", "p1", note("preview.stop"));
  const error = gone(NOT_SENT);
  assert.deepEqual(fields(dropped, "page.messageDropped"), { view: "main:1", method: "preview.stop", error });
  for (const event of [waited(40, null), response(1, 1), down(1), up(2, fake), unreachable(missing()), TICK, FAILED]) {
    assert.deepEqual(relay.onLink(10_000, event), [], event.kind);
  }
  assert.equal(fake.sent.length, 2);
  assert.equal(relay.stop(), null);
});

test("a failure of the link while it is not up ends the held messages as not sent", () => {
  const relay = new CoreRelay(null);
  relay.onPage(0, "main:1", "p1", request(1, "settings.get"));
  relay.onPage(0, "main:1", "p1", note("preview.stop"));
  relay.onPage(0, "w2:1", "p2", request(2, "task.list"));
  const failed = relay.onLink(1, FAILED);
  assert.deepEqual(told(failed), [
    "core.linkFailed",
    `main:1 p1 1 IPC_PEER_GONE ${NOT_SENT}`,
    "page.messageDropped",
    `w2:1 p2 2 IPC_PEER_GONE ${NOT_SENT}`,
  ]);
  const error = gone(NOT_SENT);
  assert.deepEqual(fields(failed, "page.messageDropped"), { view: "main:1", method: "preview.stop", error });
  // A late connection is not taken, and nothing waits for one.
  const fake = new Fake();
  assert.deepEqual(relay.onLink(2, up(1, fake)), []);
  assert.deepEqual(told(relay.onPage(3, "main:1", "p1", request(3, "settings.get"))), [
    `main:1 p1 3 IPC_PEER_GONE ${NOT_SENT}`,
  ]);
  assert.deepEqual([fake.sent, relay.onLink(10_000, TICK)], [[], []]);
});

test("after a stop nothing counts", () => {
  const [relay, fake] = connected();
  relay.onPage(0, "main:1", "p1", request(1, "task.list"));
  fake.fill(1);
  relay.onPage(0, "main:1", "p1", request(2, "task.list"));
  assert.equal(relay.stop(), 1);
  for (const event of [waited(1, noRoom), response(1, 1), down(1), up(2, fake), unreachable(missing()), TICK]) {
    assert.deepEqual(relay.onLink(0, event), [], event.kind);
  }
  assert.equal(relay.stop(), null);
  const connecting = new CoreRelay(null);
  connecting.onPage(0, "main:1", "p1", request(1, "task.list"));
  assert.equal(connecting.stop(), null);
  // What was held has no answer either.
  assert.deepEqual(told(connecting.onPage(9000, "main:1", "p1", request(2, "task.list"))), [
    "main:1 p1 2 IPC_PEER_GONE not sent: no core is configured (the shell is closing)",
  ]);
});
