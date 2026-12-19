// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::{Value, json};
use utai_drill_kit::{
    Status,
    sound::{self, Moments, Packet, Recording},
};

const FREQUENCY: u64 = 1_000_000;
#[test]
fn silent_packet_contents_are_ignored_even_when_nonfinite() {
    let mut recording = good();
    recording.packets[600].flags = sound::SILENT;
    recording.packets[600].samples.fill(f32::NAN);
    only(&recording, &stream(), "SOUND_GAP", Status::Finding);
}
#[test]
fn silent_first_play_still_needs_the_entire_last_half_second() {
    let mut recording = good();
    alter(&mut recording, 14_000, 18_050, None, 0.0);
    recording
        .packets
        .retain(|packet| (140_000_000..142_000_000).contains(&packet.device_hns));
    let mut moments = moments();
    moments.stopped = 14 * FREQUENCY + 200_000;
    assert_eq!(
        sound::first_play(&recording, &stream(), moments).unwrap()[0].status,
        Status::CouldNotJudge
    );
}
#[test]
fn frames_after_stop_cannot_make_the_last_play_window_loud() {
    let mut recording = good();
    alter(&mut recording, 17_800, 18_050, None, 0.0);
    alter(&mut recording, 18_006, 18_007, None, 0.015625);
    let mut moments = moments();
    moments.stopped += 5000;
    let checks = sound::judge(&recording, &stream(), moments).unwrap();
    assert_eq!(
        checks
            .iter()
            .filter(|check| check.status != Status::Pass)
            .map(|check| check.code)
            .collect::<Vec<_>>(),
        ["SOUND_END"]
    );
    alter(&mut recording, 14_000, 18_006, None, 0.0);
    assert_eq!(
        sound::first_play(&recording, &stream(), moments).unwrap()[0].status,
        Status::Finding
    );
}
fn moments() -> Moments {
    Moments {
        press: 12 * FREQUENCY,
        playing: 14 * FREQUENCY,
        stopped: 18 * FREQUENCY,
    }
}
fn stream() -> Vec<Value> {
    vec![
        json!({"evt":"stream.open", "f":{"endpointId":"fixture-endpoint", "sampleRateHz":10000,
    "channels":2,"bufferFrames":488,"periodFrames":10,"fillTargetFrames":488,"serial":1,"openMs":0,"defaultPeriodHns":10000,"minimumPeriodHns":5000,"streamLatencyHns":0,"spatialMaxDynamicObjects":0,"effects":[]}}),
    ]
}
fn good() -> Recording {
    let packets = (0..1000)
        .map(|i| {
            let start = 10_000 + i * 10;
            let samples = (start * 10..(start + 10) * 10)
                .flat_map(|frame| {
                    [if (140_000..180_500).contains(&frame) {
                        0.015625
                    } else {
                        0.0
                    }; 2]
                })
                .collect();
            Packet {
                arrival_qpc: start * 1000 + 2000,
                device_hns: start * 10_000,
                flags: 0,
                samples,
            }
        })
        .collect();
    Recording {
        frequency: FREQUENCY,
        rate: 10000,
        channels: 2,
        endpoint_id: "fixture-endpoint".into(),
        remote: false,
        finished: true,
        errors: Vec::new(),
        packets,
    }
}
fn alter(recording: &mut Recording, start: u64, end: u64, channel: Option<usize>, value: f32) {
    let channels = usize::from(recording.channels);
    for packet in &mut recording.packets {
        for (index, frame) in packet.samples.chunks_exact_mut(channels).enumerate() {
            let ms = packet.device_hns / 10_000 + index as u64 / 10;
            if (start..end).contains(&ms) {
                for (index, sample) in frame.iter_mut().enumerate() {
                    if channel.is_none_or(|channel| index == channel) {
                        *sample = value;
                    }
                }
            }
        }
    }
}
fn only(recording: &Recording, streams: &[Value], code: &str, status: Status) {
    let checks = sound::judge(recording, streams, moments()).unwrap();
    let bad: Vec<_> = checks
        .iter()
        .filter(|item| item.status != Status::Pass)
        .map(|item| (item.code, item.status))
        .collect();
    assert_eq!(bad, [(code, status)], "{checks:?}");
}
fn passes(recording: &Recording) {
    let checks = sound::judge(recording, &stream(), moments()).unwrap();
    assert!(
        checks.iter().all(|check| check.status == Status::Pass),
        "{checks:?}"
    );
}

