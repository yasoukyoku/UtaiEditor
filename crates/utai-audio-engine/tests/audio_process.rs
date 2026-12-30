// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{
    fs,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    thread,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::{ConnectionEvent, Envelope, Event};
use utai_protocol::{constants::HEARTBEAT_INTERVAL_MS, methods::*, types::*};
use windows_sys::Win32::{
    Foundation::{ERROR_IO_PENDING, HANDLE, NTSTATUS},
    System::Threading::{OpenProcess, PROCESS_SUSPEND_RESUME},
};

fn transport(client: &mut Client) -> TransportChanged {
    let described = client.call::<EngineDescribeMethod>(&Empty {});
    described.unwrap().transport
}

#[cfg(feature = "diag")]
#[test]
fn a_missing_tap_folder_reports_create_once_and_play_still_runs() {
    let f = Fixture::missing_tap_folder();
    let mut client = f.client();
    client
        .call::<EngineLoadProjectMethod>(&mix_project(&f))
        .unwrap();
    assert!(
        client
            .call::<TransportCommandMethod>(&command(1, TransportOp::Play, None, None))
            .unwrap()
            .accepted
    );
    assert_eq!(
        client.notice::<TransportStateChangedMethod>().state,
        TransportState::Playing
    );
    assert_eq!(
        client
            .call::<EngineDescribeMethod>(&Empty {})
            .unwrap()
            .transport
            .state,
        TransportState::Playing
    );
    client
        .call::<TransportCommandMethod>(&command(2, TransportOp::Pause, None, None))
        .unwrap();
    assert!(
        client
            .call::<TransportCommandMethod>(&command(3, TransportOp::Play, None, None))
            .unwrap()
            .accepted
    );
    f.shutdown();
    let lines = f.log_lines();
    let failed: Vec<_> = lines
        .iter()
        .filter(|line| line["evt"] == "tap.failed")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0]["f"],
        serde_json::json!({"step":"create","osError":3})
    );
}

