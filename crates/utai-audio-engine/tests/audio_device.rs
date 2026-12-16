// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{
    fs, thread,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::{ConnectionEvent, Envelope, Event};
use utai_protocol::{methods::*, types::*};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
const NO_LOSS: &str = "No output loss arrived within 60 s. A device disabled only in Windows sound settings can keep a running stream playing; unplug it or disable it in Device Manager.";
const OPEN_FIELDS: &[&str] = &[
    "kind",
    "endpoint",
    "serial",
    "endpointId",
    "friendlyName",
    "formFactor",
    "bus",
    "bluetooth",
    "driverProvider",
    "driverVersion",
    "mixFormat",
    "streamFormat",
    "streamFlags",
    "fallback",
    "category",
    "defaultPeriodHns",
    "minimumPeriodHns",
    "streamLatencyHns",
    "sampleRateHz",
    "channels",
    "channelMask",
    "bufferFrames",
    "periodFrames",
    "mmcssTask",
    "mmcssResult",
    "rawSupported",
    "effects",
    "spatialMaxDynamicObjects",
    "backend",
    "windowsBuild",
    "fillTargetFrames",
    "fillTargetClamped",
    "openMs",
];
fn local_console() {
    // SAFETY: Reads a scalar system metric without pointer inputs.
    assert_eq!(
        unsafe { GetSystemMetrics(SM_REMOTESESSION) },
        0,
        "device test requires the local console, not a remote session"
    );
}
fn live_lines(f: &Fixture) -> Vec<serde_json::Value> {
    let path = f
        .folder
        .0
        .join("logs")
        .join(format!("audio-test.{}.0.jsonl", &f.run.as_str()[..8]));
    fs::read_to_string(path)
        .unwrap()
        .split_inclusive('\n')
        .filter(|s| s.ends_with('\n'))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}
