// SPDX-License-Identifier: GPL-3.0-or-later
// The window's clock reader: attempts, the last good record, counters and announcements on both delivery paths.
import assert from "node:assert/strict";
import { test } from "node:test";
import { ClockRecordReader } from "../../src/bridge/clockReader.ts";
import { numbered } from "./records.ts";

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
  assert.deepEqual(reader.stats(), { reads: 0, retries: 0, badChecksum: 0, lastGoodAgeMs: 0 }, "nothing to read yet");
  reader.attach(new ArrayBuffer(128));
  time.now += 20;
  assert.equal(reader.latest(), null, "memory the publisher has not written");
  assert.deepEqual(reader.stats(), { reads: 1, retries: 2, badChecksum: 0, lastGoodAgeMs: 20 });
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
  assert.deepEqual(reader.stats(), { reads: 2, retries: 2, badChecksum: 0, lastGoodAgeMs: 0 });
  shared.put(7);
  failures = 3;
  time.now += 16;
  assert.equal(reader.latest()?.publisherTick, 6, "three failures keep the old record");
  assert.equal(failures, 0, "exactly three attempts were made");
  assert.deepEqual(reader.stats(), { reads: 3, retries: 4, badChecksum: 0, lastGoodAgeMs: 16 });
  assert.equal(reader.latest()?.publisherTick, 7);
  assert.equal(reader.stats().lastGoodAgeMs, 0);
});

test("a wrong checksum is counted for every attempt that met it", () => {
  const { reader } = fixture();
  const shared = memory(5);
  shared.bytes[20]! ^= 0xff;
  reader.attach(shared.bytes.buffer);
  assert.equal(reader.latest(), null);
  assert.deepEqual(reader.stats(), { reads: 1, retries: 2, badChecksum: 3, lastGoodAgeMs: 0 });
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
  assert.equal(reader.latest()?.publisherTick, 1);
  assert.deepEqual(reader.stats(), { reads: 5, retries: 0, badChecksum: 1, lastGoodAgeMs: 50 });
  assert.equal(reader.accept(memory(3).bytes.buffer), "ok");
  assert.deepEqual(seen, [1, 3]);
});
