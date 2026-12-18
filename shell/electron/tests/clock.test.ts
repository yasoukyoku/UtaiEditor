// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { QpcClock } from "../src/plain/clock.ts";

test("the clock gives back the ticks that the nanoseconds were made from", () => {
  for (const frequency of [10_000_000, 24_000_000, 3_579_545]) {
    let nanoseconds = 0n;
    const clock = new QpcClock(() => nanoseconds);
    clock.frequency = frequency;
    // Up to ten years after the start of the machine, where a product of two doubles is no longer exact.
    for (const seconds of [0, 1, 86_400, 315_360_000]) {
      for (const more of [0, 1, 2, 3, 1_234_567]) {
        const ticks = seconds * frequency + more;
        // Node divides and cuts.
        nanoseconds = (BigInt(ticks) * 1_000_000_000n) / BigInt(frequency);
        assert.deepEqual(clock.now(), { qpc: ticks, qpcFrequency: frequency }, `${ticks} ticks at ${frequency} Hz`);
      }
    }
  }
});

test("the clock counts with ten megahertz until it is told the frequency", () => {
  const clock = new QpcClock(() => 2_000_000_000n);
  assert.deepEqual(clock.now(), { qpc: 20_000_000, qpcFrequency: 10_000_000 });
  clock.frequency = 24_000_000;
  assert.deepEqual(clock.now(), { qpc: 48_000_000, qpcFrequency: 24_000_000 });
});

test("a start is read once and counted in the frequency known when it is asked for", () => {
  let nanoseconds = 2_000_000_000n;
  const clock = new QpcClock(() => nanoseconds);
  const start = clock.since();
  nanoseconds = 5_000_000_000n;
  assert.equal(start(), 20_000_000);
  clock.frequency = 24_000_000;
  assert.equal(start(), 48_000_000);
});
