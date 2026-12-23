// SPDX-License-Identifier: GPL-3.0-or-later
// Reading one clock record (ADR-0003 item 7b, ADR-0008 item 18): copying it out of memory that the publisher may be
// writing, checking it, and decoding it. The layout comes from the generated protocol module.
import * as layout from "../generated/protocol/clock.ts";
import type { ClockRecord } from "../generated/protocol/clock.ts";

export type { ClockRecord };

/** What a check of a copied record found; the first failing check names the result. */
export type RecordCheck = "ok" | "magic" | "version" | "size" | "sequence" | "reserved" | "checksum";

/** The part of DataView the copy needs, so that tests can interleave a writer with the single loads. */
export interface WordSource {
  getUint32(byteOffset: number, littleEndian?: boolean): number;
}

/**
 * Whether a message has the form of a record: an ArrayBuffer of exactly its length, and not a view of one. `instanceof`
 * would refuse a buffer made in another JavaScript context, such as that of a preload script.
 */
export const isRecordMessage = (message: unknown): message is ArrayBuffer =>
  Object.prototype.toString.call(message) === "[object ArrayBuffer]" &&
  (message as ArrayBuffer).byteLength === layout.RECORD_BYTES;

/** "UTCK" read as a little-endian word. */
const MAGIC = 0x4b435455;
const LAYOUT_VERSION = 1;

/**
 * Copies one record word by word, in the order opposite to the writer's: seqEnd first, seqBegin last, everything else
 * in between. The writer stores seqBegin, then the payload, then seqEnd. So every payload word is at least as new as
 * the seqEnd read before it and at most as new as the seqBegin read after it, and equal numbers mean one publication.
 * Reading in the writer's order would let a torn payload pass. Block copies (slice, set) are not used because their
 * order is unspecified. A plain ArrayBuffer offers no fences, so the order also relies on the processor keeping loads
 * in order, as x86 does; the checksum is the second line of defence.
 */
export function copyRecord(source: WordSource, copy: DataView): void {
  copy.setUint32(layout.SEQ_END_OFFSET, source.getUint32(layout.SEQ_END_OFFSET, true), true);
  for (let offset = 0; offset < layout.RECORD_BYTES; offset += 4) {
    if (offset !== layout.SEQ_BEGIN_OFFSET && offset !== layout.SEQ_END_OFFSET) {
      copy.setUint32(offset, source.getUint32(offset, true), true);
    }
  }
  copy.setUint32(layout.SEQ_BEGIN_OFFSET, source.getUint32(layout.SEQ_BEGIN_OFFSET, true), true);
}

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, index) => {
  let value = index;
  for (let bit = 0; bit < 8; bit++) value = value & 1 ? (value >>> 1) ^ 0xedb88320 : value >>> 1;
  return value;
});

/** CRC-32/IEEE over the record without its two sequence fields and the checksum itself. */
function checksum(record: DataView): number {
  let crc = 0xffffffff;
  const add = (from: number, to: number) => {
    for (let offset = from; offset < to; offset++) {
      crc = (CRC_TABLE[(crc ^ record.getUint8(offset)) & 0xff] ?? 0) ^ (crc >>> 8);
    }
  };
  add(0, layout.SEQ_BEGIN_OFFSET);
  add(layout.SEQ_BEGIN_OFFSET + layout.SEQ_BEGIN_SIZE, layout.CRC32_OFFSET);
  return (crc ^ 0xffffffff) >>> 0;
}

/** Checks a private copy, in the order the Rust decoder uses. */
export function checkRecord(record: DataView): RecordCheck {
  if (record.getUint32(layout.MAGIC_OFFSET, true) !== MAGIC) return "magic";
  if (record.getUint16(layout.LAYOUT_VERSION_OFFSET, true) !== LAYOUT_VERSION) return "version";
  if (record.getUint16(layout.RECORD_BYTES_OFFSET, true) !== layout.RECORD_BYTES) return "size";
  if (record.getUint32(layout.SEQ_BEGIN_OFFSET, true) !== record.getUint32(layout.SEQ_END_OFFSET, true)) return "sequence";
  if (record.getUint32(layout.RESERVED_OFFSET, true) !== 0) return "reserved";
  if (record.getUint32(layout.CRC32_OFFSET, true) !== checksum(record)) return "checksum";
  return "ok";
}

/** Decodes a copy that passed checkRecord. */
export function decodeRecord(record: DataView): ClockRecord {
  return {
    seqBegin: record.getUint32(layout.SEQ_BEGIN_OFFSET, true),
    state: record.getUint8(layout.STATE_OFFSET),
    flags: record.getUint8(layout.FLAGS_OFFSET),
    holdReason: record.getUint16(layout.HOLD_REASON_OFFSET, true),
    epoch: record.getUint32(layout.EPOCH_OFFSET, true),
    projectSampleRateHz: record.getUint32(layout.PROJECT_SAMPLE_RATE_HZ_OFFSET, true),
    anchorTimelineFrame: record.getBigInt64(layout.ANCHOR_TIMELINE_FRAME_OFFSET, true),
    anchorQpc: record.getBigInt64(layout.ANCHOR_QPC_OFFSET, true),
    qpcFrequency: record.getBigInt64(layout.QPC_FREQUENCY_OFFSET, true),
    rate: record.getFloat64(layout.RATE_OFFSET, true),
    loopStartFrame: record.getBigInt64(layout.LOOP_START_FRAME_OFFSET, true),
    loopEndFrame: record.getBigInt64(layout.LOOP_END_FRAME_OFFSET, true),
    tempoMapRevision: record.getUint32(layout.TEMPO_MAP_REVISION_OFFSET, true),
    outputLatencyFrames: record.getUint32(layout.OUTPUT_LATENCY_FRAMES_OFFSET, true),
    userLatencyOffsetFrames: record.getInt32(layout.USER_LATENCY_OFFSET_FRAMES_OFFSET, true),
    publisherTick: record.getUint32(layout.PUBLISHER_TICK_OFFSET, true),
    underruns: record.getUint32(layout.UNDERRUNS_OFFSET, true),
    rebuilds: record.getUint32(layout.REBUILDS_OFFSET, true),
    meterRangeStartFrame: record.getBigInt64(layout.METER_RANGE_START_FRAME_OFFSET, true),
    meterRangeFrames: record.getUint32(layout.METER_RANGE_FRAMES_OFFSET, true),
    meterPeakLDb: record.getFloat32(layout.METER_PEAK_L_DB_OFFSET, true),
    meterPeakRDb: record.getFloat32(layout.METER_PEAK_R_DB_OFFSET, true),
  };
}
