// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::{ConnectionEvent, Envelope, Event, SendError, SendWait, envelope};
use utai_protocol::{constants::*, methods::*, types::*};
use utai_stand_in_audio::{Options, Received};

fn link_lines(test: &Fixture) -> Vec<serde_json::Value> {
    fs::read_to_string(log_path(&test.run, &test.folder.0))
        .unwrap()
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|line: &serde_json::Value| line["evt"] == "link.stats")
        .collect()
}

fn wait_for_link(test: &Fixture, peer: &str) {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let found = link_lines(test)
            .iter()
            .any(|line| line["f"]["peer"] == peer && line["f"]["peerPid"] == std::process::id());
        assert!(
            test.core.0.lock().unwrap().try_wait().unwrap().is_none(),
            "core exited before live link.stats for {peer}"
        );
        if found {
            return;
        }
        assert!(
            Instant::now() < until,
            "live core link.stats deadline for {peer}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn check_link_fields(line: &serde_json::Value, peer: &str, pid: u32) {
    assert_eq!(line["lvl"], "info");
    assert_eq!(line["f"]["peer"], peer);
    assert_eq!(line["f"]["peerPid"], pid);
    let expected: BTreeSet<_> = [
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
            .collect::<BTreeSet<_>>(),
        expected
    );
}

#[test]
fn ended_links_report_once_on_client_audio_shutdown_and_guardian_loss() {
    for end in ["client", "audio", "shutdown", "guardian"] {
        let mut test = Fixture::new(false, Some(Options::default()));
        let mut client = test.client("shell");
        test.running(&mut client);
        client
            .call::<DocApplyMethod>(&DocApply {
                client_seq: 1,
                command: command("track.add", None, json!({"name":"Track","kind":"audio"})),
            })
            .unwrap();
        client.notice::<DocChangedMethod>(5);
        client.call::<DocGetSnapshotMethod>(&Empty {}).unwrap();
        let own = client.connection.stats().by_method["doc.apply"].clone();
        assert!(
            client
                .call::<TransportCommandMethod>(&TransportCommand {
                    seq: 1,
                    op: TransportOp::Pause,
                    frame: None,
                    r#loop: None,
                    stops: None,
                })
                .unwrap()
                .accepted
        );
        assert_eq!(
            test.audio
                .as_ref()
                .unwrap()
                .received()
                .iter()
                .filter(|r| matches!(r, Received::Transport(_)))
                .count(),
            1
        );
        assert!(Client::connect(&test.run, "worker", None).is_err());
        match end {
            "client" => {
                client.connection.close(Duration::from_secs(1));
                wait_for_link(&test, "shell");
            }
            "audio" => {
                test.audio.as_mut().unwrap().stop();
                let until = Instant::now() + Duration::from_secs(5);
                loop {
                    if client.notice_until::<EngineStatusMethod>(until).state == EngineState::Down {
                        break;
                    }
                }
            }
            "guardian" => {
                test.guardian.close(Duration::ZERO);
            }
            _ => {}
        }
        if end == "guardian" {
            assert_eq!(test.core.wait(5).code(), Some(1));
        } else {
            test.shutdown();
        }
        let lines = link_lines(&test);
        assert_eq!(lines.len(), 3, "end path {end}: {lines:?}");
        for peer in ["guardian", "audio", "shell"] {
            let matching: Vec<_> = lines
                .iter()
                .filter(|line| line["f"]["peer"] == peer)
                .collect();
            assert_eq!(matching.len(), 1, "end path {end}, peer {peer}");
            check_link_fields(matching[0], peer, std::process::id());
        }
        let line = lines
            .iter()
            .find(|line| line["f"]["peer"] == "shell")
            .unwrap();
        let row = &line["f"]["stats"]["byMethod"]["doc.apply"];
        assert_eq!(row["msgsIn"], own.msgs_out);
        assert_eq!(row["bytesIn"], own.bytes_out);
        assert_eq!(row["msgsOut"], own.msgs_in);
        assert_eq!(row["bytesOut"], own.bytes_in);
        assert_eq!(row["maxBytes"], own.max_bytes);
        let audio = lines
            .iter()
            .find(|line| line["f"]["peer"] == "audio")
            .unwrap();
        let row = &audio["f"]["stats"]["byMethod"]["transport.command"];
        // A core that is asked to end sends audio a stop, and does not wait for its answer.
        let stops = u64::from(end == "client" || end == "shutdown");
        let answers = row["msgsIn"].as_u64().unwrap();
        assert_eq!(
            row["msgsOut"],
            1 + stops,
            "audio transport.command request count"
        );
        assert!(
            (1..=1 + stops).contains(&answers),
            "audio transport.command response count {answers}"
        );
        assert!(row["bytesOut"].as_u64().unwrap() > 0);
        assert!(row["bytesIn"].as_u64().unwrap() > 0);
        if end != "guardian" {
            let guardian = lines
                .iter()
                .find(|line| line["f"]["peer"] == "guardian")
                .unwrap();
            let row = &guardian["f"]["stats"]["byMethod"]["session.done"];
            assert_eq!(row["msgsOut"], 1, "guardian session.done count");
            assert!(row["bytesOut"].as_u64().unwrap() > 0);
        }
    }
}

#[test]
fn every_audio_connection_reports_across_reconnection_and_shutdown() {
    let test = Fixture::new(false, Some(Options::default()));
    let mut client = test.client("shell");
    test.running(&mut client);
    test.audio.as_ref().unwrap().end_connection();
    assert_eq!(
        client.notice::<EngineStatusMethod>(5).state,
        EngineState::Down
    );
    test.running(&mut client);
    client.call::<DocGetSnapshotMethod>(&Empty {}).unwrap();
    wait_for_link(&test, "audio");
    test.shutdown();
    let lines = link_lines(&test);
    assert_eq!(lines.len(), 4);
    for (peer, expected) in [("audio", 2), ("shell", 1), ("guardian", 1)] {
        let matching: Vec<_> = lines
            .iter()
            .filter(|line| line["f"]["peer"] == peer)
            .collect();
        assert_eq!(matching.len(), expected, "reports for {peer}");
        for line in matching {
            check_link_fields(line, peer, std::process::id());
        }
    }
}

#[test]
fn start_hello_pipe_and_heartbeats() {
    let test = Fixture::new(false, None);
    assert_eq!(test.core_hello.role.0, "core");
    assert_eq!(test.core_hello.instance, "core-test");
    assert_eq!(test.core_hello.pid, test.core.pid());
    assert_eq!(
        test.core_hello.process_start_time,
        test.core.creation_time()
    );
    let _client = test.client("shell");
    let until = test.guardian_ready_at + Duration::from_secs(3);
    let mut seqs = vec![];
    while seqs.len() < 2 {
        if let ConnectionEvent::Event(Event::Message(message @ Envelope::Notification { .. })) =
            test.guardian_events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap()
            && let Ok(beat) = envelope::typed_params::<SessionHeartbeatMethod>(&message, "guardian")
        {
            seqs.push(beat.seq);
        }
    }
    assert_eq!(seqs[0], 1);
    assert!(seqs[1] > seqs[0]);
    test.shutdown();
}

#[test]
fn session_admission_checks_role_pid_and_the_atomic_limit() {
    let test = Fixture::new(false, None);
    let mut clients = vec![test.client("shell"), test.client("probe")];
    for (role, pid) in [
        ("worker", None),
        ("shell", Some(std::process::id().wrapping_add(1))),
        ("test", None),
    ] {
        match Client::connect(&test.run, role, pid) {
            Err(SendError::Error(error)) => assert_eq!(error.code, "CORE_PEER_REFUSED"),
            _ => panic!("expected CORE_PEER_REFUSED for {role}"),
        }
    }
    while clients.len() < 16 {
        clients.push(test.client("shell"));
    }
    match Client::connect(&test.run, "shell", None) {
        Err(SendError::Error(error)) => assert_eq!(error.code, "CORE_PEER_REFUSED"),
        _ => panic!("session cap did not refuse"),
    }
    clients.pop();
    let mut replacement = None;
    wait_until(
        || match Client::connect(&test.run, "shell", None) {
            Ok(client) => {
                replacement = Some(client);
                true
            }
            Err(_) => false,
        },
        3,
    );
    assert!(replacement.is_some());
    test.shutdown();
}

#[test]
fn a_client_of_another_version_always_hears_why_it_is_refused() {
    let test = Fixture::new(false, None);
    // Without the time that core gives its last answer, some of so many are lost.
    for _ in 0..200 {
        let other = |hello: &mut Hello| hello.protocol.major += 1;
        match Client::connect_with(&test.run, "shell", other) {
            Err(SendError::Error(error)) => assert_eq!(error.code, PROTOCOL_VERSION_MISMATCH),
            _ => panic!("core took a client of another version"),
        }
    }
    test.shutdown();
}

#[cfg(feature = "diag")]
#[test]
fn diagnostics_admit_test_clients_and_build_deterministic_projects() {
    let test = Fixture::new(true, Some(Options::default()));
    let mut client = test.client("test");
    test.running(&mut client);
    client.settle();
    let request = TestProject {
        template: TestTemplate::WavPlayback,
        seed: 123,
        params: serde_json::from_value(
            json!({"wavPath":test.folder.0.join("source.wav"),"lengthFrames":1000}),
        )
        .unwrap(),
    };
    let a = client.call::<DocNewTestProjectMethod>(&request).unwrap();
    assert_eq!(a.revision, 3);
    assert_eq!(client.notice::<DocChangedMethod>(5).refetch, Some(true));
    wait_until(
        || {
            test.audio
                .as_ref()
                .unwrap()
                .received()
                .iter()
                .any(|r| matches!(r,Received::LoadProject(p) if p.revision==3))
        },
        3,
    );
    let b = client.call::<DocNewTestProjectMethod>(&request).unwrap();
    assert_eq!(b.revision, 6);
    wait_until(
        || {
            test.audio
                .as_ref()
                .unwrap()
                .received()
                .iter()
                .any(|r| matches!(r,Received::LoadProject(p) if p.revision==6))
        },
        3,
    );
    let projects: Vec<_> = test
        .audio
        .as_ref()
        .unwrap()
        .received()
        .into_iter()
        .filter_map(|r| {
            if let Received::LoadProject(p) = r {
                Some(p)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(projects[0].graph, projects[1].graph);
    assert_eq!(projects[0].graph.tracks.len(), 1);
    assert_eq!(projects[0].graph.tracks[0].clips.len(), 1);
    let mut unsupported = request;
    unsupported.template = TestTemplate::ClickTrack;
    assert_eq!(
        client
            .call::<DocNewTestProjectMethod>(&unsupported)
            .unwrap_err()
            .data
            .code,
        "DOC_TEMPLATE_UNSUPPORTED"
    );
    test.shutdown();
}

#[test]
fn test_projects_are_unknown_without_runtime_diagnostics() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let error = client
        .call::<DocNewTestProjectMethod>(&TestProject {
            template: TestTemplate::WavPlayback,
            seed: 1,
            params: BTreeMap::new(),
        })
        .unwrap_err();
    assert_eq!(error.code, -32601);
    test.shutdown();
}

#[test]
fn commands_snapshots_fanout_graph_and_rejections() {
    let test = Fixture::new(false, Some(Options::default()));
    let mut client = test.client("shell");
    let mut observer = test.client("shell");
    test.running(&mut client);
    // Core registers a session only after its handshake; the first status shows that it has.
    test.running(&mut observer);
    observer.settle();
    let (track, clip) = test.project(&mut client);
    for revision in 1..=3 {
        let changed = observer.notice::<DocChangedMethod>(5);
        assert_eq!(changed.revision, revision);
        let resolved = &changed.changes.unwrap()[0];
        if revision == 2 {
            assert_eq!(resolved.target_id.as_deref(), Some(track.as_str()));
        }
        if revision == 3 {
            assert_eq!(resolved.target_id.as_deref(), Some(clip.as_str()));
            assert_eq!(resolved.fields["gainDb"], 0.0);
        }
    }
    wait_until(
        || {
            test.audio
                .as_ref()
                .unwrap()
                .received()
                .iter()
                .any(|r| matches!(r,Received::LoadProject(p) if p.revision==3))
        },
        3,
    );
    let project = test
        .audio
        .as_ref()
        .unwrap()
        .received()
        .into_iter()
        .find_map(|r| {
            if let Received::LoadProject(p) = r
                && p.revision == 3
            {
                Some(p)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(project.graph.tracks[0].clips[0].timeline_start_frame, 24000);
    assert_eq!(project.graph.tracks[0].clips[0].clip_id, clip);
    let invalid = [
        command(
            "project.setFormat",
            None,
            json!({"sampleRateHz":48000,"bpm":120}),
        ),
        command("track.add", None, json!({"name":"","kind":"audio"})),
        command("track.set", Some(&track), json!({"pan":2})),
        command("track.remove", Some("bad"), json!({})),
        command("clip.add", None, json!({"trackId":track,"lengthFrames":0})),
        command("clip.remove", Some("bad"), json!({})),
        command("unknown", None, json!({})),
    ];
    for command in invalid {
        let error = client
            .call::<DocApplyMethod>(&DocApply {
                client_seq: 100,
                command,
            })
            .unwrap_err();
        assert_eq!(error.data.code, "DOC_COMMAND_INVALID");
        assert_eq!(
            client
                .call::<DocGetSnapshotMethod>(&Empty {})
                .unwrap()
                .revision,
            3
        );
    }
    let missing = "00000000-0000-4000-8000-000000000000";
    for op in ["track.remove", "clip.remove"] {
        assert_eq!(
            client
                .call::<DocApplyMethod>(&DocApply {
                    client_seq: 0,
                    command: command(op, Some(missing), json!({}))
                })
                .unwrap_err()
                .data
                .code,
            "DOC_TARGET_NOT_FOUND"
        );
        assert_eq!(
            client
                .call::<DocGetSnapshotMethod>(&Empty {})
                .unwrap()
                .revision,
            3
        );
    }
    for (track_id, start, end, code) in [
        ("bad", 10, 0, "DOC_COMMAND_INVALID"),
        ("bad", 0, 10, "DOC_COMMAND_INVALID"),
        (missing, 0, 10, "DOC_TARGET_NOT_FOUND"),
    ] {
        let error = client
            .call::<DocGetRangeMethod>(&DocRange {
                track_id: track_id.into(),
                kind: RangeKind::Notes,
                tick_start: start,
                tick_end: end,
                cursor: None,
            })
            .unwrap_err();
        assert_eq!(error.data.code, code);
        assert_eq!(
            client
                .call::<DocGetSnapshotMethod>(&Empty {})
                .unwrap()
                .revision,
            3
        );
    }
    assert!(
        client
            .call::<DocGetRangeMethod>(&DocRange {
                track_id: track,
                kind: RangeKind::Pitch,
                tick_start: 0,
                tick_end: 1,
                cursor: None
            })
            .unwrap()
            .items
            .is_empty()
    );
    test.shutdown();
}

#[test]
fn transport_sequences_are_shared_and_fanout_excludes_probe() {
    let test = Fixture::new(false, Some(Options::default()));
    let mut a = test.client("shell");
    let mut b = test.client("shell");
    let mut probe = test.client("probe");
    test.running(&mut a);
    test.running(&mut b);
    let mut sent = vec![];
    for n in 0..18 {
        let owner = n % 3;
        let client = match owner {
            0 => &a,
            1 => &b,
            _ => &probe,
        };
        let frame = n as i64 + 100;
        let id = client.send::<TransportCommandMethod>(&TransportCommand {
            seq: 999,
            op: TransportOp::Seek,
            frame: Some(frame),
            r#loop: None,
            stops: None,
        });
        sent.push((owner, id, frame));
    }
    let mut answers = vec![];
    for (owner, id, frame) in &sent {
        let client = match owner {
            0 => &mut a,
            1 => &mut b,
            _ => &mut probe,
        };
        let result =
            envelope::typed_result::<TransportCommandMethod>(&client.answer(id, 5), "shell")
                .unwrap();
        answers.push((*frame, result));
    }
    let records: Vec<_> = test
        .audio
        .as_ref()
        .unwrap()
        .received()
        .into_iter()
        .filter_map(|r| {
            if let Received::Transport(command) = r {
                Some(command)
            } else {
                None
            }
        })
        .collect();
    let seq_of: BTreeMap<_, _> = records.iter().map(|r| (r.frame.unwrap(), r.seq)).collect();
    assert_eq!(records.len(), sent.len());
    assert_eq!(
        seq_of.keys().copied().collect::<BTreeSet<_>>(),
        sent.iter().map(|(_, _, frame)| *frame).collect()
    );
    assert_eq!(
        records.iter().map(|r| r.seq).collect::<Vec<_>>(),
        (1..=sent.len() as u64).collect::<Vec<_>>()
    );
    for (frame, answer) in answers {
        assert_eq!(answer.seq, seq_of[&frame]);
    }
    let mut last_state = None;
    // The first one is what audio told when the link was there.
    for n in 0..=sent.len() as u64 {
        let x = a.notice::<TransportStateChangedMethod>(5);
        let y = b.notice::<TransportStateChangedMethod>(5);
        assert_eq!(x, y);
        assert_eq!(x.seq, n);
        last_state = Some(x);
    }
    assert!(
        !probe.saved.iter().any(
            |m| matches!(m,Envelope::Notification{method,..} if method==TRANSPORT_STATE_CHANGED)
        )
    );
    assert!(
        probe
            .events
            .recv_timeout(Duration::from_millis(100))
            .is_err()
    );
    let mut later = test.client("shell");
    let engine = later.find(5, |_| true);
    let last = later.find(5, |_| true);
    assert_eq!(
        envelope::typed_params::<EngineStatusMethod>(&engine, "shell")
            .unwrap()
            .state,
        EngineState::Running
    );
    assert_eq!(
        envelope::typed_params::<TransportStateChangedMethod>(&last, "shell").unwrap(),
        last_state.unwrap()
    );
    test.shutdown();
}

#[test]
fn export_completes_with_throttled_progress_and_a_retained_task() {
    let test = Fixture::new(
        false,
        Some(Options {
            export_steps: 200,
            export_interval: Duration::from_millis(5),
            ..Default::default()
        }),
    );
    let mut client = test.client("shell");
    test.running(&mut client);
    test.project(&mut client);
    let request = test.export();
    let started = Instant::now();
    let task = client.call::<ExportStartMethod>(&request).unwrap();
    let mut running = 0;
    let mut partial = 0;
    let update_deadline = started + Duration::from_secs(10);
    loop {
        let update = client
            .notice_until::<TaskUpdatedMethod>(update_deadline)
            .task;
        if update.task_id != task.task_id {
            continue;
        }
        if update.state != TaskState::Running {
            assert_eq!(update.state, TaskState::Completed);
            break;
        }
        running += 1;
        if update.progress.done > 0 && Some(update.progress.done) < update.progress.total {
            partial += 1;
        }
    }
    assert!((running as f64) <= 10.0 * started.elapsed().as_secs_f64() + 2.0);
    assert!(partial >= 3);
    assert!(
        fs::read_to_string(&request.output_path)
            .unwrap()
            .starts_with("utai stand-in export\n")
    );
    let run = test
        .audio
        .as_ref()
        .unwrap()
        .received()
        .into_iter()
        .find_map(|r| {
            if let Received::Export(run) = r {
                Some(run)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(run.revision, 3, "the project has three commands");
    assert!(!std::path::Path::new(&run.temp_path).exists());
    let list = client.call::<TaskListMethod>(&Empty {}).unwrap();
    assert_eq!(list.tasks.len(), 1);
    assert_eq!(list.tasks[0].state, TaskState::Completed);
    test.shutdown();
}

#[test]
fn export_cancel_is_cooperative_and_terminal_tasks_cannot_be_cancelled() {
    let test = Fixture::new(
        false,
        Some(Options {
            export_steps: 50,
            ..Default::default()
        }),
    );
    let mut client = test.client("shell");
    test.running(&mut client);
    test.project(&mut client);
    let request = test.export();
    let task = client.call::<ExportStartMethod>(&request).unwrap();
    wait_until(
        || {
            test.audio
                .as_ref()
                .unwrap()
                .received()
                .iter()
                .any(|r| matches!(r, Received::Export(_)))
        },
        3,
    );
    let cancel = TaskCancel {
        task_id: task.task_id.clone(),
    };
    assert!(client.call::<TaskCancelMethod>(&cancel).unwrap().accepted);
    assert_eq!(client.terminal(&task.task_id).state, TaskState::Cancelled);
    let quiet_deadline = Instant::now() + Duration::from_millis(300);
    let is_update = |message: &Envelope| matches!(message, Envelope::Notification { method, params } if method == TASK_UPDATED && params["task"]["taskId"] == task.task_id);
    assert!(!client.saved.iter().any(is_update));
    loop {
        match client
            .events
            .recv_timeout(quiet_deadline.saturating_duration_since(Instant::now()))
        {
            Ok(ConnectionEvent::Event(Event::Message(message))) => {
                assert!(!is_update(&message), "task changed after terminal update");
                client.saved.push_back(message);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => break,
            other => panic!("unexpected quiet-period event: {other:?}"),
        }
    }
    assert!(!client.call::<TaskCancelMethod>(&cancel).unwrap().accepted);
    let run = test
        .audio
        .as_ref()
        .unwrap()
        .received()
        .into_iter()
        .find_map(|r| {
            if let Received::Export(run) = r {
                Some(run)
            } else {
                None
            }
        })
        .unwrap();
    assert!(!std::path::Path::new(&run.temp_path).exists());
    assert!(!std::path::Path::new(&request.output_path).exists());
    test.shutdown();
}

#[test]
fn a_core_that_is_killed_in_an_export_leaves_it_to_the_next_one_to_tell_how_it_ended() {
    for audio_lives in [true, false] {
        // The export takes four seconds, or longer than the test.
        let mut test = Fixture::new(
            false,
            Some(Options {
                export_steps: if audio_lives { 40 } else { 10_000 },
                ..Default::default()
            }),
        );
        let mut client = test.client("shell");
        test.running(&mut client);
        test.project(&mut client);
        let request = test.export();
        let task = client.call::<ExportStartMethod>(&request).unwrap().task_id;
        let records = test.folder.0.join(r"data\recovery\exports");
        let record = records.join(format!("{task}.json"));
        assert!(record.exists());
        test.core.kill().unwrap();
        let partial = format!("{}.{}.utai-partial", request.output_path, &task[..8]);
        if !audio_lives {
            test.audio.take().unwrap().stop();
            // The stand-in tidies up, and a process that is killed does not.
            fs::write(&partial, "a part").unwrap();
        }
        test.restart();
        if !audio_lives {
            let audio = utai_stand_in_audio::start(test.run.clone(), Options::default());
            test.audio = Some(audio.unwrap());
        }
        let mut client = test.client("shell");
        let mut ended = None;
        let has_ended = || {
            let tasks = client.call::<TaskListMethod>(&Empty {}).unwrap().tasks;
            ended = tasks.into_iter().find(|t| t.state != TaskState::Running);
            ended.is_some()
        };
        wait_until(has_ended, 10);
        let ended = ended.unwrap();
        assert_eq!(ended.task_id, task);
        let code = ended.error.map(|error| error.code);
        let output = fs::exists(&request.output_path).unwrap();
        if audio_lives {
            assert_eq!((ended.state, code), (TaskState::Completed, None));
            assert!(output);
        } else {
            let interrupted = Some("EXPORT_INTERRUPTED".to_owned());
            assert_eq!((ended.state, code), (TaskState::Failed, interrupted));
            assert!(!output);
        }
        assert!(!fs::exists(&partial).unwrap());
        wait_until(|| fs::read_dir(&records).unwrap().count() == 0, 5);
        test.shutdown();
    }
}

#[test]
fn export_refusal_failure_and_validation_use_the_assigned_codes() {
    let test = Fixture::new(
        false,
        Some(Options {
            refuse_exports: true,
            ..Default::default()
        }),
    );
    let mut client = test.client("shell");
    test.running(&mut client);
    let mut invalid = test.export();
    invalid.output_path = "relative.wav".into();
    assert_eq!(
        client
            .call::<ExportStartMethod>(&invalid)
            .unwrap_err()
            .data
            .code,
        "EXPORT_PATH_INVALID"
    );
    for tail in [".", ".."] {
        for separator in ['/', '\\'] {
            let mut request = test.export();
            request.output_path = format!("{}{separator}{tail}", test.folder.0.display());
            assert_eq!(
                client
                    .call::<ExportStartMethod>(&request)
                    .unwrap_err()
                    .data
                    .code,
                "EXPORT_PATH_INVALID"
            );
        }
    }
    // Windows would write each of these into something else than the file of that name. An accepted path gets as far as
    // the check of the range below.
    for name in ["song:1.wav", "song.wav.", "song.wav ", "NUL.wav", ""] {
        let mut request = test.export();
        request.output_path = format!("{}\\{name}", test.folder.0.display());
        let error = client.call::<ExportStartMethod>(&request).unwrap_err().data;
        assert_eq!(error.code, "EXPORT_PATH_INVALID", "{name:?}");
        assert_eq!(error.params["path"], request.output_path);
    }
    assert_eq!(
        client
            .call::<ExportStartMethod>(&test.export())
            .unwrap_err()
            .data
            .code,
        "EXPORT_RANGE_EMPTY"
    );
    test.project(&mut client);
    // Without the word of audio there is no export, and no window hears of one.
    let refused = client
        .call::<ExportStartMethod>(&test.export())
        .unwrap_err();
    assert_eq!(refused.data.code, "EXPORT_FAILED");
    let tasks = client.call::<TaskListMethod>(&Empty {}).unwrap().tasks;
    assert_eq!(tasks, []);
    let is_update = |message: &Envelope| matches!(message, Envelope::Notification { method, .. } if method == TASK_UPDATED);
    assert!(!client.saved.iter().any(is_update));
    test.audio
        .as_ref()
        .unwrap()
        .set_options(|o| {
            o.refuse_exports = false;
            o.fail_exports = true;
        })
        .unwrap();
    let task = client.call::<ExportStartMethod>(&test.export()).unwrap();
    let failed = client.terminal(&task.task_id);
    assert_eq!(failed.state, TaskState::Failed);
    assert_eq!(failed.error.unwrap().code, "EXPORT_FAILED");
    test.shutdown();
}

/// The loads and exports that core sent, with their revisions, in order.
fn sent_to_audio(test: &Fixture) -> Vec<(&'static str, u64)> {
    let received = test.audio.as_ref().unwrap().received();
    received
        .iter()
        .filter_map(|request| match request {
            Received::LoadProject(project) => Some(("load", project.revision)),
            Received::Export(run) => Some(("export", run.revision)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_export_after_a_failed_load_says_why_and_the_next_one_loads_the_project_again() {
    let test = Fixture::new(
        false,
        Some(Options {
            fail_load_project: true,
            ..Default::default()
        }),
    );
    let mut client = test.client("shell");
    test.running(&mut client);
    test.project(&mut client);
    let export = |client: &mut Client| {
        let task = client.call::<ExportStartMethod>(&test.export()).unwrap();
        client.terminal(&task.task_id)
    };
    let failed = export(&mut client);
    assert_eq!(failed.state, TaskState::Failed);
    let error = failed.error.unwrap();
    assert_eq!(error.english_detail, "injected load-project error");
    // Audio answered every load before that export ended.
    let before = sent_to_audio(&test).len();
    test.audio
        .as_ref()
        .unwrap()
        .set_options(|options| options.fail_load_project = false)
        .unwrap();
    for _ in 0..2 {
        assert_eq!(export(&mut client).state, TaskState::Completed);
    }
    // Audio keeps the project, so the last export loads nothing.
    assert_eq!(
        sent_to_audio(&test)[before..],
        [("load", 3), ("export", 3), ("export", 3)]
    );
    test.shutdown();
}

#[test]
fn an_export_of_a_project_that_cannot_be_sent_fails_with_that_error() {
    let test = Fixture::new(false, Some(Options::default()));
    let mut client = test.client("shell");
    test.running(&mut client);
    let (track, _) = test.project(&mut client);
    // Two of these clips together are too large for one message to audio.
    let source = test.folder.0.join("a".repeat(600_000));
    let add = |client: &Client, client_seq| {
        client.send::<DocApplyMethod>(&DocApply {
            client_seq,
            command: command(
                "clip.add",
                None,
                json!({"trackId":track,"sourcePath":source,"sourceStartFrame":0,"timelineStartTick":0,"lengthFrames":4}),
            ),
        })
    };
    let (first, second) = (add(&client, 4), add(&client, 5));
    client.answer(&first, 5);
    client.answer(&second, 5);
    let clip = loop {
        let changed = client.notice::<DocChangedMethod>(5);
        if changed.revision == 5 {
            break changed.changes.unwrap()[0].target_id.clone().unwrap();
        }
    };
    let refused = client.call::<ExportStartMethod>(&test.export());
    assert_eq!(refused.unwrap_err().data.code, IPC_MESSAGE_TOO_LARGE);
    let applied = client
        .call::<DocApplyMethod>(&DocApply {
            client_seq: 6,
            command: command("clip.remove", Some(&clip), json!({})),
        })
        .unwrap();
    assert_eq!(applied.revision, 6);
    let task = client.call::<ExportStartMethod>(&test.export()).unwrap();
    assert_eq!(client.terminal(&task.task_id).state, TaskState::Completed);
    assert_eq!(
        sent_to_audio(&test)[3..],
        [("load", 4), ("load", 6), ("export", 6)]
    );
    test.shutdown();
}

#[test]
fn missing_lost_and_reconnected_audio_finish_waiters_and_reload_the_project() {
    let mut test = Fixture::new(false, None);
    let mut client = test.client("shell");
    assert_eq!(
        client.notice::<EngineStatusMethod>(5).state,
        EngineState::Down
    );
    let command = TransportCommand {
        seq: 0,
        op: TransportOp::Play,
        frame: None,
        r#loop: None,
        stops: None,
    };
    let errors = |client: &mut Client| {
        let waiting = [
            client.send::<TransportCommandMethod>(&command),
            client.send::<ExportStartMethod>(&test.export()),
        ];
        waiting.map(|id| match client.answer(&id, 10) {
            Envelope::Error { error, .. } => {
                (error.data.code.clone(), json!(error.data.params.clone()))
            }
            other => panic!("audio is not there: {other:?}"),
        })
    };
    // While core starts, audio may still come. After that core knows at once.
    let late = json!({"component":"audio","timeout_ms":CORE_AWAY_MS});
    let late = (IPC_TIMEOUT.to_owned(), late);
    assert_eq!(errors(&mut client), [late.clone(), late]);
    let gone = (IPC_PEER_GONE.to_owned(), json!({"component":"audio"}));
    assert_eq!(errors(&mut client), [gone.clone(), gone]);
    assert!(
        client
            .call::<TaskListMethod>(&Empty {})
            .unwrap()
            .tasks
            .is_empty()
    );
    test.project(&mut client);
    test.audio = Some(
        utai_stand_in_audio::start(
            test.run.clone(),
            Options {
                hold_transport: true,
                export_steps: 20,
                ..Default::default()
            },
        )
        .unwrap(),
    );
    let status = test.running(&mut client);
    assert_eq!(status.epoch, Some(1));
    let task = client.call::<ExportStartMethod>(&test.export()).unwrap();
    // Nothing of what waited has come with the link.
    let audio = test.audio.as_ref().unwrap();
    let sent_before = |received: &Received| match received {
        Received::Transport(_) => true,
        Received::Export(run) => run.task_id != task.task_id,
        _ => false,
    };
    assert!(!audio.received().iter().any(sent_before));
    let held = client.send::<TransportCommandMethod>(&command);
    wait_until(
        || {
            test.audio
                .as_ref()
                .unwrap()
                .received()
                .iter()
                .any(|r| matches!(r, Received::Transport(_)))
        },
        3,
    );
    test.audio.as_ref().unwrap().end_connection();
    let reconnect_deadline = Instant::now() + Duration::from_secs(3);
    let error = client.answer(&held, 3);
    assert!(matches!(error,Envelope::Error{error,..} if error.data.code==IPC_PEER_GONE));
    assert_eq!(
        client.notice::<EngineStatusMethod>(3).state,
        EngineState::Down
    );
    let status = test.running_until(&mut client, reconnect_deadline);
    assert_eq!(status.epoch, Some(1));
    assert!(Instant::now() < reconnect_deadline);
    let audio = test.audio.as_ref().unwrap();
    let is_load =
        |received: &Received| matches!(received, Received::LoadProject(p) if p.revision == 3);
    wait_until(
        || audio.received().into_iter().filter(|r| is_load(r)).count() == 2,
        5,
    );
    // The export went on without the link, and core hears its end over the next one.
    let ended = client.terminal(&task.task_id);
    assert_eq!((ended.state, ended.error), (TaskState::Completed, None));
    test.shutdown();
}

fn assert_no_transport_before_barrier(client: &mut Client) {
    // The response follows every replay notice on this same session.
    client.call::<DocGetSnapshotMethod>(&Empty {}).unwrap();
    assert!(
        !client.saved.iter().any(|message| matches!(message,
        Envelope::Notification { method, .. } if method == TRANSPORT_STATE_CHANGED)),
        "a transport notice preceded the barrier response"
    );
}

#[test]
fn audio_loss_forgets_transport_until_audio_tells_its_state_again() {
    let mut test = Fixture::new(false, Some(Options::default()));
    let mut original = test.client("shell");
    test.running(&mut original);
    let play = TransportCommand {
        seq: 10,
        op: TransportOp::Play,
        frame: None,
        r#loop: None,
        stops: None,
    };
    assert!(
        original
            .call::<TransportCommandMethod>(&play)
            .unwrap()
            .accepted
    );
    for state in [TransportState::Stopped, TransportState::Playing] {
        let changed = original.notice::<TransportStateChangedMethod>(5);
        assert_eq!(changed.state, state);
    }
    test.audio.take().unwrap().stop();
    assert_eq!(
        original.notice::<EngineStatusMethod>(5).state,
        EngineState::Down
    );
    assert_no_transport_before_barrier(&mut original);

    let mut while_down = test.client("shell");
    assert_eq!(
        while_down.notice::<EngineStatusMethod>(5).state,
        EngineState::Down
    );
    assert_no_transport_before_barrier(&mut while_down);

    test.audio = Some(utai_stand_in_audio::start(test.run.clone(), Options::default()).unwrap());
    test.running(&mut original);
    test.running(&mut while_down);
    let mut after_reconnect = test.client("shell");
    test.running(&mut after_reconnect);
    for client in [&mut original, &mut while_down, &mut after_reconnect] {
        let told = client.notice::<TransportStateChangedMethod>(5);
        assert_eq!((told.seq, told.state), (0, TransportState::Stopped));
    }
    let answered = after_reconnect
        .call::<TransportCommandMethod>(&play)
        .unwrap();
    assert!(answered.accepted);
    // Core goes on counting where it was, also with an audio process that is new.
    assert_eq!(answered.seq, 2);
    let fresh = after_reconnect.notice::<TransportStateChangedMethod>(5);
    assert_eq!(fresh.seq, answered.seq);
    assert_eq!(fresh.state, TransportState::Playing);
    assert_eq!(while_down.notice::<TransportStateChangedMethod>(5), fresh);
    let mut later = test.client("shell");
    test.running(&mut later);
    assert_eq!(later.notice::<TransportStateChangedMethod>(5), fresh);
    test.shutdown();
}

#[test]
fn forwarding_limits_time_out_once_and_drop_every_late_answer() {
    let started = Instant::now();
    let test = Fixture::new(
        false,
        Some(Options {
            hold_transport: true,
            ..Default::default()
        }),
    );
    let mut client = test.client("shell");
    test.running(&mut client);
    assert_eq!(client.notice::<TransportStateChangedMethod>(5).seq, 0);
    let sender = client.connection.sender();
    let (sent, ids) = mpsc::channel();
    let sending = thread::spawn(move || {
        for n in 0..1100 {
            let id = sender.allocate_request_id().unwrap();
            // Taken before the request is queued: core starts its 10 s timer only after
            // that, so this instant is a sound start for the lower bound.
            let before = Instant::now();
            sender
                .send_request::<TransportCommandMethod>(
                    id.clone(),
                    &TransportCommand {
                        seq: 9000,
                        op: TransportOp::Seek,
                        frame: Some(n),
                        r#loop: None,
                        stops: None,
                    },
                    SendWait::Until(Instant::now() + Duration::from_secs(5)),
                )
                .unwrap();
            // Taken once the request is queued, so that a send that waited for room does not
            // widen the upper bound of an immediate answer.
            let queued = Instant::now();
            sent.send((id, (before, queued))).unwrap();
        }
    });
    let sent_at: BTreeMap<_, _> = (0..1100)
        .map(|_| {
            ids.recv_timeout(Duration::from_secs(5))
                .expect("send request deadline")
        })
        .collect();
    assert_eq!(sent_at.len(), 1100);
    let answer_deadline = Instant::now() + Duration::from_secs(15);
    let mut immediate = 0;
    let mut delayed = 0;
    let mut seen = BTreeSet::new();
    for _ in 0..1100 {
        let answer = client.find_until(answer_deadline, |m| {
            matches!(m, Envelope::Response { .. } | Envelope::Error { .. })
        });
        match answer {
            Envelope::Error {
                id: Some(id),
                error,
            } => {
                assert!(seen.insert(id.clone()), "duplicate answer");
                let (before, queued) = sent_at[&id];
                assert_eq!(error.data.code, IPC_TIMEOUT);
                match error.data.params["timeout_ms"].as_u64().unwrap() {
                    0 => {
                        let elapsed = queued.elapsed();
                        assert!(
                            elapsed < Duration::from_secs(5),
                            "immediate timeout took {elapsed:?}"
                        );
                        immediate += 1;
                    }
                    10000 => {
                        let elapsed = before.elapsed();
                        assert!(
                            elapsed >= Duration::from_secs(10),
                            "audio timeout arrived after {elapsed:?}"
                        );
                        delayed += 1;
                    }
                    other => panic!("unexpected timeout {other}"),
                }
            }
            other => panic!("held command succeeded: {other:?}"),
        }
    }
    sending.join().unwrap();
    assert!(immediate >= 76);
    assert_eq!(immediate + delayed, 1100);
    let audio = test.audio.as_ref().unwrap();
    let count = audio
        .received()
        .iter()
        .filter(|r| matches!(r, Received::Transport(_)))
        .count();
    audio.set_options(|o| o.hold_transport = false).unwrap();
    audio.release_held_answers();
    wait_until(|| audio.held_answers_sent() as usize == count, 5);
    let mut frames = BTreeSet::new();
    for _ in 0..count {
        frames.insert(client.notice::<TransportStateChangedMethod>(5).frame);
    }
    assert_eq!(frames.len(), count);
    let result = client
        .call::<TransportCommandMethod>(&TransportCommand {
            seq: 0,
            op: TransportOp::Seek,
            frame: Some(2000),
            r#loop: None,
            stops: None,
        })
        .unwrap();
    assert_eq!(result.seq, count as u64 + 1);
    assert!(
        !client
            .saved
            .iter()
            .any(|m| matches!(m, Envelope::Response { .. } | Envelope::Error { .. })),
        "late answers were forwarded"
    );
    assert_eq!(client.notice::<TransportStateChangedMethod>(5).frame, 2000);
    test.shutdown();
    eprintln!(
        "timing forwarding_limits_time_out_once_and_drop_every_late_answer: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}

#[test]
fn known_but_unserved_methods_return_method_not_found() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let error = client.call::<DeviceListMethod>(&Empty {}).unwrap_err();
    assert_eq!(
        (error.code, error.data.code.as_str()),
        (-32601, IPC_METHOD_NOT_FOUND)
    );
    assert_eq!(error.data.params["component"], "core");
    let params = AuditionStart {
        owner_token: "owner".into(),
        voice_id: "voice".into(),
        source: AuditionSource {
            path: "unused.wav".into(),
            start_frame: None,
        },
        keep_alive_timeout_ms: 1000,
    };
    let error = client.call::<AuditionStartMethod>(&params).unwrap_err();
    assert_eq!(error.code, -32601);
    assert_eq!(error.data.code, IPC_METHOD_NOT_FOUND);
    test.shutdown();
}

#[test]
fn shutdown_ends_sessions_and_guardian_loss_exits_with_failure() {
    let test = Fixture::new(false, None);
    let client = test.client("shell");
    test.shutdown();
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        if matches!(
            client
                .events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .unwrap(),
            ConnectionEvent::Ended(_)
        ) {
            break;
        }
    }
    let test = Fixture::new(false, None);
    test.guardian.close(Duration::ZERO);
    assert_eq!(test.core.wait(3).code(), Some(1));
}

#[test]
fn logs_are_parseable_record_refusals_and_leave_stdout_empty() {
    let test = Fixture::with_command(false, None, |command, folder| {
        command.stdout(fs::File::create(folder.join("stdout.log")).unwrap());
    });
    assert!(Client::connect(&test.run, "worker", None).is_err());
    test.shutdown();
    let lines = log_lines(&test.run, &test.folder.0);
    assert_eq!(lines[0]["evt"], "core.started");
    // At a sign-out Windows ends core after the guardian.
    assert_eq!(lines[2]["evt"], "shutdown.level");
    assert_eq!(lines[2]["lvl"], "info");
    let level = json!({"level": "0x27D", "flags": 0, "osError": null});
    assert_eq!(lines[2]["f"], level);
    assert!(lines.iter().any(|l| l["evt"] == "core.sessionRefused"
        && l["code"] == "CORE_PEER_REFUSED"
        && l["f"]["role"] == "worker"));
    assert!(
        !lines
            .iter()
            .any(|l| l["evt"] == "core.sessionEnded" && l["f"]["role"] == "worker")
    );
    assert_eq!(
        fs::metadata(test.folder.0.join("stdout.log"))
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn oversized_session_replies_are_replaced_and_notice_failures_are_throttled() {
    let test = Fixture::new(false, None);
    let mut writer = test.client("shell");
    let limit = |hello: &mut Hello| hello.max_message_bytes = 1024;
    let mut small = Client::connect_with(&test.run, "shell", limit).unwrap();
    let (track, _) = test.project(&mut writer);
    for n in 10..22 {
        let id = format!("00000000-0000-4000-8000-{n:012x}");
        writer
            .call::<DocApplyMethod>(&DocApply {
                client_seq: n,
                command: command(
                    "track.add",
                    Some(&id),
                    json!({"name":"a".repeat(128),"kind":"audio"}),
                ),
            })
            .unwrap();
    }
    let error = small.call::<DocGetSnapshotMethod>(&Empty {}).unwrap_err();
    assert_eq!(error.code, -32603);
    assert_eq!(error.data.code, IPC_MESSAGE_TOO_LARGE);
    assert!(
        small
            .call::<TaskListMethod>(&Empty {})
            .unwrap()
            .tasks
            .is_empty()
    );
    for n in 30..33 {
        let source = test
            .folder
            .0
            .join("a".repeat(2000))
            .to_string_lossy()
            .into_owned();
        writer.call::<DocApplyMethod>(&DocApply { client_seq:n, command:command("clip.add",None,json!({"trackId":track,"sourcePath":source,"sourceStartFrame":0,"timelineStartTick":0,"lengthFrames":1000})) }).unwrap();
    }
    test.shutdown();
    let lines = log_lines(&test.run, &test.folder.0);
    assert_eq!(
        lines
            .iter()
            .filter(|l| l["evt"] == "core.forwardFailed" && l["f"]["method"] == DOC_GET_SNAPSHOT)
            .count(),
        1
    );
    assert_eq!(
        lines
            .iter()
            .filter(|l| l["evt"] == "core.forwardFailed" && l["f"]["method"] == DOC_CHANGED)
            .count(),
        1
    );
}
