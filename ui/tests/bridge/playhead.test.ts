// SPDX-License-Identifier: GPL-3.0-or-later
// The playhead position derived from one clock record, with expected values worked out by hand.
import assert from "node:assert/strict";
import { test } from "node:test";
import { decodeRecord } from "../../src/bridge/clockRecord.ts";
import { playheadFrame } from "../../src/playhead/playhead.ts";
import { DISTINCT, write } from "./records.ts";
import type { Values } from "./records.ts";

const FREQUENCY = 10_000_000;
const ANCHOR_QPC = 90_000_000_000_000;

/** 48 kHz, frame 96000 audible at the anchor. The other flags are set, so that only the loop bit can decide. */
const PLAYING: Values = {
  ...DISTINCT,
  state: 1,
  flags: 0b110,
  projectSampleRateHz: 48000,
  anchorTimelineFrame: 96000n,
  anchorQpc: BigInt(ANCHOR_QPC),
  qpcFrequency: BigInt(FREQUENCY),
  rate: 48000,
  loopStartFrame: 72000n,
  loopEndFrame: 100800n,
};

const at = (values: Partial<Values>, ms: number) =>
  playheadFrame(decodeRecord(write({ ...PLAYING, ...values })), ANCHOR_QPC + (ms * FREQUENCY) / 1000);

test("the position moves with the counter at the record's rate", () => {
  assert.equal(at({}, 0), 96000);
  assert.equal(at({}, 10), 96480);
  assert.equal(at({}, 1000), 144000);
  assert.equal(at({ rate: 24000 }, 1000), 120000);
  assert.ok(Math.abs(at({}, 0.0125) - 96000.6) < 1e-6, "fractions of a frame are kept");
});

test("before the anchor the position lies before the anchor frame", () => {
  assert.equal(at({}, -20), 95040);
});

test("a transport that does not move stays at the anchor, whatever the time", () => {
  for (const state of [0, 2, 3, 4, 5]) assert.equal(at({ state, rate: 0, flags: 0b111 }, 5000), 96000);
});

test("the loop wraps at its end and only when it is enabled", () => {
  assert.equal(at({ flags: 0b001 }, 99), 96000 + 4752);
  assert.equal(at({ flags: 0b001 }, 100), 72000);
  assert.equal(at({ flags: 0b001 }, 110), 72480);
  // Three whole passes of 28800 frames later.
  assert.equal(at({ flags: 0b001 }, 110 + 3 * 600), 72480);
  assert.equal(at({ flags: 0b110 }, 110), 101280);
});

test("playback that starts behind the loop, or a loop without length, does not jump", () => {
  assert.equal(at({ flags: 0b001, loopEndFrame: 96000n }, 110), 101280);
  assert.equal(at({ flags: 0b001, loopStartFrame: 100800n }, 110), 101280);
  assert.equal(at({ flags: 0b001, loopStartFrame: 120000n }, 110), 101280);
  // Playback that starts before the loop runs into it.
  assert.equal(at({ flags: 0b001, anchorTimelineFrame: 48000n }, 1200), 72000 + 4800 + 0);
});

test("counter values and frames of a long session keep their precision", () => {
  const anchorQpc = 9_007_199_254_000_000n;
  const record = decodeRecord(write({ ...PLAYING, anchorQpc, anchorTimelineFrame: 4_000_000_000_000n }));
  assert.equal(playheadFrame(record, Number(anchorQpc) + 100_000), 4_000_000_000_480);
});

test("a counter value with a fraction counts as the nearest tick", () => {
  assert.equal(at({ rate: 10_000_000 }, 0.00024), 96002);
});
