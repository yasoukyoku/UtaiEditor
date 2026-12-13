// SPDX-License-Identifier: MIT OR Apache-2.0
use utai_protocol::clock::ClockRecord;
/// All payload fields depend on k; floating values are finite and compare exactly.
pub fn record(k: u32) -> ClockRecord {
    let n = i64::from(k);
    let small = (k % 100000) as f32;
    ClockRecord {
        seq_begin: k,
        state: (k % 6) as u8,
        flags: (k % 8) as u8,
        hold_reason: (k % 65536) as u16,
        epoch: k,
        project_sample_rate_hz: k.wrapping_add(48000),
        anchor_timeline_frame: -n * 3,
        anchor_qpc: n * 7,
        qpc_frequency: n + 10000000,
        rate: f64::from(k) + 0.5,
        loop_start_frame: -n * 11,
        loop_end_frame: n * 13,
        tempo_map_revision: k.wrapping_mul(17),
        output_latency_frames: k.wrapping_mul(19),
        user_latency_offset_frames: (k % 100000) as i32 - 50000,
        publisher_tick: k.wrapping_mul(23),
        underruns: k.wrapping_mul(29),
        rebuilds: k.wrapping_mul(31),
        meter_range_start_frame: -n * 37,
        meter_range_frames: k.wrapping_mul(41),
        meter_peak_l_db: -small - 0.25,
        meter_peak_r_db: -small - 0.5,
    }
}
