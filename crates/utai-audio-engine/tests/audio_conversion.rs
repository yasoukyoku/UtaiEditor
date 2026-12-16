// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(feature = "diag")]
mod support;
use std::{fs, time::Instant};
use support::*;
use utai_protocol::{methods::*, types::*};
#[test]
fn tap_equals_export_at_three_output_rates() {
    let started = Instant::now();
    for rate in [44100, 48000, 96000] {
        let f = Fixture::new(true, &format!("null:{rate}:2"), true);
        let mut c = f.client();
        let (path, _) = f.source(
            "content.wav",
            utai_audio_wav::SampleFormat::Float32,
            2,
            48000,
            48000,
        );
        c.call::<EngineLoadProjectMethod>(&project(&path, 48000))
            .unwrap();
        c.call::<TransportCommandMethod>(&command(1, TransportOp::Seek, Some(0), None))
            .unwrap();
        c.call::<TransportCommandMethod>(&command(2, TransportOp::Play, None, None))
            .unwrap();
        wait_until(
            || fs::metadata(f.folder.0.join("tap.wav")).is_ok_and(|m| m.len() >= 56 + 48000 * 8),
            60,
        );
        c.call::<TransportCommandMethod>(&command(3, TransportOp::Stop, None, None))
            .unwrap();
        let tap = utai_audio_decode::decode_file(f.folder.0.join("tap.wav")).unwrap();
        let export = f.export("reference", 48000, SampleFormat::Float, 32);
        assert_eq!(run_export(&mut c, &export).outcome, Outcome::Completed);
        assert_bits(
            &tap.samples[..48000 * 2],
            &utai_audio_decode::decode_file(export.output_path)
                .unwrap()
                .samples,
        );
        assert_eq!(tap.sample_rate, 48000);
        f.shutdown();
    }
    eprintln!(
        "three-rate tap duration: {:.3} s",
        started.elapsed().as_secs_f64()
    );
}
#[test]
fn diagnostic_loss_holds_reports_and_does_not_reopen() {
    let started = Instant::now();
    let f = Fixture::new(true, "null:48000:2:0x3:fail200", false);
    let mut c = f.client();
    let (path, _) = f.source(
        "content.wav",
        utai_audio_wav::SampleFormat::Float32,
        2,
        48000,
        240000,
    );
    c.call::<EngineLoadProjectMethod>(&project(&path, 240000))
        .unwrap();
    c.call::<TransportCommandMethod>(&command(17, TransportOp::Play, None, None))
        .unwrap();
    let mut held = c.notice::<TransportStateChangedMethod>(5);
    while held.state != TransportState::Held {
        held = c.notice::<TransportStateChangedMethod>(5);
    }
    assert_eq!(held.seq, 17);
    let hold = held.hold.clone().unwrap();
    assert_eq!(hold.error.code, "AUDIO_OUTPUT_LOST");
    assert_eq!(hold.error.params["hresult"], "0x88890004");
    let description = c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
    assert_eq!(description.transport.hold, Some(hold.clone()));
    assert_eq!(description.transport.frame, held.frame);
    let seek = c
        .call::<TransportCommandMethod>(&command(18, TransportOp::Seek, Some(0), None))
        .unwrap();
    assert_eq!(seek.state, TransportState::Held);
    let moved = c.notice::<TransportStateChangedMethod>(2);
    assert_eq!(moved.state, TransportState::Held);
    assert_eq!(moved.hold, Some(hold));
    assert_eq!(moved.frame, 0);
    let error = c
        .call::<TransportCommandMethod>(&command(19, TransportOp::Play, None, None))
        .unwrap_err();
    assert_eq!(error.data.code, "AUDIO_OUTPUT_UNAVAILABLE");
    f.shutdown();
    let lines = f.log_lines();
    let failed: Vec<_> = lines
        .iter()
        .filter(|v| v["evt"] == "stream.failed")
        .collect();
    let lost: Vec<_> = lines.iter().filter(|v| v["evt"] == "stream.lost").collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0]["code"], "AUDIO_OUTPUT_LOST");
    let time = |line: &serde_json::Value| -> u64 {
        let text = line["t"].as_str().unwrap();
        let clock = &text[11..23];
        let h = clock[..2].parse::<u64>().unwrap();
        let m = clock[3..5].parse::<u64>().unwrap();
        let s = clock[6..8].parse::<u64>().unwrap();
        let ms = clock[9..12].parse::<u64>().unwrap();
        ((h * 60 + m) * 60 + s) * 1000 + ms
    };
    let difference = time(failed[0]).abs_diff(time(lost[0]));
    assert!(difference.min(86400000 - difference) <= 1000);
    eprintln!(
        "dispatcher loss duration: {:.3} s",
        started.elapsed().as_secs_f64()
    );
}