#[test]
fn ended_links_report_once_and_exiting_remains_last() {
    for end in ["shutdown", "client", "guardian"] {
        let f = Fixture::new(false, "null", false);
        assert!(Client::connect(&f.run, "shell", None).is_err());
        let mut client = f.client();
        client.call::<EngineDescribeMethod>(&Empty {}).unwrap();
        let own = client.connection.stats().by_method["engine.describe"].clone();
        if end == "client" {
            client.connection.close(Duration::from_secs(1));
            let until = Instant::now() + HANG;
            loop {
                let found = f.log_lines().iter().any(|line| {
                    line["evt"] == "link.stats"
                        && line["f"]["peer"] == "core"
                        && line["f"]["peerPid"] == std::process::id()
                });
                assert!(
                    f.audio.0.lock().unwrap().try_wait().unwrap().is_none(),
                    "audio exited before live link.stats for core"
                );
                if found {
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "live audio link.stats deadline for core"
                );
                thread::sleep(Duration::from_millis(10));
            }
        }
        if end == "guardian" {
            f.guardian.close(Duration::ZERO);
            assert_eq!(f.audio.wait().code(), Some(1));
        } else {
            f.shutdown();
        }
        let lines = f.log_lines();
        assert_eq!(lines.last().unwrap()["evt"], "audio.exiting");
        let reports: Vec<_> = lines
            .iter()
            .filter(|line| line["evt"] == "link.stats")
            .collect();
        assert_eq!(reports.len(), 2, "end path {end}: {reports:?}");
        for peer in ["core", "guardian"] {
            let matching: Vec<_> = reports
                .iter()
                .filter(|line| line["f"]["peer"] == peer)
                .collect();
            assert_eq!(matching.len(), 1, "end path {end}, peer {peer}");
            let line = matching[0];
            assert_eq!(line["lvl"], "info");
            assert_eq!(line["f"]["peerPid"], std::process::id());
            if peer == "core" {
                let row = &line["f"]["stats"]["byMethod"]["engine.describe"];
                assert_eq!(row["msgsIn"], 1, "core engine.describe request count");
                assert_eq!(row["bytesIn"], own.bytes_out);
                assert_eq!(row["msgsOut"], own.msgs_in);
                assert_eq!(row["bytesOut"], own.bytes_in);
                assert_eq!(row["maxBytes"], own.max_bytes);
            } else if end != "guardian" {
                let row = &line["f"]["stats"]["byMethod"]["session.done"];
                assert_eq!(row["msgsOut"], 1, "guardian session.done count");
                assert!(row["bytesOut"].as_u64().unwrap() > 0);
            }
            let expected: std::collections::BTreeSet<_> = [
                "peer",
                "peerPid",
                "stats",
                "unsentFrames",
                "inboundWaits",
                "discardedEvents",
                "panickedThreads",
                "uncountedFrames",
                "uncountedBytes",
            ]
            .into_iter()
            .collect();
            assert_eq!(
                line["f"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<std::collections::BTreeSet<_>>(),
                expected
            );
        }
    }
}
#[test]
fn startup_admission_reconnection_and_log() {
    let f = Fixture::new(false, "null", false);
    assert_eq!(f.hello.role.0, "audio");
    assert_eq!(f.hello.instance, "audio-test");
    assert_eq!(f.hello.pid, f.audio.pid());
    assert_eq!(f.hello.process_start_time, f.audio.creation_time());
    for (role, pid) in [
        ("shell", None),
        ("probe", None),
        ("worker", None),
        ("core", Some(f.audio.pid())),
        ("test", None),
    ] {
        let error = Client::connect(&f.run, role, pid)
            .err()
            .expect("peer refused");
        let utai_ipc::SendError::Error(error) = error else {
            panic!("wrong refusal")
        };
        assert_eq!(error.code, "AUDIO_PEER_REFUSED");
        assert_eq!(error.params["role"], role);
        assert_eq!(error.params["pid"], pid.unwrap_or(std::process::id()));
    }
    let mut client = f.client();
    let (path, _) = f.source(
        "admission.wav",
        utai_audio_wav::SampleFormat::Int16,
        2,
        48000,
        4,
    );
    let loaded = project(&path, 4);
    let epoch = client
        .call::<EngineLoadProjectMethod>(&loaded)
        .unwrap()
        .epoch;
    assert_ne!(epoch, 0);
    let until = Instant::now() + HANG;
    let mut beats: Vec<Heartbeat> = vec![];
    loop {
        let sent = beats
            .windows(2)
            .map(|two| two[1].sent_qpc - two[0].sent_qpc);
        let apart_ms: Vec<_> = sent
            .map(|ticks| ticks * 1000 / f.hello.qpc_frequency)
            .collect();
        // A busy machine can hold a beat up, but not every one.
        if apart_ms
            .iter()
            .any(|ms| *ms < 2 * HEARTBEAT_INTERVAL_MS as i64)
        {
            break;
        }
        if let ConnectionEvent::Event(Event::Message(Envelope::Notification { method, params })) = f
            .guardian_events
            .recv_timeout(until.saturating_duration_since(Instant::now()))
            .unwrap_or_else(|error| panic!("{error}; the beats were {apart_ms:?} ms apart"))
            && method == "session.heartbeat"
        {
            beats.push(serde_json::from_value(params).unwrap());
        }
    }
    assert!(beats[1].seq > beats[0].seq);
    // Only a second core here: without diagnostics the role check already refuses `test`, so
    // test-while-core is checked in the diagnostic build.
    let error = Client::connect(&f.run, "core", None)
        .err()
        .expect("occupied session refused");
    assert!(
        matches!(error, utai_ipc::SendError::Error(e) if e.code == "AUDIO_PEER_REFUSED" && e.params["role"] == "core" && e.params["pid"] == std::process::id())
    );
    drop(client);
    let mut client = f.reconnect();
    assert_eq!(
        client
            .call::<EngineDescribeMethod>(&Empty {})
            .unwrap()
            .epoch,
        epoch
    );
    assert_eq!(
        client
            .call::<EngineLoadProjectMethod>(&loaded)
            .unwrap()
            .epoch,
        epoch
    );
    f.shutdown();
    let log = f
        .folder
        .0
        .join("logs")
        .join(format!("audio-test.{}.0.jsonl", &f.run.as_str()[..8]));
    let lines: Vec<serde_json::Value> = fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(lines[0]["evt"], "audio.started");
    // At a sign-out Windows ends audio after the guardian.
    assert_eq!(lines[2]["evt"], "shutdown.level");
    assert_eq!(lines[2]["lvl"], "info");
    let level = serde_json::json!({"level": "0x27D", "flags": 0, "osError": null});
    assert_eq!(lines[2]["f"], level);
    assert!(
        lines
            .iter()
            .any(|v| v["evt"] == "stream.open" && v["f"]["kind"] == "null")
    );
    assert!(
        lines
            .iter()
            .any(|v| v["evt"] == "audio.sessionRefused" && v["code"] == "AUDIO_PEER_REFUSED")
    );
    assert_eq!(lines.last().unwrap()["evt"], "audio.exiting");
    assert_eq!(lines.last().unwrap()["f"]["exitCode"], 0);
}
#[test]
fn loads_cache_refusals_and_ordered_export_snapshot() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    let mut p = mix_project(&f);
    let valid = c.send::<EngineLoadProjectMethod>(&p);
    let mut invalid_rate = p.clone();
    invalid_rate.sample_rate_hz = 7999;
    let invalid = c.send::<EngineLoadProjectMethod>(&invalid_rate);
    let first=c.find(|e|matches!(e,Envelope::Response{id,..}|Envelope::Error{id:Some(id),..} if *id==valid || *id==invalid));
    assert!(
        matches!(first,Envelope::Response{id,..} if id==valid),
        "load answers retain arrival order including rate refusals"
    );
    assert!(matches!(c.answer(&invalid),Envelope::Error{error,..} if error.code==-32602));
    let mut invalid = p.clone();
    invalid.sample_rate_hz = 7999;
    assert_eq!(
        c.call::<EngineLoadProjectMethod>(&invalid)
            .unwrap_err()
            .code,
        -32602
    );
    let epoch = c.call::<EngineLoadProjectMethod>(&p).unwrap().epoch;
    assert_eq!(c.call::<EngineLoadProjectMethod>(&p).unwrap().epoch, epoch);
    assert_eq!(
        c.call::<EngineApplyEditsMethod>(&ApplyEdits {
            revision: 1,
            edits: vec![]
        })
        .unwrap_err()
        .code,
        -32601
    );
    let run = f.export("baseline", 96000, SampleFormat::Float, 32);
    assert_eq!(run_export(&mut c, &run).outcome, Outcome::Completed);
    let baseline = utai_audio_decode::decode_file(&run.output_path).unwrap();
    let bad = f.folder.0.join("bad.wav");
    fs::write(&bad, b"broken").unwrap();
    let unsupported = f.folder.0.join("unsupported.wav");
    let mut bytes = fs::read(&p.graph.tracks[0].clips[0].source_path).unwrap();
    bytes[20..22].copy_from_slice(&2_u16.to_le_bytes());
    fs::write(&unsupported, bytes).unwrap();
    let (rate, _) = f.source("rate.wav", utai_audio_wav::SampleFormat::Int16, 1, 44100, 4);
    for (path, start, length, code) in [
        (
            f.folder.0.join("absent.wav").to_string_lossy().into_owned(),
            0,
            4,
            "STORAGE_CANNOT_READ",
        ),
        (bad.to_string_lossy().into_owned(), 0, 4, "DECODE_CORRUPT"),
        (
            unsupported.to_string_lossy().into_owned(),
            0,
            4,
            "DECODE_UNSUPPORTED_FORMAT",
        ),
        (rate, 0, 4, "DECODE_RATE_MISMATCH"),
        (
            p.graph.tracks[0].clips[0].source_path.clone(),
            0,
            96001,
            "AUDIO_CLIP_BEYOND_SOURCE",
        ),
        (
            p.graph.tracks[0].clips[0].source_path.clone(),
            -1,
            4,
            "AUDIO_CLIP_BEYOND_SOURCE",
        ),
    ] {
        let mut refused = p.clone();
        refused.revision = 2;
        let clip = &mut refused.graph.tracks[0].clips[0];
        clip.clip_id = "distinctive-refused-clip".into();
        clip.source_path = path.clone();
        clip.source_start_frame = start;
        clip.length_frames = length;
        let e = c.call::<EngineLoadProjectMethod>(&refused).unwrap_err();
        assert_eq!(e.data.code, code);
        assert_eq!(e.data.params["path"], path);
        assert!(e.data.english_detail.contains("distinctive-refused-clip"));
        assert!(e.data.english_detail.contains(&path));
        if code == "STORAGE_CANNOT_READ" {
            assert_eq!(e.data.params["os_error"], 2);
        }
        if code == "DECODE_RATE_MISMATCH" {
            assert_eq!(e.data.params["file_rate_hz"], 44100);
            assert_eq!(e.data.params["project_rate_hz"], 48000);
        }
        if code == "AUDIO_CLIP_BEYOND_SOURCE" {
            assert_eq!(e.data.params["source_frames"], 96000);
        }
        // The mixer keeps its project. An export needs a load that did not fail.
        let engine = c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
        assert_eq!(engine.loaded_revision, 1);
        let run = f.export("after-refusal", 96000, SampleFormat::Float, 32);
        assert_eq!(run_export(&mut c, &run).error.unwrap(), e.data);
        assert_eq!(c.call::<EngineLoadProjectMethod>(&p).unwrap().epoch, epoch);
        assert_eq!(run_export(&mut c, &run).outcome, Outcome::Completed);
        assert_bits(
            &baseline.samples,
            &utai_audio_decode::decode_file(&run.output_path)
                .unwrap()
                .samples,
        );
    }
    p.revision = 7;
    p.graph.tracks[0].mute = true;
    let load = c.send::<EngineLoadProjectMethod>(&p);
    let mut run = f.export("pending-load", 96000, SampleFormat::Float, 32);
    run.revision = 7;
    let export = c.send::<ExportRunMethod>(&run);
    c.answer(&load);
    c.answer(&export);
    assert_eq!(finished(&mut c, "pending-load").outcome, Outcome::Completed);
    let mut expected = f.export("after-pending-load", 96000, SampleFormat::Float, 32);
    expected.revision = 7;
    run_export(&mut c, &expected);
    let pending = utai_audio_decode::decode_file(&run.output_path).unwrap();
    assert_bits(
        &pending.samples,
        &utai_audio_decode::decode_file(&expected.output_path)
            .unwrap()
            .samples,
    );
    assert!(
        pending
            .samples
            .iter()
            .zip(&baseline.samples)
            .any(|(a, b)| a.to_bits() != b.to_bits())
    );
    let log = fs::read_to_string(
        f.folder
            .0
            .join("logs")
            .join(format!("audio-test.{}.0.jsonl", &f.run.as_str()[..8])),
    )
    .unwrap();
    let loads: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .filter(|v| v["evt"] == "audio.loaded")
        .collect();
    assert_eq!(loads[0]["f"]["decodedFiles"], 3);
    assert_eq!(loads[1]["f"]["decodedFiles"], 0);
    f.shutdown();
}
#[test]
fn identity_exports_and_negative_zero_bus_rule() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    for (format, sample, bits) in [
        (utai_audio_wav::SampleFormat::Int16, SampleFormat::Int, 16),
        (utai_audio_wav::SampleFormat::Int24, SampleFormat::Int, 24),
        (
            utai_audio_wav::SampleFormat::Float32,
            SampleFormat::Float,
            32,
        ),
    ] {
        let (path, _) = f.source("identity.wav", format, 2, 48000, 4096);
        let p = project(&path, 4096);
        c.call::<EngineLoadProjectMethod>(&p).unwrap();
        let run = f.export("identity-export", 4096, sample, bits);
        assert_eq!(run_export(&mut c, &run).outcome, Outcome::Completed);
        assert_bits(
            &utai_audio_decode::decode_file(&path).unwrap().samples,
            &utai_audio_decode::decode_file(&run.output_path)
                .unwrap()
                .samples,
        );
    }
    use utai_audio_wav::Encoder;
    let path = f.folder.0.join("negative-zero.wav");
    let mut writer = utai_audio_wav::WavWriter::create(
        &path,
        utai_audio_wav::Spec {
            sample_rate: 48000,
            channels: 2,
            format: utai_audio_wav::SampleFormat::Float32,
        },
        1,
    )
    .unwrap();
    writer.write_frames(&[-0.0, -0.0]).unwrap();
    writer.finish().unwrap();
    drop(writer);
    assert_eq!(
        utai_audio_decode::decode_file(&path).unwrap().samples[0].to_bits(),
        0x80000000
    );
    c.call::<EngineLoadProjectMethod>(&project(&path.to_string_lossy(), 1))
        .unwrap();
    let run = f.export("positive-zero", 1, SampleFormat::Float, 32);
    assert_eq!(run_export(&mut c, &run).outcome, Outcome::Completed);
    assert_eq!(
        utai_audio_decode::decode_file(run.output_path)
            .unwrap()
            .samples
            .iter()
            .map(|s| s.to_bits())
            .collect::<Vec<_>>(),
        vec![0, 0]
    );
    f.shutdown();
}
#[test]
fn transport_sequence_positions_and_output_unavailable() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    let epoch = c.call::<EngineDescribeMethod>(&Empty {}).unwrap().epoch;
    let mut state = TransportState::Stopped;
    let mut paused_frame = None;
    for (index, (op, frame, range, accepted, expected)) in [
        (TransportOp::Seek, Some(123), None, true, Some(123)),
        (TransportOp::Play, None, None, true, Some(123)),
        (TransportOp::Seek, Some(999), None, true, Some(999)),
        (TransportOp::Stop, None, None, true, Some(123)),
        (TransportOp::Seek, None, None, false, None),
        (TransportOp::Seek, Some(-1), None, false, None),
        (
            TransportOp::SetLoop,
            None,
            Some(Loop {
                enabled: false,
                start_frame: 0,
                end_frame: 0,
            }),
            true,
            Some(123),
        ),
        (
            TransportOp::SetLoop,
            None,
            Some(Loop {
                enabled: true,
                start_frame: 0,
                end_frame: 0,
            }),
            false,
            None,
        ),
        (TransportOp::Play, None, None, true, Some(123)),
        (TransportOp::Seek, Some(5000), None, true, Some(5000)),
        (TransportOp::Pause, None, None, true, None),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = index as u64 + 1;
        let next = match op {
            TransportOp::Play => TransportState::Playing,
            TransportOp::Pause => TransportState::Paused,
            TransportOp::Stop => TransportState::Stopped,
            _ => state.clone(),
        };
        let result = c
            .call::<TransportCommandMethod>(&command(seq, op, frame, range))
            .unwrap();
        assert_eq!((result.seq, result.accepted), (seq, accepted));
        if accepted {
            state = next;
        }
        assert_eq!(result.state, state);
        if accepted {
            let notice = c.notice::<TransportStateChangedMethod>();
            assert_eq!((notice.seq, notice.epoch), (seq, epoch));
            assert_eq!(notice.state, state);
            if let Some(expected) = expected {
                assert_eq!(notice.frame, expected);
            }
            if state == TransportState::Paused {
                assert!(notice.frame >= 5000);
                assert_ne!(notice.frame, 123);
                paused_frame = Some(notice.frame);
            }
        } else {
            c.assert_no_notice("transport.stateChanged");
        }
    }
    let description = c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
    let paused = paused_frame.unwrap();
    assert_eq!(description.transport.state, TransportState::Paused);
    assert_eq!(description.transport.frame, paused);
    assert_eq!(description.transport.epoch, epoch);
    let result = c
        .call::<TransportCommandMethod>(&command(99, TransportOp::Play, None, None))
        .unwrap();
    assert_eq!(result.state, TransportState::Playing);
    let notice = c.notice::<TransportStateChangedMethod>();
    assert_eq!(notice.frame, paused);
    assert_eq!(notice.state, TransportState::Playing);
    assert_eq!(notice.epoch, epoch);
    // A seek beyond an enabled loop's end must stay there while playing.
    let result = c
        .call::<TransportCommandMethod>(&command(
            100,
            TransportOp::SetLoop,
            None,
            Some(Loop {
                enabled: true,
                start_frame: 10,
                end_frame: 20,
            }),
        ))
        .unwrap();
    assert_eq!(result.state, TransportState::Playing);
    let notice = c.notice::<TransportStateChangedMethod>();
    assert_eq!(notice.state, TransportState::Playing);
    assert_eq!(notice.epoch, epoch);
    let result = c
        .call::<TransportCommandMethod>(&command(101, TransportOp::Seek, Some(9000), None))
        .unwrap();
    assert_eq!(result.state, TransportState::Playing);
    let notice = c.notice::<TransportStateChangedMethod>();
    assert_eq!((notice.frame, notice.epoch), (9000, epoch));
    assert_eq!(notice.state, TransportState::Playing);
    wait_until(|| {
        c.call::<EngineDescribeMethod>(&Empty {})
            .unwrap()
            .transport
            .frame
            > 9000
    });
    f.shutdown();
    let f = Fixture::new(
        false,
        "id:{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}",
        false,
    );
    let mut c = f.client();
    assert_eq!(
        c.call::<TransportCommandMethod>(&command(1, TransportOp::Play, None, None))
            .unwrap_err()
            .data
            .code,
        "AUDIO_OUTPUT_OPEN_FAILED"
    );
    c.assert_no_notice("transport.stateChanged");
    assert_eq!(
        c.call::<EngineDescribeMethod>(&Empty {})
            .unwrap()
            .transport
            .state,
        TransportState::Stopped
    );
    f.shutdown();
}
#[test]
fn audio_tells_where_it_plays_until_it_pauses() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Seek, Some(500), None))
        .unwrap();
    c.notice::<TransportStateChangedMethod>();
    c.assert_no_notice("transport.position");
    c.call::<TransportCommandMethod>(&command(2, TransportOp::Play, None, None))
        .unwrap();
    let playing = c.notice::<TransportStateChangedMethod>();
    let mut last = playing.frame;
    for _ in 0..2 {
        let told = c.notice::<TransportPositionMethod>();
        assert_eq!(told.epoch, playing.epoch);
        assert!(told.frame > last, "{} after {last}", told.frame);
        last = told.frame;
    }
    c.call::<TransportCommandMethod>(&command(3, TransportOp::Pause, None, None))
        .unwrap();
    assert!(c.notice::<TransportStateChangedMethod>().frame >= last);
    // What came before the pause.
    c.saved.clear();
    c.assert_no_notice("transport.position");
    f.shutdown();
}
#[test]
fn a_place_from_before_the_first_project_is_kept_until_a_play_goes_on_from_there() {
    // The output runs at 48000 Hz before, so the other rate opens it again.
    for rate in [48000, 44100] {
        let f = Fixture::new(false, "null", false);
        let mut c = f.client();
        for command in [
            command(1, TransportOp::Seek, Some(1400), None),
            command(2, TransportOp::Pause, None, None),
        ] {
            let answer = c.call::<TransportCommandMethod>(&command).unwrap();
            assert!(answer.accepted);
        }
        let format = utai_audio_wav::SampleFormat::Int16;
        let (path, _) = f.source("place.wav", format, 2, rate, 4096);
        let mut p = project(&path, 4096);
        p.sample_rate_hz = rate;
        c.call::<EngineLoadProjectMethod>(&p).unwrap();
        let place = transport(&mut c);
        assert_eq!((place.state, place.frame), (TransportState::Paused, 1400));
        c.call::<TransportCommandMethod>(&command(3, TransportOp::Play, None, None))
            .unwrap();
        c.call::<TransportCommandMethod>(&command(4, TransportOp::Stop, None, None))
            .unwrap();
        // Stop goes back to where the Play began.
        let place = transport(&mut c);
        assert_eq!((place.state, place.frame), (TransportState::Stopped, 1400));
        f.shutdown();
    }
}
/// A Play of a user who knows of so many Stops.
fn play(client: &mut Client, seq: u64, stops: u32) -> TransportResult {
    let play = TransportCommand {
        stops: Some(stops),
        ..command(seq, TransportOp::Play, None, None)
    };
    client.call::<TransportCommandMethod>(&play).unwrap()
}
#[test]
fn a_stop_of_the_guardian_ends_playback_and_refuses_every_play_that_is_older() {
    use TransportState::{Playing, Stopped};
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&mix_project(&f)).unwrap();
    let long = f.export("long", 300_000_000, SampleFormat::Int, 16);
    assert!(c.call::<ExportRunMethod>(&long).unwrap().accepted);
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Seek, Some(500), None))
        .unwrap();
    assert!(play(&mut c, 2, 0).accepted);
    for _ in 0..2 {
        c.notice::<TransportStateChangedMethod>();
    }
    wait_until(|| transport(&mut c).frame > 500);

    // A count that audio knows already stops nothing.
    assert!(!f.stop_all(0));
    assert_eq!(transport(&mut c).state, Playing);
    c.assert_no_notice("transport.stateChanged");
    let started = transport(&mut c).frame;
    wait_until(|| transport(&mut c).frame > started);

    assert!(f.stop_all(1));
    let stopped = c.notice::<TransportStateChangedMethod>();
    // As after a Stop: back to where the Play began.
    assert_eq!((&stopped.state, stopped.frame), (&Stopped, 500));
    assert_eq!((stopped.seq, stopped.stops), (2, 1));
    assert_eq!(transport(&mut c), stopped);

    // Two that core had held, and a Seek, which no Stop makes old.
    for seq in [3, 4] {
        let refused = play(&mut c, seq, 0);
        assert_eq!((refused.accepted, refused.state), (false, Stopped));
    }
    c.assert_no_notice("transport.stateChanged");
    let seek = TransportCommand {
        stops: Some(0),
        ..command(5, TransportOp::Seek, Some(900), None)
    };
    assert!(c.call::<TransportCommandMethod>(&seek).unwrap().accepted);
    assert_eq!(c.notice::<TransportStateChangedMethod>().frame, 900);
    assert!(!play(&mut c, 6, 0).accepted);
    assert_eq!(transport(&mut c).state, Stopped);

    // The next Play of a user who has heard of the Stop, or of somebody who does not count.
    assert!(play(&mut c, 7, 1).accepted);
    let playing = c.notice::<TransportStateChangedMethod>();
    assert_eq!((playing.state, playing.stops), (Playing, 1));
    c.call::<TransportCommandMethod>(&command(8, TransportOp::Stop, None, None))
        .unwrap();
    assert_eq!(c.notice::<TransportStateChangedMethod>().state, Stopped);

    // Nothing plays, but the pages need the new count.
    assert!(f.stop_all(2));
    let stopped = c.notice::<TransportStateChangedMethod>();
    assert_eq!((stopped.state, stopped.stops), (Stopped, 2));
    c.call::<TransportCommandMethod>(&command(9, TransportOp::Play, None, None))
        .unwrap();
    assert_eq!(c.notice::<TransportStateChangedMethod>().state, Playing);

    // No Stop has touched the export.
    let described = c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
    assert_eq!(described.exports.len(), 1);
    assert_eq!(described.exports[0].finished, None);
    f.shutdown();
}
#[test]
fn a_play_from_before_a_stop_of_the_guardian_opens_no_output() {
    let missing = "id:{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}";
    let f = Fixture::new(false, missing, false);
    let mut c = f.client();
    assert!(f.stop_all(1));
    assert!(!play(&mut c, 1, 0).accepted);
    let newer = TransportCommand {
        stops: Some(1),
        ..command(2, TransportOp::Play, None, None)
    };
    let error = c.call::<TransportCommandMethod>(&newer).unwrap_err();
    assert_eq!(error.data.code, "AUDIO_OUTPUT_OPEN_FAILED");
    f.shutdown();
}
#[test]
fn audio_lets_core_in_after_the_first_word_of_the_guardian() {
    let f = Fixture::silent();
    let run = f.run.clone();
    let (ready, is_ready) = std::sync::mpsc::channel();
    let connecting = thread::spawn(move || {
        let client = Client::connect(&run, "core", None).unwrap();
        let _ = ready.send(());
        client
    });
    // Its link stands, and audio says nothing over it.
    let early = is_ready.recv_timeout(Duration::from_millis(300));
    assert!(f.stop_all(3));
    let mut c = connecting.join().unwrap();
    assert!(early.is_err(), "core was let in before the first stopAll");
    assert_eq!(transport(&mut c).stops, 3);
    assert!(!play(&mut c, 1, 2).accepted);
    assert!(play(&mut c, 2, 3).accepted);
    f.shutdown();
}
#[test]
fn exports_formats_progress_snapshot_ranges_cancellation_and_refusals() {
    let start = Instant::now();
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    let empty = f.export("no-project", 4, SampleFormat::Int, 16);
    let end = run_export(&mut c, &empty);
    assert_eq!(end.outcome, Outcome::Failed);
    assert_eq!(end.error.unwrap().code, "AUDIO_NO_PROJECT");
    let absent = f.folder.0.join("absent.wav").to_string_lossy().into_owned();
    let refused = c.call::<EngineLoadProjectMethod>(&project(&absent, 4));
    let end = run_export(&mut c, &empty);
    assert_eq!(end.error.unwrap(), refused.unwrap_err().data);
    let p = mix_project(&f);
    c.call::<EngineLoadProjectMethod>(&p).unwrap();
    for (index, (sample, bits, header, tag)) in [
        (SampleFormat::Int, 16, 44, 1),
        (SampleFormat::Int, 24, 68, 65534),
        (SampleFormat::Int, 32, 68, 65534),
        (SampleFormat::Float, 32, 56, 3),
    ]
    .into_iter()
    .enumerate()
    {
        let run = f.export(&format!("format-{index}"), 96000, sample, bits);
        fs::write(&run.output_path, b"old").unwrap();
        assert!(c.call::<ExportRunMethod>(&run).unwrap().accepted);
        let mut progress = 0;
        loop {
            let event=c.find(|m|matches!(m,Envelope::Notification{method,params} if (method=="export.progress"||method=="export.finished") && params["taskId"]==run.task_id));
            if let Envelope::Notification { method, params } = event {
                if method == "export.finished" {
                    assert_eq!(params["outcome"], "completed");
                    break;
                }
                let n = params["renderedFrames"].as_u64().unwrap();
                assert!(n >= progress);
                progress = n;
            }
        }
        assert_eq!(progress, 96000);
        assert!(!std::path::Path::new(&run.temp_path).exists());
        let bytes = fs::read(&run.output_path).unwrap();
        assert_wav_header(&bytes, tag, bits, 48000, 96000);
        assert_eq!(bytes.len(), header + 96000 * 2 * usize::from(bits / 8));
    }
    let full = f.export("full", 96000, SampleFormat::Float, 32);
    run_export(&mut c, &full);
    let mut part = f.export("part", 70000, SampleFormat::Float, 32);
    part.range_frames.start_frame = 12345;
    run_export(&mut c, &part);
    let full = utai_audio_decode::decode_file(full.output_path).unwrap();
    assert_bits(
        &full.samples[12345 * 2..70000 * 2],
        &utai_audio_decode::decode_file(part.output_path)
            .unwrap()
            .samples,
    );
    let snapshot = f.export("snapshot", 96000, SampleFormat::Float, 32);
    let export_id = c.send::<ExportRunMethod>(&snapshot);
    let mut muted = p.clone();
    for t in &mut muted.graph.tracks {
        t.mute = true;
    }
    let load_id = c.send::<EngineLoadProjectMethod>(&muted);
    c.answer(&export_id);
    c.answer(&load_id);
    assert_eq!(finished(&mut c, "snapshot").outcome, Outcome::Completed);
    assert_bits(
        &full.samples,
        &utai_audio_decode::decode_file(snapshot.output_path)
            .unwrap()
            .samples,
    );
    for (format, bits, sample) in [
        (ExportFormat::Rf64, 16, SampleFormat::Int),
        (ExportFormat::W64, 16, SampleFormat::Int),
        (ExportFormat::Wav, 16, SampleFormat::Float),
        (ExportFormat::Wav, 24, SampleFormat::Float),
    ] {
        let mut run = f.export("unsupported", 1, sample, bits);
        run.format = format;
        let error = c.call::<ExportRunMethod>(&run).unwrap_err().data;
        assert_eq!(error.code, "EXPORT_FORMAT_UNSUPPORTED");
        assert_eq!(
            error.params["format"],
            serde_json::to_value(&run.format).unwrap()
        );
        assert_eq!(error.params["bit_depth"], bits);
        assert_eq!(
            error.params["sample_format"],
            serde_json::to_value(&run.sample_format).unwrap()
        );
    }
    let mut bad = f.export("bad-folder", 32, SampleFormat::Int, 16);
    bad.output_path = f
        .folder
        .0
        .join("absent/output.wav")
        .to_string_lossy()
        .into_owned();
    bad.temp_path = f
        .folder
        .0
        .join("absent/output.partial")
        .to_string_lossy()
        .into_owned();
    let result = run_export(&mut c, &bad);
    assert_eq!(result.outcome, Outcome::Failed);
    let error = result.error.unwrap();
    assert_eq!(error.code, "STORAGE_CANNOT_WRITE");
    assert_eq!(error.params["path"], bad.output_path);
    assert!(!std::path::Path::new(&bad.temp_path).exists());
    let too_large = f.export("too-large", 2_000_000_000, SampleFormat::Int, 32);
    let e = c.call::<ExportRunMethod>(&too_large).unwrap_err();
    assert_eq!(e.data.code, "EXPORT_TOO_LARGE");
    assert_eq!(e.data.params["limit_bytes"], 4294967295_u64);
    let empty = f.export("empty-range", 0, SampleFormat::Int, 16);
    assert_eq!(
        c.call::<ExportRunMethod>(&empty).unwrap_err().data.code,
        "EXPORT_RANGE_EMPTY"
    );
    let long = f.export("long", 300_000_000, SampleFormat::Int, 16);
    assert!(c.call::<ExportRunMethod>(&long).unwrap().accepted);
    // Single gaps depend on delivery through several threads, so only the mean spacing of the
    // intermediate notices is checked against the 100 ms send interval.
    let notices = 5;
    let mut previous = 0;
    let mut received = vec![];
    for _ in 0..notices {
        let event = c.find(|e| matches!(e,Envelope::Notification{method,params} if method=="export.progress" && params["taskId"]=="long"));
        let Envelope::Notification { params, .. } = event else {
            unreachable!()
        };
        let progress: ExportProgress = serde_json::from_value(params).unwrap();
        received.push(Instant::now());
        assert_eq!(
            progress.total_frames,
            (long.range_frames.end_frame - long.range_frames.start_frame) as u64
        );
        assert!(
            progress.rendered_frames >= previous
                && progress.rendered_frames < progress.total_frames
        );
        previous = progress.rendered_frames;
    }
    let mean = received[notices - 1].duration_since(received[0]) / (notices as u32 - 1);
    assert!(
        mean >= Duration::from_millis(80),
        "progress notices are {mean:?} apart on average"
    );
    assert!(!c.call::<ExportRunMethod>(&long).unwrap().accepted);
    for n in 0..3 {
        assert!(
            c.call::<ExportRunMethod>(&f.export(
                &format!("parallel-{n}"),
                300_000_000,
                SampleFormat::Int,
                16
            ))
            .unwrap()
            .accepted
        );
    }
    assert!(
        !c.call::<ExportRunMethod>(&f.export("fifth", 300_000_000, SampleFormat::Int, 16))
            .unwrap()
            .accepted
    );
    for task in ["long", "parallel-0", "parallel-1", "parallel-2"] {
        assert!(
            c.call::<TaskCancelMethod>(&TaskCancel {
                task_id: task.into()
            })
            .unwrap()
            .accepted
        );
        assert_eq!(finished(&mut c, task).outcome, Outcome::Cancelled);
        assert!(
            !c.call::<TaskCancelMethod>(&TaskCancel {
                task_id: task.into()
            })
            .unwrap()
            .accepted
        );
        assert!(!f.folder.0.join(format!("{task}.partial")).exists());
        assert!(!f.folder.0.join(format!("{task}.wav")).exists());
    }
    f.shutdown();
    eprintln!(
        "export suite duration: {:.3} s",
        start.elapsed().as_secs_f64()
    );
}
/// Core may have to name a revision whose load found no room in the queue, or whose load is on its way and will fail.
#[test]
fn an_export_renders_the_revision_that_it_names_or_fails_with_the_reason() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    let format = utai_audio_wav::SampleFormat::Int16;
    let (path, samples) = f.source("clip.wav", format, 2, 48000, 64);
    let absent = f.folder.0.join("absent.wav").to_string_lossy().into_owned();
    let load = |revision, path: &str| LoadProject {
        revision,
        ..project(path, 64)
    };
    let export = |c: &mut Client, revision| {
        let run = ExportRun {
            revision,
            ..f.export("named", 64, SampleFormat::Int, 16)
        };
        fs::write(&run.output_path, b"old").unwrap();
        let end = run_export(c, &run);
        assert!(!std::path::Path::new(&run.temp_path).exists());
        if end.outcome == Outcome::Completed {
            let decoded = utai_audio_decode::decode_file(&run.output_path).unwrap();
            assert_bits(&decoded.samples, &samples);
            return None;
        }
        assert_eq!(end.outcome, Outcome::Failed);
        assert_eq!(fs::read(&run.output_path).unwrap(), b"old");
        Some(end.error.unwrap())
    };
    c.call::<EngineLoadProjectMethod>(&load(1, &path)).unwrap();
    assert_eq!(export(&mut c, 1), None);
    // Nobody has sent the load of 2.
    let error = export(&mut c, 2).expect("audio has 1");
    assert_eq!(error.code, "AUDIO_NO_PROJECT");
    let mut invalid_rate = load(3, &path);
    invalid_rate.sample_rate_hz = 7999;
    for refused in [load(3, &absent), invalid_rate] {
        let id = c.send::<EngineLoadProjectMethod>(&refused);
        let error = export(&mut c, 3).expect("the load of 3 failed");
        let answer = c.answer(&id);
        assert!(
            matches!(&answer, Envelope::Error { error: refusal, .. } if refusal.data == error),
            "{error:?} {answer:?}"
        );
        // Every export says so until a load succeeds, also one of the project that still plays.
        assert_eq!(export(&mut c, 1), Some(error));
    }
    c.call::<EngineLoadProjectMethod>(&load(4, &path)).unwrap();
    assert_eq!(export(&mut c, 4), None);
    let error = export(&mut c, 1).expect("audio has 4");
    assert_eq!(error.code, "AUDIO_NO_PROJECT");
    f.shutdown();
    let mut named = f.log_lines();
    named.retain(|line| line["evt"] == "export.started");
    let named: Vec<_> = named.iter().map(|line| &line["f"]["revision"]).collect();
    assert_eq!(named, [1, 2, 3, 1, 3, 1, 4, 1]);
}
#[test]
fn playback_goes_on_without_core_until_it_is_held() {
    use utai_ipc::pipe::{self, PipeName, PipeSuffix};
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&mix_project(&f)).unwrap();
    c.call::<TransportCommandMethod>(&command(7, TransportOp::Play, None, None))
        .unwrap();
    wait_until(|| transport(&mut c).frame > 0);
    let first = transport(&mut c);
    drop(c);
    let mut c = f.reconnect();
    let next = c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
    assert_eq!(next.loaded_revision, 1);
    let next = next.transport;
    assert_eq!((next.seq, &next.state), (7, &TransportState::Playing));
    assert!(next.epoch == first.epoch && next.frame >= first.frame);
    wait_until(|| transport(&mut c).frame > next.frame);
    let long = f.export("long", 300_000_000, SampleFormat::Int, 16);
    assert!(c.call::<ExportRunMethod>(&long).unwrap().accepted);
    drop(c);

    // Neither a connection that says nothing nor one that audio refuses is a core.
    let name = PipeName::new(&f.run, PipeSuffix::Audio);
    let until = Instant::now() + HANG;
    let silent = pipe::connect(&name, "core", Some("audio"), Some(until)).unwrap();
    assert!(Client::connect(&f.run, "shell", None).is_err());
    let away = || {
        let mut lines = f.log_lines();
        lines.retain(|line| line["evt"] == "audio.coreAway");
        lines
    };
    wait_until(|| !away().is_empty());
    drop(silent);
    let mut c = f.reconnect();
    let described = c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
    // Only playback is held. The export goes on.
    let [export] = &described.exports[..] else {
        panic!("{:?}", described.exports)
    };
    assert_eq!((&export.run, &export.finished), (&long, &None));
    c.find(|event| {
        matches!(event, Envelope::Notification { method, params } if method == "export.progress"
            && params["renderedFrames"].as_u64() > Some(export.rendered_frames))
    });
    let held = described.transport;
    assert_eq!((held.seq, &held.state), (7, &TransportState::Held));
    assert!(held.frame > next.frame);
    let error = held.hold.clone().expect("why it is held").error;
    assert_eq!(error.code, "AUDIO_CORE_AWAY");
    assert_eq!(
        serde_json::json!(error.params),
        serde_json::json!({"seconds":5})
    );

    // The next core changes nothing. Only a Play goes on, from there.
    assert_eq!(transport(&mut c), held);
    c.assert_no_notice("transport.stateChanged");
    c.call::<TransportCommandMethod>(&command(8, TransportOp::Play, None, None))
        .unwrap();
    let playing = c.notice::<TransportStateChangedMethod>();
    assert_eq!(playing.state, TransportState::Playing);
    assert_eq!((playing.frame, playing.hold), (held.frame, None));
    wait_until(|| transport(&mut c).frame > held.frame);
    f.shutdown();
    let away = away();
    assert_eq!(away.len(), 1);
    assert_eq!(away[0]["code"], "AUDIO_CORE_AWAY");
    assert_eq!(away[0]["f"], serde_json::json!({"frame":held.frame}));
}
#[test]
fn a_stop_of_the_guardian_ends_playback_that_is_held() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Play, None, None))
        .unwrap();
    drop(c);
    let is_away = |line: &serde_json::Value| line["evt"] == "audio.coreAway";
    wait_until(|| f.log_lines().iter().any(is_away));
    assert!(f.stop_all(1));
    let stopped = transport(&mut f.reconnect());
    assert_eq!(stopped.state, TransportState::Stopped);
    assert_eq!((stopped.frame, stopped.stops, stopped.hold), (0, 1, None));
    f.shutdown();
}
#[test]
fn describe_tells_what_runs_and_how_the_last_exports_ended_also_to_the_next_core() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&mix_project(&f)).unwrap();
    let done = f.export("done", 96000, SampleFormat::Float, 32);
    let mut failing = f.export("failing", 32, SampleFormat::Int, 16);
    failing.temp_path = f.folder.0.join("absent/x").to_string_lossy().into_owned();
    let mut ended = vec![];
    for run in [done, failing] {
        let finished = run_export(&mut c, &run);
        let rendered = match finished.outcome {
            Outcome::Completed => 96000,
            _ => 0,
        };
        ended.push((run, rendered, Some(finished)));
    }
    assert_eq!(ended[1].2.as_ref().unwrap().outcome, Outcome::Failed);
    let states = |c: &mut Client| {
        let description = c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
        let states = description.exports.into_iter();
        let states = states.map(|state| (state.run, state.rendered_frames, state.finished));
        states.collect::<Vec<_>>()
    };
    assert_eq!(states(&mut c), ended);

    let long = f.export("long", 300_000_000, SampleFormat::Int, 16);
    assert!(c.call::<ExportRunMethod>(&long).unwrap().accepted);
    let progress = c.find(|event| {
        matches!(event, Envelope::Notification { method, params }
            if method == "export.progress" && params["taskId"] == "long")
    });
    let Envelope::Notification { params, .. } = progress else {
        unreachable!()
    };
    let rendered = params["renderedFrames"].as_u64().unwrap();
    let running = states(&mut c);
    assert_eq!((&running[0].0, &running[0].2), (&long, &None));
    assert!(running[0].1 >= rendered && running[0].1 < 300_000_000);
    assert_eq!(running[1..], ended);

    // This one ends when nobody is there to hear of it: it waits for a load, whose source is held until core has gone.
    let (source, _) = f.source("held.wav", utai_audio_wav::SampleFormat::Int16, 2, 48000, 8);
    let held = stall(&source);
    c.send::<EngineLoadProjectMethod>(&project(&source, 8));
    let frames = 96000;
    let unheard = f.export("unheard", i64::from(frames), SampleFormat::Int, 16);
    assert!(c.call::<ExportRunMethod>(&unheard).unwrap().accepted);
    drop(c);
    let line = |event: &str, task: Option<&str>| {
        let lines = f.log_lines();
        lines
            .iter()
            .position(|line| line["evt"] == event && line["f"]["taskId"].as_str() == task)
    };
    wait_until(|| line("audio.sessionEnded", None).is_some());
    drop(held);
    wait_until(|| line("export.ended", Some("unheard")).is_some());
    assert!(line("audio.sessionEnded", None) < line("export.ended", Some("unheard")));
    let bytes = fs::read(&unheard.output_path).unwrap();
    assert_wav_header(&bytes, 1, 16, 48000, frames);
    let end = ExportFinished {
        task_id: "unheard".into(),
        outcome: Outcome::Completed,
        error: None,
    };
    ended.push((unheard, u64::from(frames), Some(end)));

    // The other one still runs. The next core hears of its progress and can cancel it.
    let mut c = f.reconnect();
    wait_until(|| states(&mut c)[0].1 > running[0].1);
    let last = states(&mut c);
    assert_eq!((&last[0].0, &last[0].2), (&long, &None));
    assert_eq!(last[1..], ended);
    c.find(|event| {
        matches!(event, Envelope::Notification { method, params } if method == "export.progress"
            && params["taskId"] == "long" && params["renderedFrames"].as_u64() > Some(last[0].1))
    });
    c.assert_no_notice("export.finished");
    let task_id = long.task_id.clone();
    let cancelled = c.call::<TaskCancelMethod>(&TaskCancel { task_id }).unwrap();
    assert!(cancelled.accepted);
    assert_eq!(finished(&mut c, "long").outcome, Outcome::Cancelled);
    f.shutdown();
}
#[test]
fn shutdown_cancels_export_and_guardian_loss_exits() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&mix_project(&f)).unwrap();
    let run = f.export("shutdown", 300_000_000, SampleFormat::Int, 16);
    assert!(c.call::<ExportRunMethod>(&run).unwrap().accepted);
    wait_until(|| fs::metadata(&run.temp_path).is_ok_and(|m| m.len() > 44));
    f.shutdown();
    assert_eq!(finished(&mut c, "shutdown").outcome, Outcome::Cancelled);
    assert!(!std::path::Path::new(&run.temp_path).exists());
    assert!(!std::path::Path::new(&run.output_path).exists());
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&mix_project(&f)).unwrap();
    let run = f.export("guardian-loss", 300_000_000, SampleFormat::Int, 16);
    assert!(c.call::<ExportRunMethod>(&run).unwrap().accepted);
    wait_until(|| fs::metadata(&run.temp_path).is_ok_and(|m| m.len() > 44));
    f.guardian.close(Duration::ZERO);
    assert_eq!(f.audio.wait().code(), Some(1));
    assert_eq!(
        finished(&mut c, "guardian-loss").outcome,
        Outcome::Cancelled
    );
    assert!(!std::path::Path::new(&run.temp_path).exists());
    assert!(!std::path::Path::new(&run.output_path).exists());
}
#[cfg(feature = "diag")]
#[test]
fn diagnostic_test_admission_and_null_tap_matches_export() {
    let start = Instant::now();
    let f = Fixture::new(true, "null", true);
    let core = f.client();
    let error = Client::connect(&f.run, "test", None)
        .err()
        .expect("test while core is open is refused");
    assert!(
        matches!(error,utai_ipc::SendError::Error(e) if e.code=="AUDIO_PEER_REFUSED" && e.params["role"] == "test" && e.params["pid"] == std::process::id())
    );
    drop(core);
    let until = Instant::now() + HANG;
    let mut c = loop {
        match Client::connect(&f.run, "test", None) {
            Ok(c) => break c,
            Err(utai_ipc::SendError::Error(e))
                if e.code == "AUDIO_PEER_REFUSED" && Instant::now() < until =>
            {
                thread::sleep(Duration::from_millis(10))
            }
            other => panic!("diagnostic reconnect: {:?}", other.err()),
        }
    };

    let p = mix_project(&f);
    c.call::<EngineLoadProjectMethod>(&p).unwrap();
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Seek, Some(0), None))
        .unwrap();
    c.call::<TransportCommandMethod>(&command(2, TransportOp::Play, None, None))
        .unwrap();
    wait_until(|| {
        fs::metadata(f.folder.0.join("tap.wav")).is_ok_and(|m| m.len() >= 56 + 96000 * 8)
    });
    c.call::<TransportCommandMethod>(&command(3, TransportOp::Stop, None, None))
        .unwrap();
    let tap = utai_audio_decode::decode_file(f.folder.0.join("tap.wav")).unwrap();
    assert!(tap.frames >= 96000);
    let run = f.export("tap-export", 96000, SampleFormat::Float, 32);
    assert_eq!(run_export(&mut c, &run).outcome, Outcome::Completed);
    assert_bits(
        &tap.samples[..96000 * 2],
        &utai_audio_decode::decode_file(run.output_path)
            .unwrap()
            .samples,
    );
    f.shutdown();
    eprintln!("tap test duration: {:.3} s", start.elapsed().as_secs_f64());
}