fn open_line(f: &Fixture) -> serde_json::Value {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(line) = live_lines(f)
            .into_iter()
            .find(|v| v["evt"] == "stream.open")
        {
            return line;
        }
        assert!(Instant::now() < until, "stream.open log deadline");
        thread::sleep(Duration::from_millis(5));
    }
}
fn quiet_project(f: &Fixture, rate: u32, frames: usize, silent: bool) -> LoadProject {
    let (path, _) = f.source(
        "content.wav",
        utai_audio_wav::SampleFormat::Float32,
        2,
        rate,
        frames,
    );
    let mut p = project(&path, frames as i64);
    p.sample_rate_hz = rate;
    p.graph.tracks[0].gain_db = -40.0;
    p.graph.tracks[0].mute = silent;
    p
}
fn ascii_lines(f: &Fixture) {
    for line in f.log_lines() {
        for key in ["msg", "evt", "code"] {
            assert!(
                line[key].as_str().is_none_or(str::is_ascii),
                "non-ASCII {key}"
            );
        }
    }
}
#[test]
#[ignore = "requires an active render endpoint at the local console; plays a quiet generated source"]
fn device_open_line_and_lazy_open() {
    local_console();
    let f = Fixture::with_device(false, "default", false, 90);
    let mut c = f.client();
    let before = live_lines(&f);
    assert!(before.iter().any(|v| v["evt"] == "stream.deferred"));
    assert!(!before.iter().any(|v| v["evt"] == "stream.open"));
    c.call::<EngineLoadProjectMethod>(&quiet_project(&f, 48000, 48000, false))
        .unwrap();
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Play, None, None))
        .unwrap();
    let line = open_line(&f);
    for key in OPEN_FIELDS {
        assert!(!line["f"][key].is_null(), "missing open field {key}");
    }
    assert_eq!(line["f"]["kind"], "wasapi");
    assert!(
        line["f"]["friendlyName"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    eprintln!(
        "stream rate {}, channels {}, B {}, P {}",
        line["f"]["sampleRateHz"],
        line["f"]["channels"],
        line["f"]["bufferFrames"],
        line["f"]["periodFrames"]
    );
    f.shutdown();
    assert_eq!(
        f.log_lines()
            .iter()
            .filter(|v| v["evt"] == "stream.open")
            .count(),
        1
    );
    ascii_lines(&f);
}
#[cfg(feature = "diag")]
#[test]
#[ignore = "requires an active render endpoint at the local console and diagnostic tap; plays a quiet generated source"]
fn device_tap_equals_export() {
    local_console();
    let mix_rate = {
        let f = Fixture::with_device(false, "default", false, 90);
        let mut c = f.client();
        c.call::<EngineLoadProjectMethod>(&quiet_project(&f, 48000, 48000, false))
            .unwrap();
        c.call::<TransportCommandMethod>(&command(1, TransportOp::Play, None, None))
            .unwrap();
        let rate = open_line(&f)["f"]["sampleRateHz"].as_u64().unwrap() as u32;
        f.shutdown();
        rate
    };
    let source = if mix_rate == 44100 { 48000 } else { 44100 };
    let f = Fixture::with_device(true, "default", true, 90);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&quiet_project(&f, source, source as usize, false))
        .unwrap();
    assert!(!f.folder.0.join("tap.wav").exists());
    assert!(!live_lines(&f).iter().any(|v| v["evt"] == "stream.open"));
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Play, None, None))
        .unwrap();
    wait_until(
        || {
            fs::metadata(f.folder.0.join("tap.wav"))
                .is_ok_and(|m| m.len() >= 56 + u64::from(source) * 8)
        },
        60,
    );
    c.call::<TransportCommandMethod>(&command(2, TransportOp::Stop, None, None))
        .unwrap();
    let tap = utai_audio_decode::decode_file(f.folder.0.join("tap.wav")).unwrap();
    let export = f.export("reference", i64::from(source), SampleFormat::Float, 32);
    assert_eq!(run_export(&mut c, &export).outcome, Outcome::Completed);
    assert_bits(
        &tap.samples[..source as usize * 2],
        &utai_audio_decode::decode_file(export.output_path)
            .unwrap()
            .samples,
    );
    eprintln!("tap equals export at project {source} Hz and stream {mix_rate} Hz");
    f.shutdown();
    ascii_lines(&f);
}
fn wait_for_held(c: &mut Client) -> TransportChanged {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let is_held = |message: &Envelope| matches!(message,Envelope::Notification { method,params } if method=="transport.stateChanged" && params["state"]=="held");
        if let Some(index) = c.saved.iter().position(is_held) {
            let Envelope::Notification { params, .. } = c.saved.remove(index).unwrap() else {
                unreachable!()
            };
            return serde_json::from_value(params).unwrap();
        }
        match c
            .events
            .recv_timeout(until.saturating_duration_since(Instant::now()))
        {
            Ok(ConnectionEvent::Event(Event::Message(message))) => c.saved.push_back(message),
            Ok(ConnectionEvent::Ready(_)) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("{NO_LOSS}"),
            _ => panic!("audio connection ended while waiting for the manual loss drill"),
        }
    }
}
fn timestamp_millis(text: &str) -> u64 {
    let clock = &text[11..23];
    let h = clock[..2].parse::<u64>().unwrap();
    let m = clock[3..5].parse::<u64>().unwrap();
    let s = clock[6..8].parse::<u64>().unwrap();
    let ms = clock[9..12].parse::<u64>().unwrap();
    ((h * 60 + m) * 60 + s) * 1000 + ms
}
#[test]
#[ignore = "manual loss drill: requires the owner at the local console to remove and restore the default output"]
fn device_loss_holds_and_reports() {
    local_console();
    let id = {
        let f = Fixture::with_device(false, "default", false, 90);
        let mut c = f.client();
        c.call::<EngineLoadProjectMethod>(&quiet_project(&f, 48000, 240000, true))
            .unwrap();
        c.call::<TransportCommandMethod>(&command(1, TransportOp::Play, None, None))
            .unwrap();
        let line = open_line(&f);
        let id = line["f"]["endpointId"]
            .as_str()
            .expect("endpoint id probe must be text")
            .to_owned();
        assert!(
            !id.is_empty() && !id.starts_with("unknown ("),
            "endpoint id probe failed"
        );
        c.call::<TransportCommandMethod>(&command(2, TransportOp::Stop, None, None))
            .unwrap();
        f.shutdown();
        id
    };
    let f = Fixture::with_device(false, &format!("id:{id}"), false, 240);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&quiet_project(&f, 48000, 240000, true))
        .unwrap();
    c.call::<TransportCommandMethod>(&command(17, TransportOp::Play, None, None))
        .unwrap();
    c.notice::<TransportStateChangedMethod>(2);
    eprintln!("unplug the output device now, or disable it in Device Manager");
    let held = wait_for_held(&mut c);
    let noticed = timestamp_millis(&utai_log::timestamp().unwrap());
    assert_eq!(held.state, TransportState::Held);
    assert_eq!(held.seq, 17);
    assert_eq!(held.hold.as_ref().unwrap().error.code, "AUDIO_OUTPUT_LOST");
    wait_until(
        || live_lines(&f).iter().any(|v| v["evt"] == "stream.failed"),
        5,
    );
    let lines = live_lines(&f);
    let failed = lines.iter().find(|v| v["evt"] == "stream.failed").unwrap();
    let difference = noticed.abs_diff(timestamp_millis(failed["t"].as_str().unwrap()));
    eprintln!(
        "notice-to-failure difference: {} ms",
        difference.min(86400000 - difference)
    );
    assert!(
        difference.min(86400000 - difference) <= 1000,
        "held notice missed the 1 s failure deadline"
    );
    let error = c
        .call::<TransportCommandMethod>(&command(18, TransportOp::Play, None, None))
        .unwrap_err();
    assert_eq!(error.data.code, "AUDIO_OUTPUT_OPEN_FAILED");
    eprintln!(
        "Play while missing: step {}, HRESULT {}",
        error.data.params["step"].as_str().unwrap(),
        error.data.params["hresult"].as_str().unwrap()
    );
    eprintln!("plug the output device in again, or enable it again in Device Manager");
    let until = Instant::now() + Duration::from_secs(120);
    let mut seq = 19;
    loop {
        assert!(Instant::now() < until, "output did not reopen within 120 s");
        let sent = Instant::now();
        if let Ok(result) =
            c.call::<TransportCommandMethod>(&command(seq, TransportOp::Play, None, None))
        {
            assert!(Instant::now() <= until);
            assert!(result.accepted);
            assert_eq!(result.state, TransportState::Playing);
            let resumed = c.notice::<TransportStateChangedMethod>(2);
            assert_eq!(resumed.seq, seq);
            assert_eq!(resumed.frame, held.frame);
            assert!(resumed.hold.is_none());
            break;
        }
        seq += 1;
        thread::sleep(
            (sent + Duration::from_secs(2))
                .saturating_duration_since(Instant::now())
                .min(until.saturating_duration_since(Instant::now())),
        );
    }
    eprintln!("output reopened at the held frame");
    f.shutdown();
    ascii_lines(&f);
}