#[test]
fn quiet_recording_and_exact_threshold() {
    passes(&good());
    let mut recording = good();
    alter(&mut recording, 14_000, 18_050, None, sound::QUIET);
    passes(&recording);
    alter(
        &mut recording,
        11_500,
        11_510,
        None,
        sound::QUIET.next_down(),
    );
    passes(&recording);
    alter(&mut recording, 11_500, 11_510, None, sound::QUIET);
    only(
        &recording,
        &stream(),
        "SOUND_BEFORE_PLAY",
        Status::CouldNotJudge,
    );
}
#[test]
fn counter_conversion_uses_frequency_and_preserves_large_values() {
    assert_eq!(
        sound::counter_ns(48_000_001, 24_000_000).unwrap(),
        2_000_000_041
    );
    let large = u64::MAX - 100;
    assert_eq!(
        sound::counter_ns(large + 1, 1_000_000).unwrap()
            - sound::counter_ns(large, 1_000_000).unwrap(),
        1000
    );
    assert!(sound::counter_ns(0, 0).is_err());
}
#[test]
fn before_play_noise_is_unattributable() {
    let mut recording = good();
    alter(&mut recording, 11_500, 11_510, None, 0.01);
    only(
        &recording,
        &stream(),
        "SOUND_BEFORE_PLAY",
        Status::CouldNotJudge,
    );
}
#[test]
fn hole_in_the_second_before_play_is_not_silence() {
    let mut recording = good();
    recording
        .packets
        .retain(|packet| !(115_000_000..115_300_000).contains(&packet.device_hns));
    only(
        &recording,
        &stream(),
        "SOUND_COVERAGE",
        Status::CouldNotJudge,
    );
}
#[test]
fn no_packets_cannot_establish_silence() {
    let mut recording = good();
    recording.packets.clear();
    only(
        &recording,
        &stream(),
        "SOUND_NO_PACKETS",
        Status::CouldNotJudge,
    );
}
#[test]
fn sound_well_before_playing_notice_is_unattributable() {
    let mut recording = good();
    alter(&mut recording, 13_000, 13_010, None, 0.01);
    only(
        &recording,
        &stream(),
        "SOUND_BEFORE_NOTICE",
        Status::CouldNotJudge,
    );
}
#[test]
fn isolated_foreign_peak_in_tail_is_unattributable() {
    let mut recording = good();
    alter(&mut recording, 18_030, 18_031, None, 0.5);
    only(
        &recording,
        &stream(),
        "SOUND_FOREIGN",
        Status::CouldNotJudge,
    );
}
#[test]
fn isolated_foreign_peak_during_play_is_unattributable() {
    let mut recording = good();
    alter(&mut recording, 16_000, 16_001, None, 0.5);
    only(
        &recording,
        &stream(),
        "SOUND_FOREIGN",
        Status::CouldNotJudge,
    );
}
#[test]
fn packet_flags_inside_judged_interval_invalidate_evidence() {
    for flag in [sound::TIMESTAMP_ERROR, sound::DISCONTINUITY] {
        let mut recording = good();
        recording.packets[500].flags = flag;
        only(
            &recording,
            &stream(),
            "SOUND_COVERAGE",
            Status::CouldNotJudge,
        );
    }
}
#[test]
fn packet_flags_outside_judged_interval_are_allowed() {
    let mut recording = good();
    recording.packets[0].flags = sound::TIMESTAMP_ERROR | sound::DISCONTINUITY;
    passes(&recording);
}
#[test]
fn endpoint_must_match_the_open_stream() {
    let mut recording = good();
    recording.endpoint_id = "other-endpoint".into();
    only(
        &recording,
        &stream(),
        "SOUND_ENDPOINT",
        Status::CouldNotJudge,
    );
}
#[test]
fn stream_numbers_must_be_present_and_numeric() {
    for field in [
        "bufferFrames",
        "sampleRateHz",
        "channels",
        "periodFrames",
        "fillTargetFrames",
        "serial",
        "openMs",
        "defaultPeriodHns",
        "minimumPeriodHns",
        "streamLatencyHns",
        "spatialMaxDynamicObjects",
    ] {
        for value in [Value::Null, json!("unknown (absent)")] {
            let mut lines = stream();
            lines[0]["f"][field] = value;
            only(
                &good(),
                &lines,
                "SOUND_STREAM_NUMBER",
                Status::CouldNotJudge,
            );
        }
    }
}
#[test]
fn another_open_invalidates_the_stream_lifetime() {
    let mut lines = stream();
    let mut other = lines[0].clone();
    other["f"]["endpointId"] = json!("other");
    lines.push(other);
    only(&good(), &lines, "SOUND_STREAM_OPEN", Status::CouldNotJudge);
}
#[test]
fn every_stream_failure_names_the_line() {
    for event in [
        "stream.lost",
        "stream.failed",
        "stream.openFailed",
        "stream.closed",
    ] {
        let mut lines = stream();
        lines.push(json!({"evt":event}));
        only(
            &good(),
            &lines,
            "SOUND_STREAM_LIFETIME",
            Status::CouldNotJudge,
        );
        assert!(
            sound::judge(&good(), &lines, moments()).unwrap()[0]
                .detail
                .contains(event)
        );
    }
}
#[test]
fn recording_must_continue_beyond_the_tail_limit() {
    let mut recording = good();
    recording.packets.truncate(860);
    only(
        &recording,
        &stream(),
        "SOUND_RECORDING_SHORT",
        Status::CouldNotJudge,
    );
}
#[test]
fn recorder_must_finish_and_session_must_be_local() {
    let mut recording = good();
    recording.finished = false;
    only(
        &recording,
        &stream(),
        "SOUND_RECORDER_EARLY",
        Status::CouldNotJudge,
    );
    recording.finished = true;
    recording.remote = true;
    only(&recording, &stream(), "SOUND_REMOTE", Status::CouldNotJudge);
}
#[test]
fn start_later_than_one_second_is_a_finding() {
    let mut recording = good();
    alter(&mut recording, 14_000, 15_010, None, 0.0);
    only(&recording, &stream(), "SOUND_START", Status::Finding);
}
#[test]
fn one_quiet_window_in_play_is_one_gap_finding() {
    let mut recording = good();
    alter(&mut recording, 16_000, 16_010, None, 0.0);
    only(&recording, &stream(), "SOUND_GAP", Status::Finding);
}
#[test]
fn sound_ending_two_hundred_ms_early_is_a_finding() {
    let mut recording = good();
    alter(&mut recording, 17_800, 18_050, None, 0.0);
    only(&recording, &stream(), "SOUND_END", Status::Finding);
}
#[test]
fn tail_exactly_at_limit_passes_and_one_frame_over_fails() {
    let mut recording = good();
    alter(&mut recording, 18_000, 18_150, None, 0.015625);
    passes(&recording);
    let packet = recording
        .packets
        .iter_mut()
        .find(|packet| packet.device_hns == 181_500_000)
        .unwrap();
    packet.samples[0] = 0.015625;
    packet.samples[1] = 0.015625;
    only(&recording, &stream(), "SOUND_TAIL", Status::Finding);
}
#[test]
fn returning_sound_is_tail_not_a_play_gap() {
    let mut recording = good();
    alter(&mut recording, 18_350, 18_450, None, 0.015625);
    only(&recording, &stream(), "SOUND_TAIL", Status::Finding);
}
#[test]
fn second_channel_must_be_loud() {
    let mut recording = good();
    alter(&mut recording, 14_000, 18_000, Some(1), 0.0);
    only(&recording, &stream(), "SOUND_CHANNELS", Status::Finding);
}
#[test]
fn third_channel_counts_for_gaps_and_tail_but_not_stereo() {
    let mut recording = good();
    recording.channels = 3;
    for packet in &mut recording.packets {
        packet.samples = packet
            .samples
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|frame| [frame[0], frame[1], 0.0])
            .collect();
    }
    let mut lines = stream();
    lines[0]["f"]["channels"] = json!(3);
    alter(&mut recording, 16_000, 16_010, None, 0.0);
    alter(&mut recording, 16_000, 16_010, Some(2), 0.015625);
    only(&recording, &lines, "SOUND_CHANNELS", Status::Finding);
    alter(&mut recording, 16_000, 16_010, None, 0.015625);
    alter(&mut recording, 18_800, 18_900, Some(2), 0.015625);
    only(&recording, &lines, "SOUND_TAIL", Status::Finding);
}
#[test]
fn sustained_full_scale_is_one_level_finding() {
    let mut recording = good();
    alter(&mut recording, 14_000, 18_000, None, 1.0);
    only(&recording, &stream(), "SOUND_LEVEL", Status::Finding);
}
#[test]
fn first_play_audibility_does_not_use_coverage_or_flags_when_heard() {
    let mut recording = good();
    recording
        .packets
        .retain(|packet| packet.device_hns == 140_000_000);
    recording.packets[0].flags = sound::TIMESTAMP_ERROR | sound::DISCONTINUITY;
    assert_eq!(
        sound::first_play(&recording, &stream(), moments()).unwrap()[0].status,
        Status::Pass
    );
}
#[test]
fn silent_first_play_is_found_even_when_second_play_is_good() {
    let mut recording = good();
    alter(&mut recording, 14_000, 18_050, None, 0.0);
    assert_eq!(
        sound::first_play(&recording, &stream(), moments()).unwrap()[0].status,
        Status::Finding
    );
    passes(&good());
    recording.packets.clear();
    assert_eq!(
        sound::first_play(&recording, &stream(), moments()).unwrap()[0].status,
        Status::CouldNotJudge
    );
}
#[test]
fn silent_flag_is_zero_and_malformed_packets_return_errors() {
    let mut recording = good();
    recording.packets[600].flags = sound::SILENT;
    only(&recording, &stream(), "SOUND_GAP", Status::Finding);
    recording.packets[600].samples.push(0.0);
    assert!(sound::judge(&recording, &stream(), moments()).is_err());
}

