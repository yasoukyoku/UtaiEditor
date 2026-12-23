// SPDX-License-Identifier: GPL-3.0-or-later
// The counts of the stress of the clock test page. No writer of a real run makes a wrong checksum in the copy of shell A
// or in a message of shell B, so a count that never counts would pass for a good result there.
import assert from "node:assert/strict";
import { test } from "node:test";
import { pattern } from "../../test-pages/clock/pattern.ts";
import { Tally } from "../../test-pages/clock/tally.ts";
import { write } from "../bridge/records.ts";

test("a record that fails a check is counted under that check and nowhere else", () => {
  const tally = new Tally(({ epoch }) => epoch);
  tally.take(write(pattern(9)));
  // One changed bit each: the last sequence number; two fields; the magic, the version, the size and the reserved field.
  for (const place of [124, 20, 84, 0, 4, 6, 116]) {
    const record = write(pattern(9));
    record.setUint8(place, record.getUint8(place) ^ 1);
    tally.take(record);
  }
  assert.equal(
    `${tally}`,
    "attempts 8, accepted 1, different 1, badSequence 1, badChecksum 2, badOther 4, misfits 0",
  );
});
