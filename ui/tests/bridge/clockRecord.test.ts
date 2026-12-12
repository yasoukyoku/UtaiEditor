// SPDX-License-Identifier: GPL-3.0-or-later
// The copy order, the checks and the decoding of one clock record, against the shared vectors and an independent writer.
import assert from "node:assert/strict";
import fs from "node:fs";
import { test } from "node:test";
import { checkRecord, copyRecord, decodeRecord } from "../../src/bridge/clockRecord.ts";
import type { WordSource } from "../../src/bridge/clockRecord.ts";
import { DISTINCT, numbered, seal, write } from "./records.ts";

const VECTORS = new URL("../../../protocol/vectors/", import.meta.url);
/** The names the Rust decoder gives its results in the expectation files. */
const RESULTS: Record<string, string> = { ok: "ok", Magic: "magic", Sequence: "sequence", Crc: "checksum" };

const copied = (source: WordSource) => {
  const copy = new DataView(new ArrayBuffer(128));
  copyRecord(source, copy);
  return copy;
};

test("every shared clock vector gets the result the Rust decoder recorded", () => {
  const names = fs.readdirSync(VECTORS).filter((name) => /^clock-.*\.json$/.test(name));
  const seen = new Set<string>();
  for (const name of names) {
    const expected = JSON.parse(fs.readFileSync(new URL(name, VECTORS), "utf8")) as { result: string };
    const bytes = fs.readFileSync(new URL(name.replace(/json$/, "bin"), VECTORS));
    assert.equal(bytes.byteLength, 128, name);
    const record = new DataView(new Uint8Array(bytes).buffer);
    assert.equal(checkRecord(copied(record)), RESULTS[expected.result], `${name} (${expected.result})`);
    seen.add(expected.result);
  }
  assert.deepEqual([...seen].sort(), Object.keys(RESULTS).sort(), "a vector for every result");
});

test("the good vector decodes to the values the Rust writer used", () => {
  const bytes = fs.readFileSync(new URL("clock-good.bin", VECTORS));
  const record = decodeRecord(copied(new DataView(new Uint8Array(bytes).buffer)));
  assert.equal(record.seqBegin, 42);
  assert.equal(record.anchorTimelineFrame, -9007199254740993n);
  assert.equal(record.anchorQpc, 9007199254740995n);
  assert.equal(record.rate, 1);
  assert.equal(record.userLatencyOffsetFrames, -3);
  assert.equal(record.meterPeakLDb, -12.5);
  assert.equal(record.meterPeakRDb, -9.25);
});

test("every field is read from its own place", () => {
  assert.deepEqual(decodeRecord(copied(write(DISTINCT))), DISTINCT);
});

test("a change of any single byte is refused", () => {
  const good = write(DISTINCT);
  assert.equal(checkRecord(copied(good)), "ok");
  for (let offset = 0; offset < 128; offset++) {
    const bad = new DataView(good.buffer.slice(0));
    bad.setUint8(offset, bad.getUint8(offset) ^ 0x10);
    assert.notEqual(checkRecord(copied(bad)), "ok", `byte ${offset}`);
  }
});

test("wrong version, size and reserved field are refused although the checksum matches", () => {
  for (const [offset, result] of [[4, "version"], [6, "size"], [116, "reserved"]] as const) {
    const record = write(DISTINCT);
    record.setUint16(offset, record.getUint16(offset, true) + 1, true);
    seal(record);
    assert.equal(checkRecord(copied(record)), result);
  }
});

test("the copy loads every word once, seqEnd first and seqBegin last", () => {
  const record = write(DISTINCT);
  const loads: number[] = [];
  const copy = copied({
    getUint32(offset, littleEndian) {
      assert.equal(littleEndian, true);
      loads.push(offset);
      return record.getUint32(offset, true);
    },
  });
  assert.equal(loads.at(0), 124);
  assert.equal(loads.at(-1), 8);
  assert.deepEqual([...loads].sort((a, b) => a - b), Array.from({ length: 32 }, (_, index) => index * 4));
  assert.deepEqual(new Uint8Array(copy.buffer), new Uint8Array(record.buffer));
});

// A writer publishes three records over a first one, in steps of one store group each: seqBegin, the first and the
// second half of the payload (the second with the checksum), seqEnd. The reader's loads form four groups as well.
// Every way of interleaving the two is tried; a copy is torn when its payload halves come from different publications
// or not from the one its sequence number names.
type Order = "begin" | "first" | "second" | "end";
const group = (offset: number): Order => (offset === 124 ? "end" : offset === 8 ? "begin" : offset < 68 ? "first" : "second");
const RANGES: Record<Order, readonly [number, number]> = { begin: [8, 12], first: [12, 68], second: [68, 124], end: [124, 128] };
const RECORDS = [100, 101, 102, 103].map(numbered);

function interleavings(copy: (source: WordSource, into: DataView) => void, writer: readonly Order[]) {
  const steps = RECORDS.slice(1).flatMap((record) => writer.map((order) => ({ record, order })));
  const found = { total: 0, accepted: 0, torn: 0, tornAccepted: 0 };
  // Before its nth load group the reader lets the writer advance to at[n] steps in all.
  const run = (at: readonly number[]) => {
    const memory = new Uint8Array(RECORDS[0]!.buffer.slice(0));
    const view = new DataView(memory.buffer);
    let done = 0;
    let loads = -1;
    let last: Order | null = null;
    const into = new DataView(new ArrayBuffer(128));
    copy({
      getUint32(offset) {
        if (offset >= 8 && group(offset) !== last) {
          last = group(offset);
          loads++;
          for (const limit = at[loads]!; done < limit; done++) {
            const { record, order } = steps[done]!;
            const [from, to] = RANGES[order];
            memory.set(new Uint8Array(record.buffer, from, to - from), from);
          }
        }
        return view.getUint32(offset, true);
      },
    }, into);
    assert.equal(loads, 3, "the reader's loads form four groups");
    const begin = into.getUint32(8, true);
    const accepted = begin === into.getUint32(124, true);
    const first = Number(into.getBigInt64(24, true) / 480n);
    const second = into.getUint32(84, true);
    const torn = first !== second || first !== begin;
    found.total++;
    if (accepted) found.accepted++;
    if (torn) found.torn++;
    if (accepted && torn) found.tornAccepted++;
  };
  for (let a = 0; a <= steps.length; a++) {
    for (let b = a; b <= steps.length; b++) {
      for (let c = b; c <= steps.length; c++) for (let d = c; d <= steps.length; d++) run([a, b, c, d]);
    }
  }
  return found;
}

const WRITER: readonly Order[] = ["begin", "first", "second", "end"];

test("no interleaving with the writer passes the sequence check with a torn payload", () => {
  const found = interleavings(copyRecord, WRITER);
  assert.equal(found.total, 1820);
  assert.ok(found.accepted > 0 && found.torn > 0, JSON.stringify(found));
  assert.equal(found.tornAccepted, 0, JSON.stringify(found));
});

test("control: reading in the writer's order lets torn payloads pass the sequence check", () => {
  const forward = (source: WordSource, into: DataView) => {
    for (let offset = 0; offset < 128; offset += 4) into.setUint32(offset, source.getUint32(offset, true), true);
  };
  assert.ok(interleavings(forward, WRITER).tornAccepted > 0);
});

test("control: a writer that stores seqEnd before the payload is caught by the same search", () => {
  assert.ok(interleavings(copyRecord, ["begin", "end", "first", "second"]).tornAccepted > 0);
});