fn assert_wav_header(bytes: &[u8], tag: u16, bits: u16, rate: u32, frames: u32) {
    let word = |at| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let dword = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let align = 2 * (bits / 8);
    let data = frames * u32::from(align);
    let fmt_size = if tag == 65534 { 40 } else { 16 };
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(dword(4), bytes.len() as u32 - 8);
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"fmt ");
    assert_eq!(dword(16), fmt_size);
    assert_eq!(word(20), tag);
    assert_eq!(word(22), 2);
    assert_eq!(dword(24), rate);
    assert_eq!(dword(28), rate * u32::from(align));
    assert_eq!(word(32), align);
    assert_eq!(word(34), bits);
    let data_at = if tag == 65534 {
        assert_eq!(word(36), 22);
        assert_eq!(word(38), bits);
        assert_eq!(dword(40), 3);
        assert_eq!(
            &bytes[44..60],
            &[1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]
        );
        60
    } else if tag == 3 {
        assert_eq!(&bytes[36..40], b"fact");
        assert_eq!(dword(40), 4);
        assert_eq!(dword(44), frames);
        48
    } else {
        36
    };
    assert_eq!(&bytes[data_at..data_at + 4], b"data");
    assert_eq!(dword(data_at + 4), data);
    assert_eq!(bytes.len(), data_at + 8 + data as usize);
}
#[test]
fn project_rate_reopens_null_and_exports_at_source_rate_without_moving_transport() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Seek, Some(5000), None))
        .unwrap();
    c.notice::<TransportStateChangedMethod>();
    c.call::<TransportCommandMethod>(&command(2, TransportOp::Play, None, None))
        .unwrap();
    c.notice::<TransportStateChangedMethod>();
    // The play start is 5000; a frame past it shows that the output has played from there, so
    // a reopen that went back to the play start would be seen below.
    let mut before = c.call::<EngineDescribeMethod>(&Empty {}).unwrap().transport;
    wait_until(|| {
        before = c.call::<EngineDescribeMethod>(&Empty {}).unwrap().transport;
        before.frame > 5000
    });
    assert_eq!(before.state, TransportState::Playing);
    let (path, _) = f.source(
        "other-rate.wav",
        utai_audio_wav::SampleFormat::Int16,
        2,
        44100,
        4096,
    );
    let mut p = project(&path, 4096);
    p.sample_rate_hz = 44100;
    c.call::<EngineLoadProjectMethod>(&p).unwrap();
    let after = c.call::<EngineDescribeMethod>(&Empty {}).unwrap().transport;
    assert_eq!(after.state, TransportState::Playing);
    assert_eq!(after.epoch, before.epoch);
    assert!(
        after.frame >= before.frame,
        "the reopen moved the position back from {} to {}",
        before.frame,
        after.frame
    );
    let run = f.export("other-rate-export", 4096, SampleFormat::Int, 16);
    assert_eq!(run_export(&mut c, &run).outcome, Outcome::Completed);
    assert_wav_header(&fs::read(&run.output_path).unwrap(), 1, 16, 44100, 4096);
    f.shutdown();
    let text = fs::read_to_string(
        f.folder
            .0
            .join("logs")
            .join(format!("audio-test.{}.0.jsonl", &f.run.as_str()[..8])),
    )
    .unwrap();
    let opens: Vec<_> = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|v| v["evt"] == "stream.open")
        .collect();
    assert_eq!(opens[0]["f"]["sampleRateHz"], 48000);
    assert!(opens.iter().any(|v| v["f"]["sampleRateHz"] == 44100));
}
/// Starts exports until one is past its commit point, and returns that one with the handle that
/// keeps its output path from being replaced.
///
/// - The handle is open without sharing, so every rename over the output path fails with a sharing
///   error, and a worker past its commit point retries the rename for about one second.
/// - The worker writes the sizes into the header of its temporary file last, then flushes the file
///   and takes its commit point.
/// - `task.cancel` then proves that the commit point was passed: it is accepted only while the job
///   is running, and the job's status never goes back from committing to running. If it is accepted,
///   the worker was held between the header and the commit point; that export is cancelled and
///   another one tries again, so a missed window can never pass.
/// - The worker has the temporary file open during its commit, so nobody can open it without sharing.
fn export_held_in_its_commit(f: &Fixture, c: &mut Client) -> (ExportRun, fs::File) {
    let frames = 96000;
    // 16-bit stereo: a 44-byte header and four bytes per frame.
    let length = 44 + frames as u64 * 4;
    for attempt in 0..3 {
        let run = f.export(&format!("commit-{attempt}"), frames, SampleFormat::Int, 16);
        fs::write(&run.output_path, b"kept by the test").unwrap();
        let held = hold(&run.output_path, 0).unwrap();
        assert!(c.call::<ExportRunMethod>(&run).unwrap().accepted);
        await_finished_export_file(&run.temp_path, length);
        // Time for the flush and for the first try of the rename; task.cancel checks the commit point. A slow
        // disk gets more of it with each attempt, but at least half of the retries are left for the caller.
        thread::sleep(Duration::from_millis(100 << attempt));
        let cancel = TaskCancel {
            task_id: run.task_id.clone(),
        };
        if !c.call::<TaskCancelMethod>(&cancel).unwrap().accepted {
            let taken = hold(&run.temp_path, 0).map_err(|error| error.raw_os_error());
            assert_eq!(taken.unwrap_err(), Some(32));
            return (run, held);
        }
        assert_eq!(finished(c, &run.task_id).outcome, Outcome::Cancelled);
        eprintln!("commit attempt {attempt}: the cancellation came before the commit point");
    }
    panic!("no export was past its commit point in three attempts");
}
/// Whoever opens this file next waits until the file that this gives is closed, as for a slow disk.
fn stall(path: &str) -> fs::File {
    use std::{io, os::windows::fs::OpenOptionsExt, ptr};
    use windows_sys::Win32::{
        Storage::FileSystem::FILE_FLAG_OVERLAPPED,
        System::IO::{DeviceIoControl, OVERLAPPED},
    };
    /// Of winioctl.h: every other open breaks this oplock and waits for the end of it.
    const FSCTL_REQUEST_BATCH_OPLOCK: u32 = 0x0009_0008;
    let until = Instant::now() + HANG;
    loop {
        let mut options = fs::OpenOptions::new();
        options.read(true).custom_flags(FILE_FLAG_OVERLAPPED);
        let file = options.open(path).unwrap();
        // Windows writes to it when the oplock ends, so it stays for ever.
        let request = Box::leak(Box::new(OVERLAPPED::default()));
        // SAFETY: The request takes no buffers, and `request` outlives it.
        let done = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_REQUEST_BATCH_OPLOCK,
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                request,
            )
        };
        // It holds as long as the request waits.
        let error = io::Error::last_os_error();
        if done == 0 && error.raw_os_error() == Some(ERROR_IO_PENDING.cast_signed()) {
            return file;
        }
        // A scanner can have the new file open.
        assert!(Instant::now() < until, "no oplock: {error}");
        thread::sleep(Duration::from_millis(10));
    }
}
/// For tests that have to act while audio waits for a held file, which it does for one second at most. On a busy machine
/// they can be too late, or audio can. Then the attempt says so, proves nothing and is made again. Each has an audio of
/// its own, because one whose load has waited in vain does not wait again for five seconds.
fn prove(attempt: impl Fn(&Fixture) -> Result<(), &'static str>) {
    prove_with(|| Fixture::new(false, "null", false), attempt);
}
fn prove_with(
    fixture: impl Fn() -> Fixture,
    attempt: impl Fn(&Fixture) -> Result<(), &'static str>,
) {
    let proved = (0..5).any(|index| {
        let outcome = attempt(&fixture());
        if let Err(why) = outcome {
            eprintln!("attempt {index} proves nothing: {why}");
        }
        outcome.is_ok()
    });
    assert!(proved, "no attempt proved anything");
}
/// The fields of the log lines about files that other programs held, in the order of the log.
fn held_files(f: &Fixture) -> Vec<serde_json::Value> {
    let lines = f.log_lines();
    let held = lines.iter().filter(|line| line["evt"] == "storage.held");
    held.map(|line| line["f"].clone()).collect()
}
#[test]
fn an_export_that_cannot_replace_its_target_leaves_it_and_no_other_file() {
    prove(|f| {
        let mut c = f.client();
        c.call::<EngineLoadProjectMethod>(&mix_project(f)).unwrap();
        let played = f.export("played", 4096, SampleFormat::Int, 16);
        let protected = f.export("protected", 4096, SampleFormat::Int, 16);
        for run in [&played, &protected] {
            fs::write(&run.output_path, b"old").unwrap();
        }
        // As a player may open a file: others may read and write it, not replace it.
        let _player = hold(&played.output_path, 0x1 | 0x2).unwrap();
        let mut rights = fs::metadata(&protected.output_path).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&protected.output_path, rights).unwrap();
        for run in [&played, &protected] {
            let end = run_export(&mut c, run);
            assert_eq!(end.outcome, Outcome::Failed, "{end:?}");
            let error = end.error.unwrap();
            assert_eq!(error.code, "STORAGE_CANNOT_WRITE");
            assert_eq!(error.params["path"], run.output_path);
            assert_eq!(fs::read(&run.output_path).unwrap(), b"old");
            assert!(!std::path::Path::new(&run.temp_path).exists());
        }
        let lines = held_files(f);
        if lines.len() < 2 {
            return Err("the first try of an export took as long as audio waits");
        }
        for (line, run) in lines.iter().zip([&played, &protected]) {
            assert_eq!(line["path"], run.output_path);
            assert!(line["ok"] == false && line["tries"].as_u64() > Some(1));
            assert!(line["waited_ms"].as_u64() >= Some(900), "{line}");
        }
        assert_eq!(lines.len(), 2);
        Ok(())
    });
}
#[test]
fn an_export_waits_for_a_target_that_is_held_for_a_moment() {
    prove(|f| {
        let mut c = f.client();
        c.call::<EngineLoadProjectMethod>(&mix_project(f)).unwrap();
        let (run, held) = export_held_in_its_commit(f, &mut c);
        drop(held);
        let outcome = finished(&mut c, &run.task_id).outcome;
        let line = held_files(f).pop();
        if let Some(line) = &line
            && line["ok"] == false
            && line["waited_ms"].as_u64() >= Some(900)
        {
            return Err("the target was free after the wait");
        }
        assert_eq!(outcome, Outcome::Completed);
        let decoded = utai_audio_decode::decode_file(&run.output_path).unwrap();
        assert_eq!(decoded.frames, 96000);
        assert!(!std::path::Path::new(&run.temp_path).exists());
        let line = line.ok_or("the target was free before the first try had ended")?;
        assert!(line["path"] == run.output_path && line["ok"] == true);
        Ok(())
    });
}
/// The first source is held for half of the patience and the second one for longer than the rest.
#[test]
fn a_load_waits_once_for_all_its_held_sources() {
    prove(|f| {
        let mut c = f.client();
        let source = |name| {
            f.source(name, utai_audio_wav::SampleFormat::Int16, 1, 48000, 8)
                .0
        };
        let (first, second) = (source("first.wav"), source("second.wav"));
        let mut p = project(&first, 8);
        let mut clip = p.graph.tracks[0].clips[0].clone();
        clip.source_path = second.clone();
        p.graph.tracks[0].clips.push(clip);
        let (held_first, held_second) = (hold(&first, 0).unwrap(), hold(&second, 0).unwrap());
        let load = c.send::<EngineLoadProjectMethod>(&p);
        // The answer shows that audio has read the load as well.
        c.call::<EngineDescribeMethod>(&Empty {}).unwrap();
        thread::sleep(Duration::from_millis(500));
        drop(held_first);
        let Envelope::Error { error, .. } = c.answer(&load) else {
            panic!("the second source is held");
        };
        let data = error.data;
        assert_eq!(data.code, "STORAGE_CANNOT_READ");
        assert_eq!(data.params["os_error"], 32);
        if data.params["path"] == first {
            return Err("the first source was free after the wait");
        }
        assert_eq!(data.params["path"], second);
        let lines = held_files(f);
        let waited = |l: &serde_json::Value| l["waited_ms"].as_u64().unwrap();
        // If each source had a second of its own, both waits together would take at least 1300 ms from here on.
        if lines.len() < 2 || waited(&lines[0]) < 300 {
            return Err("the first source was free before audio had waited for long");
        }
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0]["path"] == first && lines[0]["ok"] == true);
        assert!(lines[1]["path"] == second && lines[1]["ok"] == false);
        let both: u64 = lines.iter().map(waited).sum();
        assert!(both >= 900, "{lines:?}");
        if both >= 1300 {
            return Err("audio waited too long, or was too slow to see the end of its wait");
        }
        drop(held_second);
        c.call::<EngineLoadProjectMethod>(&p).unwrap();
        let absent = f.folder.0.join("absent.wav").to_string_lossy().into_owned();
        c.call::<EngineLoadProjectMethod>(&project(&absent, 8))
            .unwrap_err();
        let lines = f.log_lines();
        let missing = lines.iter().find(|line| line["evt"] == "storage.missing");
        assert_eq!(
            missing.expect("a missing source is in the log")["f"]["path"],
            absent
        );
        Ok(())
    });
}
/// As after four edits in a row: core sends the whole project after each of them.
#[test]
fn only_the_first_of_several_loads_waits_for_a_source_that_stays_held() {
    let f = Fixture::new(false, "null", false);
    let mut c = f.client();
    let (path, _) = f.source("held.wav", utai_audio_wav::SampleFormat::Int16, 1, 48000, 8);
    let _held = hold(&path, 0).unwrap();
    let loads: Vec<_> = (0..4)
        .map(|_| c.send::<EngineLoadProjectMethod>(&project(&path, 8)))
        .collect();
    for load in &loads {
        assert!(matches!(c.answer(load), Envelope::Error { .. }));
    }
    // Each wait is a line in the log.
    assert_eq!(held_files(&f).len(), 1);
}
/// How long audio may take to exit after the deadline of a shutdown, by docs/dev/audio.md: up to 1.2 s for a committing
/// export, then at least 200 ms of drain each for the session link and for session.done, and 100 ms joins of the loader
/// and the render thread; one second covers those and a margin.
const COMMIT_EXIT_BOUND: Duration = Duration::from_millis(1200 + 1000);
/// Ends audio while an export waits in its commit for a target that `held` keeps, and frees the target as soon as `sign`
/// is there. The deadline of the shutdown is over at once, so whatever cleanup waits for, it waits for past it.
///
/// The export has to be complete then. The worker gives up one second after its first try, and cleanup 1.2 s after the
/// deadline. If the sign or audio was too late for that, the attempt proves nothing.
fn shut_down_during_a_commit(
    f: &Fixture,
    mut c: Client,
    (run, held): (ExportRun, fs::File),
    sign: impl Fn() -> bool,
) -> Result<(), &'static str> {
    let sent = Instant::now();
    f.send_shutdown(0);
    while !sign() && f.audio.runs() {
        thread::sleep(Duration::from_millis(1));
    }
    drop(held);
    f.await_exit(sent + HANG, 0);
    let took = sent.elapsed();
    let lines = f.log_lines();
    let at = |event: &str| lines.iter().position(|line| line["evt"] == event);
    let of_run = |line: &serde_json::Value| line["f"]["taskId"] == run.task_id;
    let ended = lines
        .iter()
        .position(|line| line["evt"] == "export.ended" && of_run(line))
        .expect("export.ended is logged");
    if ended < at("audio.shutdown").expect("audio.shutdown is logged") {
        return Err("the export had ended before the shutdown");
    }
    if at("export.commitUnfinished").is_some() {
        return Err("cleanup had given up before the export was complete");
    }
    if lines[ended]["code"] == "STORAGE_CANNOT_WRITE" {
        return Err("the export had given up before its target was free");
    }
    assert_eq!(lines[ended]["f"]["outcome"], "completed");
    let decoded = utai_audio_decode::decode_file(&run.output_path).unwrap();
    assert_eq!(decoded.frames, 96000);
    assert!(!std::path::Path::new(&run.temp_path).exists());
    let last = lines.last().unwrap();
    assert!(last["evt"] == "audio.exiting" && last["f"]["exitCode"] == 0);
    let told = c.rest().iter().any(|message| {
        matches!(message, Envelope::Notification { method, params, .. }
            if method == ExportFinishedMethod::NAME
                && params["taskId"] == run.task_id
                && params["outcome"] == "completed")
    });
    if !told || took > COMMIT_EXIT_BOUND {
        return Err("the machine was too busy for the end of audio");
    }
    Ok(())
}
#[test]
fn shutdown_during_an_export_commit_reports_its_outcome_not_cancelled() {
    prove(|f| {
        let mut c = f.client();
        c.call::<EngineLoadProjectMethod>(&mix_project(f)).unwrap();
        let held = export_held_in_its_commit(f, &mut c);
        // Cleanup marks every export before it waits for one, and takes them by their ids. So when this one has ended,
        // the other is the next.
        let before = f.export("a", 300_000_000, SampleFormat::Int, 16);
        assert!(c.call::<ExportRunMethod>(&before).unwrap().accepted);
        shut_down_during_a_commit(f, c, held, || {
            let lines = f.log_lines();
            let ended = |line: &serde_json::Value| {
                line["evt"] == "export.ended" && line["f"]["taskId"] == before.task_id
            };
            lines.iter().any(ended)
        })
    });
}
/// Plays from frame 0 until the tap holds some audio, and returns the tap's path.
#[cfg(feature = "diag")]
fn record_into_tap(f: &Fixture, c: &mut Client) -> std::path::PathBuf {
    c.call::<TransportCommandMethod>(&command(1, TransportOp::Seek, Some(0), None))
        .unwrap();
    c.call::<TransportCommandMethod>(&command(2, TransportOp::Play, None, None))
        .unwrap();
    let tap = f.folder.0.join("tap.wav");
    // While it records, the streaming header still says 0 frames; wait for audio behind it.
    wait_until(|| fs::metadata(&tap).is_ok_and(|m| m.len() >= 56 + 4800 * 8));
    assert!(!tap_is_finished(&tap), "the tap ended while it was playing");
    tap
}
/// True once the tap's RIFF and data sizes match its length; both are 0 while it records.
#[cfg(feature = "diag")]
fn tap_is_finished(tap: &std::path::Path) -> bool {
    fs::read(tap).is_ok_and(|bytes| {
        let size = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        bytes.len() > 56 && size(4) == bytes.len() - 8 && size(52) == bytes.len() - 56
    })
}
#[cfg(feature = "diag")]
#[test]
fn diagnostic_tap_is_finished_by_a_shutdown_during_playback() {
    let f = Fixture::new(true, "null", true);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&mix_project(&f)).unwrap();
    let reference = f.export("tap-reference", 96000, SampleFormat::Float, 32);
    assert_eq!(run_export(&mut c, &reference).outcome, Outcome::Completed);
    let tap = record_into_tap(&f, &mut c);
    // No stop or pause: the shutdown itself has to end the recording and patch the sizes.
    f.shutdown();
    let bytes = fs::read(&tap).unwrap();
    let data = bytes.len() - 56;
    assert!(data > 0 && data.is_multiple_of(8), "tap data bytes: {data}");
    let frames = (data / 8) as u32;
    eprintln!("tap frames finished by the shutdown: {frames}");
    assert_wav_header(&bytes, 3, 32, 48000, frames);
    let decoded = utai_audio_decode::decode_file(&tap).unwrap();
    assert_eq!(
        (decoded.sample_rate, decoded.channels, decoded.frames),
        (48000, 2, u64::from(frames))
    );
    assert_eq!(decoded.samples.len(), data / 4);
    // The recorded frames are the played ones from frame 0: the content, then silence.
    let expected = utai_audio_decode::decode_file(&reference.output_path)
        .unwrap()
        .samples;
    let shared = decoded.samples.len().min(expected.len());
    assert_bits(&decoded.samples[..shared], &expected[..shared]);
    assert!(decoded.samples[shared..].iter().all(|s| s.to_bits() == 0));
    let lines = f.log_lines();
    assert!(
        !lines
            .iter()
            .any(|v| v["evt"] == "tap.failed" || v["evt"] == "tap.overflow")
    );
}
#[cfg(feature = "diag")]
#[test]
fn diagnostic_tap_is_finished_by_a_stop_of_the_guardian() {
    let f = Fixture::new(true, "null", true);
    let mut c = f.client();
    c.call::<EngineLoadProjectMethod>(&mix_project(&f)).unwrap();
    let tap = record_into_tap(&f, &mut c);
    assert!(f.stop_all(1));
    wait_until(|| tap_is_finished(&tap));
    f.shutdown();
}
#[cfg(feature = "diag")]
#[test]
fn shutdown_finishes_the_tap_before_it_waits_for_a_committing_export() {
    // The target is free only when the tap is finished. If cleanup finished it after its wait for the export, the export
    // would never be complete.
    prove_with(
        || Fixture::new(true, "null", true),
        |f| {
            let mut c = f.client();
            c.call::<EngineLoadProjectMethod>(&mix_project(f)).unwrap();
            let tap = record_into_tap(f, &mut c);
            let held = export_held_in_its_commit(f, &mut c);
            shut_down_during_a_commit(f, c, held, || tap_is_finished(&tap))
        },
    );
}
/// Each core that takes over sends the same project once more. Nobody hears that, nor that a core has ended.
#[cfg(feature = "diag")]
#[test]
fn playback_through_loads_and_ends_of_sessions_is_the_export_to_the_bit() {
    let f = Fixture::new(true, "null", true);
    let mut c = f.client();
    // Much longer than what is played here.
    let frames = 960_000;
    let format = utai_audio_wav::SampleFormat::Float32;
    let (source, _) = f.source("long.wav", format, 2, 48000, frames);
    let mut p = project(&source, frames as i64);
    p.graph.tracks[0].gain_db = -6.0;
    p.graph.tracks[0].pan = -0.5;
    c.call::<EngineLoadProjectMethod>(&p).unwrap();
    let export = f.export("reference", frames as i64, SampleFormat::Float, 32);
    assert_eq!(run_export(&mut c, &export).outcome, Outcome::Completed);
    let tap = record_into_tap(&f, &mut c);
    for _ in 0..3 {
        drop(c);
        c = f.reconnect();
        let loaded_at = transport(&mut c).frame;
        c.call::<EngineLoadProjectMethod>(&p).unwrap();
        wait_until(|| transport(&mut c).frame >= loaded_at + 9600);
    }
    // The recording has no gaps in it, even if playback had some. Whatever begins the output anew at the same
    // position drops the blocks that were ready, and audio counts them.
    let counted = || {
        let mut lines = f.log_lines();
        lines.retain(|line| line["evt"] == "rt.counters");
        lines
    };
    let before = counted().len();
    wait_until(|| counted().len() > before);
    assert_eq!(counted()[before]["f"]["staleBlocksDropped"], 0);
    // No stop, pause or shutdown: the hold has to finish the recording.
    drop(c);
    wait_until(|| tap_is_finished(&tap));
    // That audio calls it held does not say that it is silent. So it must write nothing between two counts, 10 s apart.
    let held = counted().len();
    wait_until(|| counted().len() >= held + 2);
    let written = |line: usize| counted()[line]["f"]["blocksWritten"].clone();
    assert_eq!(written(held), written(held + 1));
    let played = utai_audio_decode::decode_file(&tap).unwrap().samples;
    let expected = utai_audio_decode::decode_file(&export.output_path)
        .unwrap()
        .samples;
    let shared = played.len().min(expected.len());
    assert!(shared >= 3 * 9600 * 2);
    assert_bits(&played[..shared], &expected[..shared]);
    assert!(played[shared..].iter().all(|s| s.to_bits() == 0));
    assert_eq!(transport(&mut f.reconnect()).state, TransportState::Held);
    f.shutdown();
}
/// Holds all threads of a process of the test until it is dropped.
struct Suspended(OwnedHandle);
#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> NTSTATUS;
    fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
}
impl Suspended {
    fn new(pid: u32) -> Self {
        // SAFETY: The pid is that of a running child of the test, and the handle is owned below.
        let raw = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
        assert!(!raw.is_null(), "OpenProcess");
        // SAFETY: A successful open gives a new handle.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: The handle has the right for this call.
        assert_eq!(unsafe { NtSuspendProcess(process.as_raw_handle()) }, 0);
        Self(process)
    }
}
impl Drop for Suspended {
    fn drop(&mut self) {
        // SAFETY: As above. The process may have ended.
        unsafe { NtResumeProcess(self.0.as_raw_handle()) };
    }
}
#[test]
fn core_disconnect_with_pending_answers_logs_no_forward_failure() {
    let f = Fixture::new(false, "null", false);
    let core = f.client();
    let requests = 64_u64;
    // The requests wait in the pipe, and audio reads the first of them when core has closed its end already.
    let suspended = Suspended::new(f.audio.pid());
    for seq in 1..=requests {
        let frame = seq as i64 * 100;
        core.send::<TransportCommandMethod>(&command(seq, TransportOp::Seek, Some(frame), None));
    }
    let unsent = core.connection.close(HANG);
    assert_eq!(unsent, 0, "requests were left unsent");
    drop(suspended);
    let mut next = f.reconnect();
    // Every request was handled, so its answer and its notice were sent.
    let transport = transport(&mut next);
    assert_eq!(
        (transport.seq, transport.frame),
        (requests, requests as i64 * 100)
    );
    assert_eq!(transport.state, TransportState::Stopped);
    f.shutdown();
    let lines = f.log_lines();
    let failures: Vec<_> = lines
        .iter()
        .filter(|v| v["evt"] == "audio.forwardFailed")
        .collect();
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(
        lines
            .iter()
            .filter(|v| v["evt"] == "audio.sessionAccepted")
            .count(),
        2
    );
}
#[test]
fn an_export_that_is_cancelled_before_it_runs_touches_no_file() {
    let format = utai_audio_wav::SampleFormat::Int16;
    let f = Fixture::new(false, "null", false);
    let mut core = f.client();
    // The load waits for its source until the test lets go of it, and the export waits for the load.
    let waits = |core: &mut Client, task: &str| {
        let (source, _) = f.source(&format!("{task}-held.wav"), format, 2, 48000, 8);
        let run = f.export(task, 8, SampleFormat::Int, 16);
        fs::write(&run.temp_path, b"not of the export").unwrap();
        let held = stall(&source);
        core.send::<EngineLoadProjectMethod>(&project(&source, 8));
        core.call::<ExportRunMethod>(&run).unwrap();
        (run, held)
    };
    let (run, held) = waits(&mut core, "cancelled");
    let task_id = run.task_id.clone();
    let cancel = core.call::<TaskCancelMethod>(&TaskCancel { task_id });
    assert!(cancel.unwrap().accepted);
    let end = finished(&mut core, &run.task_id);
    assert_eq!(end.outcome, Outcome::Cancelled);
    drop(held);
    // This answer comes from the dispatcher after everything that it did for the export.
    transport(&mut core);
    assert_eq!(fs::read(&run.temp_path).unwrap(), b"not of the export");
    // The end of audio cancels the exports too.
    let (run, held) = waits(&mut core, "waits-at-the-end");
    f.until_done(3000, Instant::now() + HANG);
    drop(held);
    assert_eq!(f.audio.wait_until(Instant::now() + HANG).code(), Some(0));
    assert_eq!(fs::read(&run.temp_path).unwrap(), b"not of the export");
}
