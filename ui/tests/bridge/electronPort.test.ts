// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { test } from "node:test";
import { connectShell } from "../../src/bridge/connectShell.ts";
import { electronPort } from "../../src/bridge/electronPort.ts";
import { numbered } from "./records.ts";

test("messages go to the shell at once and in order, and those of the shell come back", async () => {
  const sent: string[] = [];
  let fromShell: (message: string) => void = () => assert.fail("nobody listens");
  const port = electronPort({
    send: async (message) => void sent.push(message),
    receive: (deliver) => void (fromShell = deliver),
  });
  const heard: string[] = [];
  port.receive((message) => heard.push(message));
  const results = ["1", "2"].map((message) => port.send(message));
  assert.deepEqual(sent, ["1", "2"], "the call itself hands the message over");
  await Promise.all(results);
  fromShell("3");
  assert.deepEqual(heard, ["3"]);
});

test("a withdrawn message is not sent, and one that the shell does not take is not delivered", async () => {
  const gone = new Error("the context is gone");
  const port = electronPort({
    send: async () => {
      throw gone;
    },
    receive: () => {},
  });
  const reason = new Error("withdrawn");
  await assert.rejects(port.send("1", AbortSignal.abort(reason)), reason);
  await assert.rejects(port.send("1", new AbortController().signal), gone);
});

test("a message withdrawn while it waits in the preload script is not sent, and the call gives the reason", async () => {
  const asked: (() => boolean)[] = [];
  const port = electronPort({
    send: async (_message, withdrawn) => {
      if (withdrawn !== undefined) asked.push(withdrawn);
      // The preload script asks when the turn of the message comes.
      await new Promise((resolve) => setImmediate(resolve));
      if (withdrawn?.() === true) throw new Error("the message was withdrawn before it was sent");
    },
    receive: () => {},
  });
  const kept = new AbortController();
  const dropped = new AbortController();
  const reason = new Error("timed out");
  const results = [port.send("1", kept.signal), port.send("2", dropped.signal), port.send("3")];
  dropped.abort(reason);
  await results[0];
  await assert.rejects(results[1] as Promise<void>, reason);
  await results[2];
  assert.equal(asked.length, 2, "a message without a signal cannot be withdrawn");
  assert.deepEqual(asked.map((withdrawn) => withdrawn()), [false, true]);
});

test("in a window of shell B the connection uses the object of the preload script", async () => {
  const sent: { id: number; method: string }[] = [];
  let fromShell: (message: string) => void = () => assert.fail("nobody listens");
  let record: (bytes: ArrayBuffer) => void = () => assert.fail("nobody takes the clock records");
  const utaiShell = {
    send: async (message: string) => void sent.push(JSON.parse(message) as (typeof sent)[0]),
    receive: (deliver: typeof fromShell) => void (fromShell = deliver),
    clock: (deliver: typeof record) => void (record = deliver),
  };
  Object.assign(globalThis, { utaiShell });
  Object.defineProperty(globalThis, "location", { value: { search: "?window=main&kind=main&params=%7B%7D" } });
  const shell = connectShell(({ englishDetail }) => assert.fail(englishDetail));
  assert.deepEqual([shell?.bridge.windowId, shell?.sharedClock], ["main", null]);
  const seen: number[] = [];
  shell?.bridge.clock.onChange(({ publisherTick }) => seen.push(publisherTick));
  for (const sequence of [7, 7, 8]) record(numbered(sequence).buffer);
  assert.deepEqual(seen, [7, 8], "each message goes to the clock of the window");
  // The bridge measures the clock by itself, one round trip after another.
  for (let sample = 0; sample < 8; sample++) {
    for (let turn = 0; sent.length <= sample; turn++) {
      assert.ok(turn < 100, `the bridge sent no request ${sample + 1}`);
      await new Promise((resolve) => setImmediate(resolve));
    }
    assert.equal(sent[sample]?.method, "shell.qpcSync");
    const result = { qpc: 1_000_000 + sample, qpcFrequency: 10_000_000 };
    fromShell(JSON.stringify({ jsonrpc: "2.0", id: sent[sample]?.id, result }));
  }
});
