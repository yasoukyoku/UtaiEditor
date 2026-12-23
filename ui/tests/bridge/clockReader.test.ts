// SPDX-License-Identifier: GPL-3.0-or-later
// The window's clock reader: attempts, the last good record, counters and announcements on both delivery paths.
import assert from "node:assert/strict";
import { test } from "node:test";
import { runInNewContext } from "node:vm";
import { ClockRecordReader } from "../../src/bridge/clockReader.ts";
import type { ClockReaderStats } from "../../src/generated/protocol/types.ts";
import { DISTINCT, numbered, write } from "./records.ts";

/** All counts of a reader; those that are not named are 0. */
const counts = (named: Partial<ClockReaderStats>): ClockReaderStats => ({
  reads: 0,
  retries: 0,
  badSequence: 0,
  badChecksum: 0,
  kept: 0,
  lastGoodAgeMs: 0,
  ...named,
});

function fixture() {
  const time = { now: 1000 };
  return { time, reader: new ClockRecordReader(() => time.now) };
}
/** Shared memory holding one record; put() replaces it as a finished publication. */
function memory(sequence: number) {
  const bytes = new Uint8Array(numbered(sequence).buffer);
  return { bytes, view: new DataView(bytes.buffer), put: (next: number) => bytes.set(new Uint8Array(numbered(next).buffer)) };
}

test("there is no record before the first good one", () => {
  const { time, reader } = fixture();
  assert.equal(reader.latest(), null);
  assert.deepEqual(reader.stats(), counts({}), "nothing to read yet");
  reader.attach(new ArrayBuffer(128));
  time.now += 20;
  assert.equal(reader.latest(), null, "memory the publisher has not written");
  assert.deepEqual(reader.stats(), counts({ reads: 1, retries: 2, lastGoodAgeMs: 20 }), "and no record to keep");
});

test("shared memory is read anew on every call, and an unchanged record keeps its object", () => {
  const { reader } = fixture();
  const shared = memory(5);
  reader.attach(shared.bytes.buffer);
  const first = reader.latest();
  assert.equal(first?.publisherTick, 5);
  assert.equal(reader.latest(), first);
  shared.put(6);
  assert.equal(reader.latest()?.publisherTick, 6);
  assert.equal(reader.stats().retries, 0);
});

test("a record at an offset inside a larger buffer is found", () => {
  const { reader } = fixture();
  const larger = new Uint8Array(512);
  larger.set(new Uint8Array(numbered(9).buffer), 256);
  reader.attach(larger.buffer, 256);
  assert.equal(reader.latest()?.publisherTick, 9);
  assert.throws(() => reader.attach(larger.buffer, 400), RangeError, "a record that would end outside the buffer");
});

test("a writer caught in the middle is retried, three attempts in all, and the last good record stays", () => {
  const { time, reader } = fixture();
  const shared = memory(5);
  let failures = 0;
  // Each attempt starts with the load of seqEnd; that many attempts see a publication still in progress.
  reader.attachSource({
    getUint32(offset) {
      const value = shared.view.getUint32(offset, true);
      if (offset === 8 && failures > 0) {
        failures--;
        return value + 1;
      }
      return value;
    },
  });
  assert.equal(reader.latest()?.publisherTick, 5);
  shared.put(6);
  failures = 2;
  assert.equal(reader.latest()?.publisherTick, 6, "the third attempt succeeds");
  assert.deepEqual(reader.stats(), counts({ reads: 2, retries: 2, badSequence: 2 }));
  shared.put(7);
  failures = 3;
  time.now += 16;
  assert.equal(reader.latest()?.publisherTick, 6, "three failures keep the old record");
  assert.equal(failures, 0, "exactly three attempts were made");
  assert.deepEqual(reader.stats(), counts({ reads: 3, retries: 4, badSequence: 5, kept: 1, lastGoodAgeMs: 16 }));
  assert.equal(reader.latest()?.publisherTick, 7);
  assert.equal(reader.stats().lastGoodAgeMs, 0);
});

test("a wrong checksum is counted for every attempt that met it", () => {
  const { reader } = fixture();
  const shared = memory(5);
  shared.bytes[20]! ^= 0xff;
  reader.attach(shared.bytes.buffer);
  assert.equal(reader.latest(), null);
  assert.deepEqual(reader.stats(), counts({ reads: 1, retries: 2, badChecksum: 3 }));
});