#[test]
fn mono_endpoint_uses_its_one_channel() {
    let mut recording = good();
    recording.channels = 1;
    for packet in &mut recording.packets {
        packet.samples = packet
            .samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|frame| frame[0])
            .collect();
    }
    let mut lines = stream();
    lines[0]["f"]["channels"] = json!(1);
    assert!(
        sound::judge(&recording, &lines, moments())
            .unwrap()
            .iter()
            .all(|check| check.status == Status::Pass)
    );
}
#[test]
fn endpoint_capture_format_can_differ_from_shared_client_format() {
    let mut lines = stream();
    lines[0]["f"]["channels"] = json!(6);
    let mut recording = good();
    recording.channels = 1;
    for packet in &mut recording.packets {
        packet.samples = packet
            .samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|frame| frame[0])
            .collect();
    }
    assert!(
        sound::judge(&recording, &lines, moments())
            .unwrap()
            .iter()
            .all(|check| check.status == Status::Pass)
    );
}

#[test]
fn foreign_blip_beyond_limit_is_only_foreign_evidence() {
    let mut recording = good();
    alter(&mut recording, 18_400, 18_401, None, 0.5);
    only(
        &recording,
        &stream(),
        "SOUND_FOREIGN",
        Status::CouldNotJudge,
    );
    let checks = sound::judge(&recording, &stream(), moments()).unwrap();
    assert!(!checks.iter().any(|check| check.code == "SOUND_TAIL"));
    let check = checks
        .iter()
        .find(|check| check.code == "SOUND_FOREIGN")
        .unwrap();
    assert!(
        check.numbers["tailNs"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
            > 400_000_000
    );
    assert_eq!(check.numbers["limitNs"], "150000000");
}

#[test]
fn malformed_sound_judgements_become_separate_missing_evidence_checks() {
    let mut recording = good();
    recording.frequency = 0;
    let checks = utai_drill_kit::application::sound_checks(
        &recording,
        &stream(),
        &stream(),
        &[moments(), moments()],
    );
    assert_eq!(
        checks
            .iter()
            .map(|check| (check.code, check.status))
            .collect::<Vec<_>>(),
        [
            ("SOUND_FIRST_ERROR", Status::CouldNotJudge),
            ("SOUND_JUDGE_ERROR", Status::CouldNotJudge)
        ]
    );
}

#[test]
fn first_play_requires_the_opened_endpoint_and_unbroken_device_evidence() {
    let mut recording = good();
    alter(&mut recording, 14_000, 18_050, None, 0.0);
    recording.endpoint_id = "other-endpoint".into();
    let check = &sound::first_play(&recording, &stream(), moments()).unwrap()[0];
    assert_eq!(
        (check.code, check.status),
        ("SOUND_FIRST_EVIDENCE", Status::CouldNotJudge)
    );
    assert!(check.detail.contains("endpoint"));
    for event in ["stream.lost", "stream.failed", "stream.openFailed"] {
        let mut lines = stream();
        lines.push(json!({"evt":event}));
        let check = &sound::first_play(&good(), &lines, moments()).unwrap()[0];
        assert_eq!(check.code, "SOUND_FIRST_EVIDENCE");
        assert!(check.detail.contains(event));
    }
    for finished in [true, false] {
        let mut recording = good();
        recording.finished = finished;
        recording.remote = finished;
        assert_eq!(
            sound::first_play(&recording, &stream(), moments()).unwrap()[0].code,
            "SOUND_FIRST_EVIDENCE"
        );
    }
}

#[test]
fn judged_span_ignores_later_flags_holes_and_sound() {
    let mut recording = good();
    recording.packets[950].flags = sound::TIMESTAMP_ERROR | sound::DISCONTINUITY;
    recording.packets.remove(960);
    alter(&mut recording, 19_200, 19_300, None, 0.01);
    alter(&mut recording, 19_500, 19_510, None, 0.5);
    passes(&recording);
    let checks = sound::judge(&recording, &stream(), moments()).unwrap();
    let coverage = checks
        .iter()
        .find(|check| check.code == "SOUND_COVERAGE")
        .unwrap();
    assert_eq!(coverage.numbers["spanEndNsFromPress"], "7000000000");
    let tail = checks
        .iter()
        .find(|check| check.code == "SOUND_TAIL")
        .unwrap();
    assert_eq!(tail.numbers["tailNs"], "50000000");
    recording.packets.truncate(900);
    passes(&recording);
    recording.packets.last_mut().unwrap().samples.truncate(180);
    only(
        &recording,
        &stream(),
        "SOUND_RECORDING_SHORT",
        Status::CouldNotJudge,
    );
}

#[test]
fn packet_hole_is_allowed_at_ten_ms_and_not_one_frame_more() {
    let mut recording = good();
    recording.packets.remove(150);
    passes(&recording);
    recording.packets[150].samples.drain(..2);
    recording.packets[150].device_hns += 1000;
    only(
        &recording,
        &stream(),
        "SOUND_COVERAGE",
        Status::CouldNotJudge,
    );
}

#[test]
fn start_end_and_search_window_boundaries_are_inclusive() {
    let mut recording = good();
    alter(&mut recording, 14_000, 15_000, None, 0.0);
    passes(&recording);
    alter(&mut recording, 15_000, 15_010, None, 0.0);
    only(&recording, &stream(), "SOUND_START", Status::Finding);
    let mut recording = good();
    alter(&mut recording, 17_900, 18_050, None, 0.0);
    passes(&recording);
    alter(&mut recording, 17_890, 17_900, None, 0.0);
    only(&recording, &stream(), "SOUND_END", Status::Finding);
    let mut recording = good();
    alter(&mut recording, 13_900, 14_000, None, 0.015625);
    passes(&recording);
    alter(&mut recording, 13_890, 13_900, None, 0.015625);
    only(
        &recording,
        &stream(),
        "SOUND_BEFORE_NOTICE",
        Status::CouldNotJudge,
    );
}

#[test]
fn foreign_level_requires_strictly_more_than_half_and_threshold_is_ours() {
    let mut recording = good();
    alter(&mut recording, 14_000, 16_010, None, 0.5);
    only(&recording, &stream(), "SOUND_LEVEL", Status::Finding);
    alter(&mut recording, 16_000, 16_010, None, 0.015625);
    only(
        &recording,
        &stream(),
        "SOUND_FOREIGN",
        Status::CouldNotJudge,
    );
    alter(&mut recording, 15_990, 16_000, None, 0.015625);
    only(
        &recording,
        &stream(),
        "SOUND_FOREIGN",
        Status::CouldNotJudge,
    );
    alter(&mut recording, 14_000, 18_000, None, sound::FOREIGN);
    passes(&recording);
}

fn formatted(rate: u32, channels: u16, tail_frames: u32) -> Recording {
    let mut recording = good();
    recording.rate = rate;
    recording.channels = channels;
    for packet in &mut recording.packets {
        let start = packet.device_hns;
        packet.samples = (0..rate / 100)
            .flat_map(|offset| {
                let frame = start as u128 * rate as u128 / 10_000_000 + offset as u128;
                let loud =
                    frame >= 14 * rate as u128 && frame < 18 * rate as u128 + tail_frames as u128;
                std::iter::repeat_n(if loud { 0.015625 } else { 0.0 }, usize::from(channels))
            })
            .collect();
    }
    recording
}

#[test]
fn tail_limit_uses_open_rate_and_buffer_but_frame_times_use_capture_rate() {
    for (open_rate, buffer, capture_rate, frames) in [
        (20000, 488, 20000, 2000),
        (48000, 448, 48000, 3360),
        (48000, 448, 44100, 3087),
    ] {
        let mut lines = stream();
        lines[0]["f"]["sampleRateHz"] = json!(open_rate);
        lines[0]["f"]["bufferFrames"] = json!(buffer);
        let recording = formatted(capture_rate, 1, frames);
        let checks = sound::judge(&recording, &lines, moments()).unwrap();
        assert!(
            checks.iter().all(|check| check.status == Status::Pass),
            "{checks:?}"
        );
        only(
            &formatted(capture_rate, 1, frames + 1),
            &lines,
            "SOUND_TAIL",
            Status::Finding,
        );
    }
}

#[test]
fn large_tail_limit_needs_exactly_five_hundred_ms_of_extra_recording() {
    let mut lines = stream();
    lines[0]["f"]["bufferFrames"] = json!(8988);
    let mut recording = good();
    recording.packets.truncate(950);
    assert!(
        sound::judge(&recording, &lines, moments())
            .unwrap()
            .iter()
            .all(|check| check.status == Status::Pass)
    );
    let samples = &mut recording.packets.last_mut().unwrap().samples;
    samples.truncate(samples.len() - 2);
    only(
        &recording,
        &lines,
        "SOUND_RECORDING_SHORT",
        Status::CouldNotJudge,
    );
}

#[test]
fn null_stream_has_no_device_evidence() {
    let mut lines = stream();
    lines[0]["f"].as_object_mut().unwrap().remove("endpointId");
    only(&good(), &lines, "SOUND_ENDPOINT", Status::CouldNotJudge);
}

#[test]
fn recording_files_preserve_channels_and_packet_data() {
    use std::fs;
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("recording-{}", std::process::id()));
    let mut recording = good();
    recording.packets.truncate(1);
    recording.packets[0].samples.fill(0.5);
    recording.packets[0].flags = sound::SILENT;
    utai_drill_kit::recorder::write(&recording, &folder).unwrap();
    let line: Value =
        serde_json::from_str(&fs::read_to_string(folder.join("packets.jsonl")).unwrap()).unwrap();
    assert_eq!(line["frames"], 100);
    assert_eq!(line["samples"].as_array().unwrap().len(), 200);
    assert_eq!(line["samples"][0], 0.0);
    let wait = utai_harness::Deadline::after(
        "recording test",
        "WAV read",
        std::time::Duration::from_secs(2),
    );
    let wav = utai_harness::wav::Wav::read(&folder.join("loopback.wav"), &wait).unwrap();
    assert_eq!(wav.frames(), 100);
    assert!(wav.bits.iter().all(|bits| *bits == 0));
    assert_eq!(sound::summary(&recording).unwrap()["packets"], 1);
    assert!(utai_drill_kit::recorder::write(&recording, &folder).is_err());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn packets_beyond_the_span_close_only_small_boundary_holes() {
    let mut recording = good();
    // One hundred frames end 3 us before 19 s; the next starts 2 us after.
    recording.packets[899].device_hns -= 30;
    recording.packets[900].device_hns += 20;
    recording.packets[900].flags = sound::DISCONTINUITY | sound::TIMESTAMP_ERROR;
    recording.packets[900].samples.fill(0.5);
    passes(&recording);
    recording.packets[900].device_hns += 100_000;
    only(
        &recording,
        &stream(),
        "SOUND_COVERAGE",
        Status::CouldNotJudge,
    );
    recording.packets.truncate(900);
    only(
        &recording,
        &stream(),
        "SOUND_RECORDING_SHORT",
        Status::CouldNotJudge,
    );
}

#[test]
fn a_loud_frame_inside_a_packet_uses_the_capture_rate() {
    let mut lines = stream();
    lines[0]["f"]["sampleRateHz"] = json!(48000);
    lines[0]["f"]["bufferFrames"] = json!(424);
    let recording = formatted(44100, 1, 3064);
    let checks = sound::judge(&recording, &lines, moments()).unwrap();
    assert!(
        checks.iter().all(|check| check.status == Status::Pass),
        "{checks:?}"
    );
    only(
        &formatted(44100, 1, 3065),
        &lines,
        "SOUND_TAIL",
        Status::Finding,
    );
}

#[test]
fn first_play_uses_the_first_open_even_when_another_endpoint_opens_later() {
    let mut lines = stream();
    let mut other = lines[0].clone();
    other["f"]["endpointId"] = json!("other-endpoint");
    lines.push(other);
    let checks = sound::first_play(&good(), &lines, moments()).unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(
        (checks[0].code, checks[0].status),
        ("SOUND_FIRST_HEARD", Status::Pass)
    );
    lines.swap(0, 1);
    let checks = sound::first_play(&good(), &lines, moments()).unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(
        (checks[0].code, checks[0].status),
        ("SOUND_FIRST_EVIDENCE", Status::CouldNotJudge)
    );
}

#[test]
fn recorder_loop_error_preserves_packets_and_appends_stop_and_reset_errors() {
    use utai_drill_kit::{Error, recorder::finish_collection};
    let mut recording = good();
    recording.packets.truncate(2);
    let expected: Vec<_> = recording
        .packets
        .iter()
        .map(|packet| packet.samples.clone())
        .collect();
    let failed = finish_collection(
        recording.clone(),
        Err(Error::os(
            "recorder",
            "IAudioCaptureClient GetNextPacketSize",
            0x88890004,
        )),
        Err(Error::os("recorder", "IAudioClient Stop", 0x88890005)),
        Err(Error::os("recorder", "IAudioClient Reset", 0x88890006)),
    );
    assert_eq!(failed.packets.len(), 2);
    assert_eq!(
        failed
            .packets
            .iter()
            .map(|packet| packet.samples.clone())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(!failed.finished);
    assert_eq!(
        failed
            .errors
            .iter()
            .map(|error| (error.call.unwrap(), error.number.unwrap()))
            .collect::<Vec<_>>(),
        [
            ("IAudioCaptureClient GetNextPacketSize", 0x88890004),
            ("IAudioClient Stop", 0x88890005),
            ("IAudioClient Reset", 0x88890006)
        ]
    );
    let finished = finish_collection(recording, Ok(()), Ok(()), Ok(()));
    assert!(finished.finished);
    assert_eq!(finished.packets.len(), 2);
    assert!(finished.errors.is_empty());
}
