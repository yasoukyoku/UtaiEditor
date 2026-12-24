// Generated from protocol/schema/protocol.json by tools/ci/gen_protocol.py. DO NOT EDIT BY HAND.
// SPDX-License-Identifier: MIT OR Apache-2.0
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const MAGIC_OFFSET: usize = 0;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const MAGIC_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const LAYOUT_VERSION_OFFSET: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const LAYOUT_VERSION_SIZE: usize = 2;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const RECORD_BYTES_OFFSET: usize = 6;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const RECORD_BYTES_SIZE: usize = 2;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const SEQ_BEGIN_OFFSET: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const SEQ_BEGIN_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const STATE_OFFSET: usize = 12;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const STATE_SIZE: usize = 1;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const FLAGS_OFFSET: usize = 13;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const FLAGS_SIZE: usize = 1;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const HOLD_REASON_OFFSET: usize = 14;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const HOLD_REASON_SIZE: usize = 2;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const EPOCH_OFFSET: usize = 16;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const EPOCH_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const PROJECT_SAMPLE_RATE_HZ_OFFSET: usize = 20;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const PROJECT_SAMPLE_RATE_HZ_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const ANCHOR_TIMELINE_FRAME_OFFSET: usize = 24;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const ANCHOR_TIMELINE_FRAME_SIZE: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const ANCHOR_QPC_OFFSET: usize = 32;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const ANCHOR_QPC_SIZE: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const QPC_FREQUENCY_OFFSET: usize = 40;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const QPC_FREQUENCY_SIZE: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const RATE_OFFSET: usize = 48;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const RATE_SIZE: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const LOOP_START_FRAME_OFFSET: usize = 56;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const LOOP_START_FRAME_SIZE: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const LOOP_END_FRAME_OFFSET: usize = 64;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const LOOP_END_FRAME_SIZE: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const TEMPO_MAP_REVISION_OFFSET: usize = 72;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const TEMPO_MAP_REVISION_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const OUTPUT_LATENCY_FRAMES_OFFSET: usize = 76;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const OUTPUT_LATENCY_FRAMES_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const USER_LATENCY_OFFSET_FRAMES_OFFSET: usize = 80;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const USER_LATENCY_OFFSET_FRAMES_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const PUBLISHER_TICK_OFFSET: usize = 84;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const PUBLISHER_TICK_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const UNDERRUNS_OFFSET: usize = 88;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const UNDERRUNS_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const REBUILDS_OFFSET: usize = 92;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const REBUILDS_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_RANGE_START_FRAME_OFFSET: usize = 96;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_RANGE_START_FRAME_SIZE: usize = 8;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_RANGE_FRAMES_OFFSET: usize = 104;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_RANGE_FRAMES_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_PEAK_L_DB_OFFSET: usize = 108;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_PEAK_L_DB_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_PEAK_R_DB_OFFSET: usize = 112;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const METER_PEAK_R_DB_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const RESERVED_OFFSET: usize = 116;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const RESERVED_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const CRC32_OFFSET: usize = 120;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const CRC32_SIZE: usize = 4;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const SEQ_END_OFFSET: usize = 124;
/// Candidate: Settled by shared-buffer and binary-message shell measurements.
pub const SEQ_END_SIZE: usize = 4;
pub const RECORD_BYTES: usize = 128;
pub const STATES_STOPPED: u16 = 0;
pub const STATES_PLAYING: u16 = 1;
pub const STATES_PAUSED: u16 = 2;
pub const STATES_HELD: u16 = 3;
pub const STATES_RESTARTING: u16 = 4;
pub const STATES_DOWN: u16 = 5;
pub const FLAGS_LOOP_ENABLED: u16 = 0;
pub const FLAGS_DEVICE_LOST: u16 = 1;
pub const FLAGS_PUBLISHER_PAUSED: u16 = 2;
pub const HOLD_REASONS_NONE: u16 = 0;
pub const HOLD_REASONS_AUDIO_OUTPUT_LOST: u16 = 1;
pub const HOLD_REASONS_AUDIO_CORE_AWAY: u16 = 2;
#[derive(Debug, Clone, PartialEq)]
pub struct ClockRecord {
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub seq_begin: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub state: u8,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub flags: u8,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub hold_reason: u16,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub epoch: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub project_sample_rate_hz: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub anchor_timeline_frame: i64,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub anchor_qpc: i64,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub qpc_frequency: i64,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub rate: f64,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub loop_start_frame: i64,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub loop_end_frame: i64,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub tempo_map_revision: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub output_latency_frames: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub user_latency_offset_frames: i32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub publisher_tick: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub underruns: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub rebuilds: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub meter_range_start_frame: i64,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub meter_range_frames: u32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub meter_peak_l_db: f32,
    /// Candidate: Settled by shared-buffer and binary-message shell measurements.
    pub meter_peak_r_db: f32,
}
const CRC_TABLE: [u32; 256] = [
    0x0, 0x77073096, 0xee0e612c, 0x990951ba, 0x76dc419, 0x706af48f, 0xe963a535, 0x9e6495a3,
    0xedb8832, 0x79dcb8a4, 0xe0d5e91e, 0x97d2d988, 0x9b64c2b, 0x7eb17cbd, 0xe7b82d07, 0x90bf1d91,
    0x1db71064, 0x6ab020f2, 0xf3b97148, 0x84be41de, 0x1adad47d, 0x6ddde4eb, 0xf4d4b551, 0x83d385c7,
    0x136c9856, 0x646ba8c0, 0xfd62f97a, 0x8a65c9ec, 0x14015c4f, 0x63066cd9, 0xfa0f3d63, 0x8d080df5,
    0x3b6e20c8, 0x4c69105e, 0xd56041e4, 0xa2677172, 0x3c03e4d1, 0x4b04d447, 0xd20d85fd, 0xa50ab56b,
    0x35b5a8fa, 0x42b2986c, 0xdbbbc9d6, 0xacbcf940, 0x32d86ce3, 0x45df5c75, 0xdcd60dcf, 0xabd13d59,
    0x26d930ac, 0x51de003a, 0xc8d75180, 0xbfd06116, 0x21b4f4b5, 0x56b3c423, 0xcfba9599, 0xb8bda50f,
    0x2802b89e, 0x5f058808, 0xc60cd9b2, 0xb10be924, 0x2f6f7c87, 0x58684c11, 0xc1611dab, 0xb6662d3d,
    0x76dc4190, 0x1db7106, 0x98d220bc, 0xefd5102a, 0x71b18589, 0x6b6b51f, 0x9fbfe4a5, 0xe8b8d433,
    0x7807c9a2, 0xf00f934, 0x9609a88e, 0xe10e9818, 0x7f6a0dbb, 0x86d3d2d, 0x91646c97, 0xe6635c01,
    0x6b6b51f4, 0x1c6c6162, 0x856530d8, 0xf262004e, 0x6c0695ed, 0x1b01a57b, 0x8208f4c1, 0xf50fc457,
    0x65b0d9c6, 0x12b7e950, 0x8bbeb8ea, 0xfcb9887c, 0x62dd1ddf, 0x15da2d49, 0x8cd37cf3, 0xfbd44c65,
    0x4db26158, 0x3ab551ce, 0xa3bc0074, 0xd4bb30e2, 0x4adfa541, 0x3dd895d7, 0xa4d1c46d, 0xd3d6f4fb,
    0x4369e96a, 0x346ed9fc, 0xad678846, 0xda60b8d0, 0x44042d73, 0x33031de5, 0xaa0a4c5f, 0xdd0d7cc9,
    0x5005713c, 0x270241aa, 0xbe0b1010, 0xc90c2086, 0x5768b525, 0x206f85b3, 0xb966d409, 0xce61e49f,
    0x5edef90e, 0x29d9c998, 0xb0d09822, 0xc7d7a8b4, 0x59b33d17, 0x2eb40d81, 0xb7bd5c3b, 0xc0ba6cad,
    0xedb88320, 0x9abfb3b6, 0x3b6e20c, 0x74b1d29a, 0xead54739, 0x9dd277af, 0x4db2615, 0x73dc1683,
    0xe3630b12, 0x94643b84, 0xd6d6a3e, 0x7a6a5aa8, 0xe40ecf0b, 0x9309ff9d, 0xa00ae27, 0x7d079eb1,
    0xf00f9344, 0x8708a3d2, 0x1e01f268, 0x6906c2fe, 0xf762575d, 0x806567cb, 0x196c3671, 0x6e6b06e7,
    0xfed41b76, 0x89d32be0, 0x10da7a5a, 0x67dd4acc, 0xf9b9df6f, 0x8ebeeff9, 0x17b7be43, 0x60b08ed5,
    0xd6d6a3e8, 0xa1d1937e, 0x38d8c2c4, 0x4fdff252, 0xd1bb67f1, 0xa6bc5767, 0x3fb506dd, 0x48b2364b,
    0xd80d2bda, 0xaf0a1b4c, 0x36034af6, 0x41047a60, 0xdf60efc3, 0xa867df55, 0x316e8eef, 0x4669be79,
    0xcb61b38c, 0xbc66831a, 0x256fd2a0, 0x5268e236, 0xcc0c7795, 0xbb0b4703, 0x220216b9, 0x5505262f,
    0xc5ba3bbe, 0xb2bd0b28, 0x2bb45a92, 0x5cb36a04, 0xc2d7ffa7, 0xb5d0cf31, 0x2cd99e8b, 0x5bdeae1d,
    0x9b64c2b0, 0xec63f226, 0x756aa39c, 0x26d930a, 0x9c0906a9, 0xeb0e363f, 0x72076785, 0x5005713,
    0x95bf4a82, 0xe2b87a14, 0x7bb12bae, 0xcb61b38, 0x92d28e9b, 0xe5d5be0d, 0x7cdcefb7, 0xbdbdf21,
    0x86d3d2d4, 0xf1d4e242, 0x68ddb3f8, 0x1fda836e, 0x81be16cd, 0xf6b9265b, 0x6fb077e1, 0x18b74777,
    0x88085ae6, 0xff0f6a70, 0x66063bca, 0x11010b5c, 0x8f659eff, 0xf862ae69, 0x616bffd3, 0x166ccf45,
    0xa00ae278, 0xd70dd2ee, 0x4e048354, 0x3903b3c2, 0xa7672661, 0xd06016f7, 0x4969474d, 0x3e6e77db,
    0xaed16a4a, 0xd9d65adc, 0x40df0b66, 0x37d83bf0, 0xa9bcae53, 0xdebb9ec5, 0x47b2cf7f, 0x30b5ffe9,
    0xbdbdf21c, 0xcabac28a, 0x53b39330, 0x24b4a3a6, 0xbad03605, 0xcdd70693, 0x54de5729, 0x23d967bf,
    0xb3667a2e, 0xc4614ab8, 0x5d681b02, 0x2a6f2b94, 0xb40bbe37, 0xc30c8ea1, 0x5a05df1b, 0x2d02ef8d,
];
pub fn crc32(b: &[u8; RECORD_BYTES]) -> u32 {
    let mut c: u32 = 4294967295;
    for byte in &b[0..8] {
        c = CRC_TABLE[((c ^ u32::from(*byte)) & 255) as usize] ^ (c >> 8);
    }
    for byte in &b[12..120] {
        c = CRC_TABLE[((c ^ u32::from(*byte)) & 255) as usize] ^ (c >> 8);
    }
    c ^ 4294967295
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    Magic,
    Version,
    Size,
    Sequence,
    Reserved,
    Crc,
}
impl ClockRecord {
    pub fn encode(&self) -> [u8; RECORD_BYTES] {
        let mut b = [0_u8; RECORD_BYTES];
        b[0..4].copy_from_slice(b"UTCK");
        b[4..6].copy_from_slice(&(1_u16).to_le_bytes());
        b[6..8].copy_from_slice(&(128_u16).to_le_bytes());
        b[8..12].copy_from_slice(&(self.seq_begin).to_le_bytes());
        b[12] = self.state;
        b[13] = self.flags;
        b[14..16].copy_from_slice(&(self.hold_reason).to_le_bytes());
        b[16..20].copy_from_slice(&(self.epoch).to_le_bytes());
        b[20..24].copy_from_slice(&(self.project_sample_rate_hz).to_le_bytes());
        b[24..32].copy_from_slice(&(self.anchor_timeline_frame).to_le_bytes());
        b[32..40].copy_from_slice(&(self.anchor_qpc).to_le_bytes());
        b[40..48].copy_from_slice(&(self.qpc_frequency).to_le_bytes());
        b[48..56].copy_from_slice(&(self.rate).to_le_bytes());
        b[56..64].copy_from_slice(&(self.loop_start_frame).to_le_bytes());
        b[64..72].copy_from_slice(&(self.loop_end_frame).to_le_bytes());
        b[72..76].copy_from_slice(&(self.tempo_map_revision).to_le_bytes());
        b[76..80].copy_from_slice(&(self.output_latency_frames).to_le_bytes());
        b[80..84].copy_from_slice(&(self.user_latency_offset_frames).to_le_bytes());
        b[84..88].copy_from_slice(&(self.publisher_tick).to_le_bytes());
        b[88..92].copy_from_slice(&(self.underruns).to_le_bytes());
        b[92..96].copy_from_slice(&(self.rebuilds).to_le_bytes());
        b[96..104].copy_from_slice(&(self.meter_range_start_frame).to_le_bytes());
        b[104..108].copy_from_slice(&(self.meter_range_frames).to_le_bytes());
        b[108..112].copy_from_slice(&(self.meter_peak_l_db).to_le_bytes());
        b[112..116].copy_from_slice(&(self.meter_peak_r_db).to_le_bytes());
        b[116..120].copy_from_slice(&(0_u32).to_le_bytes());
        let checksum = crc32(&b);
        b[120..124].copy_from_slice(&checksum.to_le_bytes());
        b[124..128].copy_from_slice(&(self.seq_begin).to_le_bytes());
        b
    }
    pub fn decode(b: &[u8; RECORD_BYTES]) -> Result<Self, DecodeError> {
        if &b[0..4] != b"UTCK" {
            return Err(DecodeError::Magic);
        }
        if u16::from_le_bytes([b[4], b[5]]) != 1 {
            return Err(DecodeError::Version);
        }
        if u16::from_le_bytes([b[6], b[7]]) != 128 {
            return Err(DecodeError::Size);
        }
        if u32::from_le_bytes([b[8], b[9], b[10], b[11]])
            != u32::from_le_bytes([b[124], b[125], b[126], b[127]])
        {
            return Err(DecodeError::Sequence);
        }
        if u32::from_le_bytes([b[116], b[117], b[118], b[119]]) != 0 {
            return Err(DecodeError::Reserved);
        }
        if u32::from_le_bytes([b[120], b[121], b[122], b[123]]) != crc32(b) {
            return Err(DecodeError::Crc);
        }
        Ok(Self {
            seq_begin: u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            state: b[12],
            flags: b[13],
            hold_reason: u16::from_le_bytes([b[14], b[15]]),
            epoch: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
            project_sample_rate_hz: u32::from_le_bytes([b[20], b[21], b[22], b[23]]),
            anchor_timeline_frame: i64::from_le_bytes([
                b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31],
            ]),
            anchor_qpc: i64::from_le_bytes([
                b[32], b[33], b[34], b[35], b[36], b[37], b[38], b[39],
            ]),
            qpc_frequency: i64::from_le_bytes([
                b[40], b[41], b[42], b[43], b[44], b[45], b[46], b[47],
            ]),
            rate: f64::from_le_bytes([b[48], b[49], b[50], b[51], b[52], b[53], b[54], b[55]]),
            loop_start_frame: i64::from_le_bytes([
                b[56], b[57], b[58], b[59], b[60], b[61], b[62], b[63],
            ]),
            loop_end_frame: i64::from_le_bytes([
                b[64], b[65], b[66], b[67], b[68], b[69], b[70], b[71],
            ]),
            tempo_map_revision: u32::from_le_bytes([b[72], b[73], b[74], b[75]]),
            output_latency_frames: u32::from_le_bytes([b[76], b[77], b[78], b[79]]),
            user_latency_offset_frames: i32::from_le_bytes([b[80], b[81], b[82], b[83]]),
            publisher_tick: u32::from_le_bytes([b[84], b[85], b[86], b[87]]),
            underruns: u32::from_le_bytes([b[88], b[89], b[90], b[91]]),
            rebuilds: u32::from_le_bytes([b[92], b[93], b[94], b[95]]),
            meter_range_start_frame: i64::from_le_bytes([
                b[96], b[97], b[98], b[99], b[100], b[101], b[102], b[103],
            ]),
            meter_range_frames: u32::from_le_bytes([b[104], b[105], b[106], b[107]]),
            meter_peak_l_db: f32::from_le_bytes([b[108], b[109], b[110], b[111]]),
            meter_peak_r_db: f32::from_le_bytes([b[112], b[113], b[114], b[115]]),
        })
    }
}
pub fn vector_record() -> ClockRecord {
    ClockRecord {
        seq_begin: 42,
        state: 1,
        flags: 5,
        hold_reason: 7,
        epoch: 7,
        project_sample_rate_hz: 48000,
        anchor_timeline_frame: -9007199254740993,
        anchor_qpc: 9007199254740995,
        qpc_frequency: 10000000,
        rate: 1.0,
        loop_start_frame: -64,
        loop_end_frame: 48000,
        tempo_map_revision: 7,
        output_latency_frames: 7,
        user_latency_offset_frames: -3,
        publisher_tick: 7,
        underruns: 7,
        rebuilds: 7,
        meter_range_start_frame: -128,
        meter_range_frames: 7,
        meter_peak_l_db: -12.5,
        meter_peak_r_db: -9.25,
    }
}