test("the reader never goes back to an older record of the same epoch, on both ways", () => {
  const { time, reader } = fixture();
  const seen: number[] = [];
  reader.onChange((record) => seen.push(record.publisherTick));
  const shared = memory(5);
  reader.attach(shared.bytes.buffer);
  reader.poll();
  shared.put(4);
  time.now += 16;
  reader.poll();
  assert.equal(reader.latest()?.publisherTick, 5);
  assert.deepEqual(reader.stats(), counts({ reads: 3, kept: 2, lastGoodAgeMs: 16 }), "and does not try again");
  assert.equal(reader.accept(memory(3).bytes.buffer), "older");
  assert.equal(reader.stats().kept, 3);
  // Another epoch has numbers of its own.
  const next = write({ ...DISTINCT, epoch: DISTINCT.epoch + 1, seqBegin: 1, publisherTick: 1 });
  assert.equal(reader.accept(next.buffer), "ok");
  assert.deepEqual(seen, [5, 1]);
});

test("the number after the highest one is 0 and not older", () => {
  const { reader } = fixture();
  const taken = [0xffff_ffff, 0, 0xffff_ffff].map((sequence) => reader.accept(memory(sequence).bytes.buffer));
  assert.deepEqual(taken, ["ok", "ok", "older"]);
});

test("a new record is announced once, also when latest() saw it first", () => {
  const { reader } = fixture();
  const shared = memory(1);
  const seen: number[] = [];
  const stop = reader.onChange((record) => seen.push(record.publisherTick));
  reader.attach(shared.bytes.buffer);
  reader.poll();
  reader.poll();
  shared.put(2);
  reader.latest();
  assert.deepEqual(seen, [1], "latest() does not call back");
  reader.poll();
  reader.poll();
  assert.deepEqual(seen, [1, 2]);
  stop();
  shared.put(3);
  reader.poll();
  assert.deepEqual(seen, [1, 2]);
});

test("a listener that throws keeps no other listener from the record, and its error surfaces", async () => {
  const { reader } = fixture();
  const shared = memory(1);
  const seen: number[] = [];
  reader.onChange(() => {
    throw new Error("broken listener");
  });
  reader.onChange((record) => seen.push(record.publisherTick));
  reader.attach(shared.bytes.buffer);
  const surfaced = new Promise((resolve) => process.setUncaughtExceptionCaptureCallback(resolve));
  try {
    reader.poll();
    assert.deepEqual(seen, [1]);
    assert.match(String(await surfaced), /broken listener/);
  } finally {
    process.setUncaughtExceptionCaptureCallback(null);
  }
});

test("detaching keeps the last good record and reads nothing more", () => {
  const { reader } = fixture();
  const shared = memory(1);
  reader.attach(shared.bytes.buffer);
  reader.poll();
  reader.detach();
  shared.put(2);
  reader.poll();
  assert.equal(reader.latest()?.publisherTick, 1);
  assert.equal(reader.stats().reads, 1);
});

test("binary messages: good ones are taken and announced, others are refused without a retry", () => {
  const { time, reader } = fixture();
  const seen: number[] = [];
  reader.onChange((record) => seen.push(record.publisherTick));
  assert.equal(reader.accept(memory(1).bytes.buffer), "ok");
  assert.equal(reader.accept(memory(1).bytes.buffer), "ok", "the 20 Hz repeat of the same record");
  time.now += 50;
  const bad = memory(2);
  bad.bytes[60]! ^= 0xff;
  assert.equal(reader.accept(bad.bytes.buffer), "checksum");
  assert.equal(reader.accept(new ArrayBuffer(127)), "size");
  assert.equal(reader.accept(new ArrayBuffer(129)), "size");
  // What a shell sends by mistake has no type here: a view of a good record, and nothing.
  for (const other of [memory(2).bytes, null]) assert.equal(reader.accept(other as unknown as ArrayBuffer), "size");
  assert.equal(reader.latest()?.publisherTick, 1);
  assert.deepEqual(reader.stats(), counts({ reads: 7, badChecksum: 1, kept: 5, lastGoodAgeMs: 50 }));
  const torn = memory(3);
  torn.bytes[124]! ^= 0xff;
  assert.equal(reader.accept(torn.bytes.buffer), "sequence");
  assert.equal(reader.stats().badSequence, 1);
  assert.equal(reader.accept(memory(3).bytes.buffer), "ok");
  assert.deepEqual(seen, [1, 3]);
});

test("a binary message made in another JavaScript context is taken too", () => {
  const { reader } = fixture();
  const elsewhere = runInNewContext("(bytes) => Uint8Array.from(bytes).buffer") as (bytes: Uint8Array) => ArrayBuffer;
  const message = elsewhere(memory(1).bytes);
  assert.ok(!(message instanceof ArrayBuffer));
  assert.equal(reader.accept(message), "ok");
});
