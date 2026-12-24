# Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
# SPDX-License-Identifier: MIT OR Apache-2.0
import struct
import zlib
# Candidate: Settled by shared-buffer and binary-message shell measurements.
MAGIC_OFFSET = 0
# Candidate: Settled by shared-buffer and binary-message shell measurements.
MAGIC_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
LAYOUT_VERSION_OFFSET = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
LAYOUT_VERSION_SIZE = 2
# Candidate: Settled by shared-buffer and binary-message shell measurements.
RECORD_BYTES_OFFSET = 6
# Candidate: Settled by shared-buffer and binary-message shell measurements.
RECORD_BYTES_SIZE = 2
# Candidate: Settled by shared-buffer and binary-message shell measurements.
SEQ_BEGIN_OFFSET = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
SEQ_BEGIN_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
STATE_OFFSET = 12
# Candidate: Settled by shared-buffer and binary-message shell measurements.
STATE_SIZE = 1
# Candidate: Settled by shared-buffer and binary-message shell measurements.
FLAGS_OFFSET = 13
# Candidate: Settled by shared-buffer and binary-message shell measurements.
FLAGS_SIZE = 1
# Candidate: Settled by shared-buffer and binary-message shell measurements.
HOLD_REASON_OFFSET = 14
# Candidate: Settled by shared-buffer and binary-message shell measurements.
HOLD_REASON_SIZE = 2
# Candidate: Settled by shared-buffer and binary-message shell measurements.
EPOCH_OFFSET = 16
# Candidate: Settled by shared-buffer and binary-message shell measurements.
EPOCH_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
PROJECT_SAMPLE_RATE_HZ_OFFSET = 20
# Candidate: Settled by shared-buffer and binary-message shell measurements.
PROJECT_SAMPLE_RATE_HZ_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
ANCHOR_TIMELINE_FRAME_OFFSET = 24
# Candidate: Settled by shared-buffer and binary-message shell measurements.
ANCHOR_TIMELINE_FRAME_SIZE = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
ANCHOR_QPC_OFFSET = 32
# Candidate: Settled by shared-buffer and binary-message shell measurements.
ANCHOR_QPC_SIZE = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
QPC_FREQUENCY_OFFSET = 40
# Candidate: Settled by shared-buffer and binary-message shell measurements.
QPC_FREQUENCY_SIZE = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
RATE_OFFSET = 48
# Candidate: Settled by shared-buffer and binary-message shell measurements.
RATE_SIZE = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
LOOP_START_FRAME_OFFSET = 56
# Candidate: Settled by shared-buffer and binary-message shell measurements.
LOOP_START_FRAME_SIZE = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
LOOP_END_FRAME_OFFSET = 64
# Candidate: Settled by shared-buffer and binary-message shell measurements.
LOOP_END_FRAME_SIZE = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
TEMPO_MAP_REVISION_OFFSET = 72
# Candidate: Settled by shared-buffer and binary-message shell measurements.
TEMPO_MAP_REVISION_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
OUTPUT_LATENCY_FRAMES_OFFSET = 76
# Candidate: Settled by shared-buffer and binary-message shell measurements.
OUTPUT_LATENCY_FRAMES_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
USER_LATENCY_OFFSET_FRAMES_OFFSET = 80
# Candidate: Settled by shared-buffer and binary-message shell measurements.
USER_LATENCY_OFFSET_FRAMES_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
PUBLISHER_TICK_OFFSET = 84
# Candidate: Settled by shared-buffer and binary-message shell measurements.
PUBLISHER_TICK_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
UNDERRUNS_OFFSET = 88
# Candidate: Settled by shared-buffer and binary-message shell measurements.
UNDERRUNS_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
REBUILDS_OFFSET = 92
# Candidate: Settled by shared-buffer and binary-message shell measurements.
REBUILDS_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_RANGE_START_FRAME_OFFSET = 96
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_RANGE_START_FRAME_SIZE = 8
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_RANGE_FRAMES_OFFSET = 104
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_RANGE_FRAMES_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_PEAK_L_DB_OFFSET = 108
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_PEAK_L_DB_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_PEAK_R_DB_OFFSET = 112
# Candidate: Settled by shared-buffer and binary-message shell measurements.
METER_PEAK_R_DB_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
RESERVED_OFFSET = 116
# Candidate: Settled by shared-buffer and binary-message shell measurements.
RESERVED_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
CRC32_OFFSET = 120
# Candidate: Settled by shared-buffer and binary-message shell measurements.
CRC32_SIZE = 4
# Candidate: Settled by shared-buffer and binary-message shell measurements.
SEQ_END_OFFSET = 124
# Candidate: Settled by shared-buffer and binary-message shell measurements.
SEQ_END_SIZE = 4
RECORD_BYTES = 128
STATES_STOPPED = 0
STATES_PLAYING = 1
STATES_PAUSED = 2
STATES_HELD = 3
STATES_RESTARTING = 4
STATES_DOWN = 5
FLAGS_LOOP_ENABLED = 0
FLAGS_DEVICE_LOST = 1
FLAGS_PUBLISHER_PAUSED = 2
HOLD_REASONS_NONE = 0
HOLD_REASONS_AUDIO_OUTPUT_LOST = 1
HOLD_REASONS_AUDIO_CORE_AWAY = 2
class DecodeError(ValueError):
    pass
