// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { Outbox, UNDER_WAY } from "../src/plain/outbox.ts";

/** An outbox whose main takes a message only when the test says so. */
function held() {
  const delivered: string[] = [];
  const answers: { take: () => void; refuse: (error: Error) => void }[] = [];
  const outbox = new Outbox(
    (message) =>
      new Promise<void>((take, refuse) => {
        delivered.push(message);
        answers.push({ take, refuse });
      }),
  );
  return { outbox, delivered, answers };
}

const turns = async (count = 3) => {
  for (let turn = 0; turn < count; turn++) await new Promise((resolve) => setImmediate(resolve));
};
const range = (count: number) => Array.from({ length: count }, (_, index) => String(index));

test("only so many messages are on their way, and the next goes when main has taken one", async () => {
  const { outbox, delivered, answers } = held();
  const taken: string[] = [];
  for (const message of range(UNDER_WAY + 3)) void outbox.send(message).then(() => taken.push(message));
  assert.deepEqual(delivered, range(UNDER_WAY), "the call itself hands over the first ones");
  answers[1]?.take();
  await turns();
  assert.deepEqual(delivered, range(UNDER_WAY + 1));
  assert.deepEqual(taken, ["1"], "a call resolves when its message is taken");
  for (const answer of answers) answer.take();
  await turns();
  assert.deepEqual(delivered, range(UNDER_WAY + 3), "in the order of the calls");
});

test("at most 16 messages of a page are on their way to main", () => {
  const { outbox, delivered } = held();
  for (const message of range(40)) void outbox.send(message);
  // The number of the design and not the constant, which the other tests follow whatever it is.
  assert.equal(delivered.length, 16);
});

test("a message that the page sends while it is asked about another waits its turn, at any depth", async () => {
  const { outbox, delivered, answers } = held();
  const again = range(50).map((message) => `again ${message}`);
  // Asked whether a message is withdrawn, the page sends the next one.
  const sendFrom = (at: number): Promise<void> =>
    outbox.send(again[at] as string, () => {
      if (at + 1 < again.length) void sendFrom(at + 1);
      return false;
    });
  for (const message of range(UNDER_WAY - 1)) void outbox.send(message);
  void sendFrom(0);
  let taken = 0;
  for (;;) {
    assert.ok(delivered.length - taken <= UNDER_WAY, `${delivered.length - taken} on their way`);
    if (taken === delivered.length) break;
    answers[taken++]?.take();
    await turns(1);
  }
  assert.deepEqual(delivered, [...range(UNDER_WAY - 1), ...again]);
});

test("a message withdrawn while it waits is not sent, and one withdrawn when it has gone is sent all the same", async () => {
  const { outbox, delivered, answers } = held();
  for (const message of range(UNDER_WAY)) void outbox.send(message, () => false);
  let gone = false;
  const late = outbox.send("late", () => gone);
  const waiting = outbox.send("withdrawn", () => true);
  const after = outbox.send("after");
  answers[0]?.take();
  await turns();
  assert.deepEqual(delivered.slice(UNDER_WAY), ["late"]);
  gone = true;
  const refused = assert.rejects(waiting, /withdrawn before it was sent/);
  answers[1]?.take();
  await turns();
  await refused;
  assert.deepEqual(delivered.slice(UNDER_WAY), ["late", "after"]);
  for (const answer of answers) answer.take();
  await late;
  await after;
});

test("whether a message is withdrawn is asked when its turn comes, not when it is sent", async () => {
  const { outbox, delivered, answers } = held();
  for (const message of range(UNDER_WAY)) void outbox.send(message);
  let gone = false;
  const outcome = outbox.send("late", () => gone).then(() => "taken", (error: Error) => error.message);
  // As a request whose time runs out while it waits behind the others.
  gone = true;
  answers[0]?.take();
  await turns();
  assert.deepEqual(delivered.slice(UNDER_WAY), []);
  assert.equal(await outcome, "the message was withdrawn before it was sent");
});

test("a page that is gone cannot say whether a message is withdrawn, so it is not sent", async () => {
  const { outbox, delivered } = held();
  const failed = outbox.send("1", () => {
    throw new Error("the context is gone");
  });
  await assert.rejects(failed, /withdrawn/);
  assert.deepEqual(delivered, []);
});

test("a message that main does not take fails its call and frees its place", async () => {
  const { outbox, delivered, answers } = held();
  const calls = range(UNDER_WAY + 1).map((message) => outbox.send(message));
  const lost = new Error("the window is gone");
  answers[0]?.refuse(lost);
  await assert.rejects(calls[0] as Promise<void>, lost);
  await turns();
  assert.equal(delivered.length, UNDER_WAY + 1);
});

test("a long run of messages goes through in order, also after the queue drops its front", async () => {
  const delivered: string[] = [];
  const outbox = new Outbox(async (message) => void delivered.push(message));
  const messages = range(5000);
  await Promise.all(messages.map((message) => outbox.send(message)));
  assert.deepEqual(delivered, messages);
  await outbox.send("again");
  assert.equal(delivered.at(-1), "again");
});

test("the queue lets go of what it has handed over", async () => {
  const { outbox, delivered, answers } = held();
  const count = 10_000;
  const calls = range(count).map((message) => outbox.send(message));
  assert.equal(outbox.size, count - UNDER_WAY, "those that wait; the first ones went at once");
  let taken = 0;
  while (taken < count) {
    while (taken < delivered.length) answers[taken++]?.take();
    await turns(1);
    const waiting = count - delivered.length;
    // It drops its front once that holds 1024 messages and as many as still wait.
    assert.ok(outbox.size - waiting < Math.max(1024, waiting), `${outbox.size} held, ${waiting} waiting`);
  }
  await Promise.all(calls);
  assert.equal(outbox.size, 0, "when everything was taken");
});
