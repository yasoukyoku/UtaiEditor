// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const MAGIC_OFFSET = 0;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const MAGIC_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const LAYOUT_VERSION_OFFSET = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const LAYOUT_VERSION_SIZE = 2;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const RECORD_BYTES_OFFSET = 6;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const RECORD_BYTES_SIZE = 2;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const SEQ_BEGIN_OFFSET = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const SEQ_BEGIN_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const STATE_OFFSET = 12;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const STATE_SIZE = 1;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const FLAGS_OFFSET = 13;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const FLAGS_SIZE = 1;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const HOLD_REASON_OFFSET = 14;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const HOLD_REASON_SIZE = 2;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const EPOCH_OFFSET = 16;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const EPOCH_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const PROJECT_SAMPLE_RATE_HZ_OFFSET = 20;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const PROJECT_SAMPLE_RATE_HZ_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const ANCHOR_TIMELINE_FRAME_OFFSET = 24;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const ANCHOR_TIMELINE_FRAME_SIZE = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const ANCHOR_QPC_OFFSET = 32;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const ANCHOR_QPC_SIZE = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const QPC_FREQUENCY_OFFSET = 40;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const QPC_FREQUENCY_SIZE = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const RATE_OFFSET = 48;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const RATE_SIZE = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const LOOP_START_FRAME_OFFSET = 56;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const LOOP_START_FRAME_SIZE = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const LOOP_END_FRAME_OFFSET = 64;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const LOOP_END_FRAME_SIZE = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const TEMPO_MAP_REVISION_OFFSET = 72;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const TEMPO_MAP_REVISION_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const OUTPUT_LATENCY_FRAMES_OFFSET = 76;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const OUTPUT_LATENCY_FRAMES_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const USER_LATENCY_OFFSET_FRAMES_OFFSET = 80;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const USER_LATENCY_OFFSET_FRAMES_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const PUBLISHER_TICK_OFFSET = 84;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const PUBLISHER_TICK_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const UNDERRUNS_OFFSET = 88;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const UNDERRUNS_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const REBUILDS_OFFSET = 92;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const REBUILDS_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_RANGE_START_FRAME_OFFSET = 96;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_RANGE_START_FRAME_SIZE = 8;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_RANGE_FRAMES_OFFSET = 104;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_RANGE_FRAMES_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_PEAK_L_DB_OFFSET = 108;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_PEAK_L_DB_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_PEAK_R_DB_OFFSET = 112;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const METER_PEAK_R_DB_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const RESERVED_OFFSET = 116;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const RESERVED_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const CRC32_OFFSET = 120;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const CRC32_SIZE = 4;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const SEQ_END_OFFSET = 124;
// Candidate: Settled by shared-buffer and binary-message shell measurements.
export const SEQ_END_SIZE = 4;
export const RECORD_BYTES = 128;
export const STATES_STOPPED = 0;
export const STATES_PLAYING = 1;
export const STATES_PAUSED = 2;
export const STATES_HELD = 3;
export const STATES_RESTARTING = 4;
export const STATES_DOWN = 5;
export const FLAGS_LOOP_ENABLED = 0;
export const FLAGS_DEVICE_LOST = 1;
export const FLAGS_PUBLISHER_PAUSED = 2;
export const HOLD_REASONS_NONE = 0;
export const HOLD_REASONS_AUDIO_OUTPUT_LOST = 1;
export const HOLD_REASONS_AUDIO_CORE_AWAY = 2;
export interface ClockRecord {
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
seqBegin: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
state: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
flags: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
holdReason: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
epoch: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
projectSampleRateHz: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
anchorTimelineFrame: bigint;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
anchorQpc: bigint;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
qpcFrequency: bigint;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
rate: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
loopStartFrame: bigint;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
loopEndFrame: bigint;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
tempoMapRevision: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
outputLatencyFrames: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
userLatencyOffsetFrames: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
publisherTick: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
underruns: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
rebuilds: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
meterRangeStartFrame: bigint;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
meterRangeFrames: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
meterPeakLDb: number;
  // Candidate: Settled by shared-buffer and binary-message shell measurements.
meterPeakRDb: number;
}