def decode_clock(b: bytes) -> dict[str, object]:
    if len(b) != RECORD_BYTES: raise DecodeError('Size')
    values = {}
    values['magic'] = struct.unpack_from("<4s", b, 0)[0]
    values['layoutVersion'] = struct.unpack_from("<H", b, 4)[0]
    values['recordBytes'] = struct.unpack_from("<H", b, 6)[0]
    values['seqBegin'] = struct.unpack_from("<I", b, 8)[0]
    values['state'] = struct.unpack_from("<B", b, 12)[0]
    values['flags'] = struct.unpack_from("<B", b, 13)[0]
    values['holdReason'] = struct.unpack_from("<H", b, 14)[0]
    values['epoch'] = struct.unpack_from("<I", b, 16)[0]
    values['projectSampleRateHz'] = struct.unpack_from("<I", b, 20)[0]
    values['anchorTimelineFrame'] = struct.unpack_from("<q", b, 24)[0]
    values['anchorQpc'] = struct.unpack_from("<q", b, 32)[0]
    values['qpcFrequency'] = struct.unpack_from("<q", b, 40)[0]
    values['rate'] = struct.unpack_from("<d", b, 48)[0]
    values['loopStartFrame'] = struct.unpack_from("<q", b, 56)[0]
    values['loopEndFrame'] = struct.unpack_from("<q", b, 64)[0]
    values['tempoMapRevision'] = struct.unpack_from("<I", b, 72)[0]
    values['outputLatencyFrames'] = struct.unpack_from("<I", b, 76)[0]
    values['userLatencyOffsetFrames'] = struct.unpack_from("<i", b, 80)[0]
    values['publisherTick'] = struct.unpack_from("<I", b, 84)[0]
    values['underruns'] = struct.unpack_from("<I", b, 88)[0]
    values['rebuilds'] = struct.unpack_from("<I", b, 92)[0]
    values['meterRangeStartFrame'] = struct.unpack_from("<q", b, 96)[0]
    values['meterRangeFrames'] = struct.unpack_from("<I", b, 104)[0]
    values['meterPeakLDb'] = struct.unpack_from("<f", b, 108)[0]
    values['meterPeakRDb'] = struct.unpack_from("<f", b, 112)[0]
    values['reserved'] = struct.unpack_from("<I", b, 116)[0]
    values['crc32'] = struct.unpack_from("<I", b, 120)[0]
    values['seqEnd'] = struct.unpack_from("<I", b, 124)[0]
    if values["magic"] != b"UTCK": raise DecodeError("Magic")
    if values["layoutVersion"] != 1: raise DecodeError("Version")
    if values["recordBytes"] != RECORD_BYTES: raise DecodeError("Size")
    if values["seqBegin"] != values["seqEnd"]: raise DecodeError("Sequence")
    if values["reserved"] != 0: raise DecodeError("Reserved")
    crc = zlib.crc32(b[0:8] + b[12:120])
    if values["crc32"] != crc: raise DecodeError("Crc")
    return {k:values[k] for k in ['seqBegin', 'state', 'flags', 'holdReason', 'epoch', 'projectSampleRateHz', 'anchorTimelineFrame', 'anchorQpc', 'qpcFrequency', 'rate', 'loopStartFrame', 'loopEndFrame', 'tempoMapRevision', 'outputLatencyFrames', 'userLatencyOffsetFrames', 'publisherTick', 'underruns', 'rebuilds', 'meterRangeStartFrame', 'meterRangeFrames', 'meterPeakLDb', 'meterPeakRDb']}
