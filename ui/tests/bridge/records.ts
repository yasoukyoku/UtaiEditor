// SPDX-License-Identifier: GPL-3.0-or-later
// Writes clock records for the bridge tests. Offsets are spelled out and the checksum comes from zlib, so that the
// writer shares neither the generated layout constants nor the checksum code with the reader under test.
import { crc32 } from "node:zlib";

export interface Values {
  readonly seqBegin: number;
  readonly state: number;
  readonly flags: number;
  readonly holdReason: number;
  readonly epoch: number;
  readonly projectSampleRateHz: number;
  readonly anchorTimelineFrame: bigint;
  readonly anchorQpc: bigint;
  readonly qpcFrequency: bigint;
  readonly rate: number;
  readonly loopStartFrame: bigint;
  readonly loopEndFrame: bigint;
  readonly tempoMapRevision: number;
  readonly outputLatencyFrames: number;
  readonly userLatencyOffsetFrames: number;
  readonly publisherTick: number;
  readonly underruns: number;
  readonly rebuilds: number;
  readonly meterRangeStartFrame: bigint;
  readonly meterRangeFrames: number;
  readonly meterPeakLDb: number;
  readonly meterPeakRDb: number;
}

/** No two fields share a value, so a decoder that swaps two of them is caught. */
export const DISTINCT: Values = {
  seqBegin: 0x01020304,
  state: 3,
  flags: 6,
  holdReason: 0x1234,
  epoch: 11,
  projectSampleRateHz: 44100,
  anchorTimelineFrame: -9007199254740993n,
  anchorQpc: 9007199254740995n,
  qpcFrequency: 10000000n,
  rate: 44100.5,
  loopStartFrame: -64n,
  loopEndFrame: 96000n,
  tempoMapRevision: 21,
  outputLatencyFrames: 480,
  userLatencyOffsetFrames: -7,
  publisherTick: 0xfffffffe,
  underruns: 31,
  rebuilds: 41,
  meterRangeStartFrame: -128n,
  meterRangeFrames: 512,
  meterPeakLDb: -12.5,
  meterPeakRDb: -9.25,
};

export function seal(record: DataView): void {
  const bytes = new Uint8Array(record.buffer);
  record.setUint32(120, crc32(bytes.subarray(12, 120), crc32(bytes.subarray(0, 8))), true);
}

export function write(values: Values): DataView<ArrayBuffer> {
  const record = new DataView(new ArrayBuffer(128));
  for (const [index, char] of [..."UTCK"].entries()) record.setUint8(index, char.charCodeAt(0));
  record.setUint16(4, 1, true);
  record.setUint16(6, 128, true);
  record.setUint32(8, values.seqBegin, true);
  record.setUint8(12, values.state);
  record.setUint8(13, values.flags);
  record.setUint16(14, values.holdReason, true);
  record.setUint32(16, values.epoch, true);
  record.setUint32(20, values.projectSampleRateHz, true);
  record.setBigInt64(24, values.anchorTimelineFrame, true);
  record.setBigInt64(32, values.anchorQpc, true);
  record.setBigInt64(40, values.qpcFrequency, true);
  record.setFloat64(48, values.rate, true);
  record.setBigInt64(56, values.loopStartFrame, true);
  record.setBigInt64(64, values.loopEndFrame, true);
  record.setUint32(72, values.tempoMapRevision, true);
  record.setUint32(76, values.outputLatencyFrames, true);
  record.setInt32(80, values.userLatencyOffsetFrames, true);
  record.setUint32(84, values.publisherTick, true);
  record.setUint32(88, values.underruns, true);
  record.setUint32(92, values.rebuilds, true);
  record.setBigInt64(96, values.meterRangeStartFrame, true);
  record.setUint32(104, values.meterRangeFrames, true);
  record.setFloat32(108, values.meterPeakLDb, true);
  record.setFloat32(112, values.meterPeakRDb, true);
  seal(record);
  record.setUint32(124, values.seqBegin, true);
  return record;
}

/** One publication under a given sequence number. */
export const numbered = (sequence: number): DataView<ArrayBuffer> =>
  write({ ...DISTINCT, seqBegin: sequence, publisherTick: sequence, anchorTimelineFrame: BigInt(sequence) * 480n });
