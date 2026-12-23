// SPDX-License-Identifier: GPL-3.0-or-later
// The records that a test writes on purpose: every field follows from one number k, so a record that holds parts of two
// publications does not fit any k. The writer is crates/utai-ipc/src/clock_pattern.rs; protocol/vectors/pattern.bin holds
// records of it, and a test on each side compares with them.
import type { ClockRecord } from "../../src/generated/protocol/clock.ts";

/** What 32 unsigned bits hold of k times `by`. */
const times = (k: number, by: number) => Math.imul(k, by) >>> 0;

export function pattern(k: number): ClockRecord {
  const n = BigInt(k);
  const small = k % 100_000;
  return {
    seqBegin: k,
    state: k % 6,
    flags: k % 8,
    holdReason: k % 65_536,
    epoch: k,
    projectSampleRateHz: (k + 48_000) >>> 0,
    anchorTimelineFrame: -n * 3n,
    anchorQpc: n * 7n,
    qpcFrequency: n + 10_000_000n,
    rate: k + 0.5,
    loopStartFrame: -n * 11n,
    loopEndFrame: n * 13n,
    tempoMapRevision: times(k, 17),
    outputLatencyFrames: times(k, 19),
    userLatencyOffsetFrames: small - 50_000,
    publisherTick: times(k, 23),
    underruns: times(k, 29),
    rebuilds: times(k, 31),
    meterRangeStartFrame: -n * 37n,
    meterRangeFrames: times(k, 41),
    meterPeakLDb: -small - 0.25,
    meterPeakRDb: -small - 0.5,
  };
}

/** Whether all fields are those of k. The number of the record is left out: a shell that copies records gives its own. */
export function fits(record: ClockRecord, k: number): boolean {
  const expected = pattern(k);
  return (Object.keys(expected) as (keyof ClockRecord)[]).every(
    (field) => field === "seqBegin" || record[field] === expected[field],
  );
}
