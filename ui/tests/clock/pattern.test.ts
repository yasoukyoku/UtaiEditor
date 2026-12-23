// SPDX-License-Identifier: GPL-3.0-or-later
// The pattern of the clock test page against the records that the Rust writer of the pattern produced.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { checkRecord, decodeRecord } from "../../src/bridge/clockRecord.ts";
import type { ClockRecord } from "../../src/bridge/clockRecord.ts";
import { fits, pattern } from "../../test-pages/clock/pattern.ts";

const VECTORS = new URL("../../../protocol/vectors/", import.meta.url);
const { numbers } = JSON.parse(readFileSync(new URL("pattern.json", VECTORS), "utf8")) as { numbers: number[] };
const bytes = Uint8Array.from(readFileSync(new URL("pattern.bin", VECTORS)));
const records = numbers.map((k, at): [k: number, record: DataView] => [k, new DataView(bytes.buffer, at * 128, 128)]);

test("every field of the pattern is what the Rust writer gave it", () => {
  assert.equal(bytes.length, 128 * numbers.length);
  assert.ok(numbers.length >= 3);
  for (const [k, record] of records) {
    assert.equal(checkRecord(record), "ok", `${k}`);
    assert.deepEqual(decodeRecord(record), pattern(k), `${k}`);
    assert.ok(fits(decodeRecord(record), k), `${k}`);
  }
});

test("a record with a field of another number does not fit, whichever field it is", () => {
  const [k, other] = [pattern(123_456_789), pattern(123_456_788)];
  for (const field of Object.keys(k) as (keyof ClockRecord)[]) {
    const mixed = { ...k, [field]: other[field] };
    // The number of the record is the shell's own in a copy, so it does not count.
    assert.equal(fits(mixed, 123_456_789), field === "seqBegin", field);
  }
});
