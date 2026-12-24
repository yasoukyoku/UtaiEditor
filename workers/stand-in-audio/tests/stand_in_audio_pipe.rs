// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, RunId, SendWait, envelope,
    pipe::{self, PipeName, PipeSuffix},
};
use utai_protocol::{methods::*, types::*};
use utai_stand_in_audio::{Handle, Options, Received};

fn connect(run: &RunId) -> Arc<Connection> {
    let mut hello = utai_stand_in_audio::hello().unwrap();
    hello.role = Role("core".into());
    hello.instance = "test-core".into();
    let stream = pipe::connect(
        &PipeName::new(run, PipeSuffix::Audio),
        "core",
        Some("audio"),
        Some(Instant::now() + Duration::from_secs(5)),
    )
    .unwrap();
    let connection = Arc::new(
        Connection::client(
            stream,
            hello,
            [],
            Some("audio"),
            Some(run.clone()),
            ConnectionOptions::default(),
        )
        .unwrap(),
    );
    connection
        .wait_ready(Some(Instant::now() + Duration::from_secs(5)))
        .unwrap();
    connection
}

struct Test {
    run: RunId,
    server: Handle,
    connection: Arc<Connection>,
    notices: Vec<Envelope>,
    folder: PathBuf,
    finish: Option<mpsc::Sender<()>>,
    watchdog: Option<thread::JoinHandle<()>>,
    fired: Arc<AtomicBool>,
}
impl Test {
    fn new(options: Options) -> Self {
        let run = RunId::generate().unwrap();
        let folder = std::env::temp_dir().join(format!("stand-in-audio-{run}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test.marker"), b"stand-in audio test").unwrap();
        let server = utai_stand_in_audio::start(run.clone(), options).unwrap();
        let connection = connect(&run);
        let watched = connection.clone();
        let fired = Arc::new(AtomicBool::new(false));
        let did_fire = fired.clone();
        let (finish, done) = mpsc::channel();
        let watchdog = thread::spawn(move || {
            if done.recv_timeout(Duration::from_secs(60)).is_err() {
                did_fire.store(true, Ordering::Release);
                watched.close(Duration::ZERO);
            }
        });
        Self {
            run,
            server,
            connection,
            notices: vec![],
            folder,
            finish: Some(finish),
            watchdog: Some(watchdog),
            fired,
        }
    }
    fn call<M: Method>(&mut self, params: &M::Params) -> M::Result {
        let sender = self.connection.sender();
        let id = sender.allocate_request_id().unwrap();
        sender
            .send_request::<M>(id.clone(), params, SendWait::NoWait)
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match self.connection.next_event(Some(until)) {
                Some(ConnectionEvent::Event(Event::Message(
                    ref message @ Envelope::Response { id: ref reply, .. },
                ))) if *reply == id => {
                    return envelope::typed_result::<M>(message, "core").unwrap();
                }
                Some(ConnectionEvent::Event(Event::Message(
                    notice @ Envelope::Notification { .. },
                ))) => self.notices.push(notice),
                Some(ConnectionEvent::Ready(_)) => {}
                other => panic!("unexpected event while waiting for {}: {other:?}", M::NAME),
            }
        }
    }
    fn notice<M: Method>(&mut self) -> M::Params {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(index) = self
                .notices
                .iter()
                .position(|n| matches!(n,Envelope::Notification{method,..} if method==M::NAME))
            {
                return envelope::typed_params::<M>(&self.notices.remove(index), "core").unwrap();
            }
            match self.connection.next_event(Some(until)) {
                Some(ConnectionEvent::Event(Event::Message(
                    notice @ Envelope::Notification { .. },
                ))) => self.notices.push(notice),
                Some(ConnectionEvent::Ready(_)) => {}
                other => panic!("unexpected event while waiting for {}: {other:?}", M::NAME),
            }
        }
    }
    /// Sends an empty project of this revision and returns the answer.
    fn load(&self, revision: u64) -> Envelope {
        let project = serde_json::from_value(serde_json::json!({
            "revision":revision,"sampleRateHz":48000,"tempoMap":[],"meterMap":[],
            "graph":{"tracks":[],"buses":[],"sends":[],"inserts":[]},
            "metronome":{"enabled":false,"includeInExport":false}
        }))
        .unwrap();
        let sender = self.connection.sender();
        let id = sender.allocate_request_id().unwrap();
        sender
            .send_request::<EngineLoadProjectMethod>(id, &project, SendWait::NoWait)
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            match self.connection.next_event(Some(until)) {
                Some(ConnectionEvent::Ready(_)) => {}
                Some(ConnectionEvent::Event(Event::Message(
                    answer @ (Envelope::Response { .. } | Envelope::Error { .. }),
                ))) => return answer,
                other => panic!("unexpected event while waiting for a load: {other:?}"),
            }
        }
    }
    /// Names revision 1.
    fn export(&self, id: &str) -> ExportRun {
        ExportRun {
            task_id: id.into(),
            revision: 1,
            output_path: self
                .folder
                .join(format!("{id}.wav"))
                .to_string_lossy()
                .into_owned(),
            temp_path: self
                .folder
                .join(format!("{id}.partial"))
                .to_string_lossy()
                .into_owned(),
            format: ExportFormat::Wav,
            bit_depth: 24,
            sample_format: SampleFormat::Int,
            range_frames: FrameRange {
                start_frame: 100,
                end_frame: 1100,
            },
            include_metronome: false,
            started_at: "2026-01-01T00:00:00.000+00:00".into(),
        }
    }
}
impl Drop for Test {
    fn drop(&mut self) {
        self.connection.close(Duration::ZERO);
        self.server.stop();
        if let Some(finish) = self.finish.take() {
            let _ = finish.send(());
        }
        if let Some(watchdog) = self.watchdog.take() {
            let _ = watchdog.join();
        }
        if self.fired.load(Ordering::Acquire) {
            if thread::panicking() {
                eprintln!("watchdog fired");
            } else {
                panic!("watchdog fired");
            }
        }
        if !thread::panicking()
            && fs::read(self.folder.join("test.marker")).ok().as_deref()
                == Some(b"stand-in audio test")
        {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }
}

#[test]
fn transport_state_machine_and_sequence_echo() {
    let mut test = Test::new(Options::default());
    let mut frame = 0;
    for (n, (op, wanted)) in [
        (TransportOp::Play, TransportState::Playing),
        (TransportOp::Seek, TransportState::Playing),
        (TransportOp::Pause, TransportState::Paused),
        (TransportOp::SetLoop, TransportState::Paused),
        (TransportOp::Stop, TransportState::Stopped),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = n as u64 + 1;
        let command = TransportCommand {
            seq,
            frame: if op == TransportOp::Seek {
                Some(1234)
            } else {
                None
            },
            r#loop: if op == TransportOp::SetLoop {
                Some(Loop {
                    enabled: true,
                    start_frame: 10,
                    end_frame: 100,
                })
            } else {
                None
            },
            op,
            stops: None,
        };
        if command.frame.is_some() {
            frame = 1234;
        }
        let result = test.call::<TransportCommandMethod>(&command);
        assert_eq!(
            result,
            TransportResult {
                seq,
                accepted: true,
                state: wanted.clone()
            }
        );
        let changed = test.notice::<TransportStateChangedMethod>();
        assert_eq!(
            (changed.seq, changed.state, changed.frame, changed.epoch),
            (seq, wanted, frame, 1)
        );
    }
    for op in [TransportOp::Seek, TransportOp::SetLoop] {
        let result = test.call::<TransportCommandMethod>(&TransportCommand {
            seq: 99,
            op,
            frame: None,
            r#loop: None,
            stops: None,
        });
        assert!(!result.accepted);
        assert_eq!(result.seq, 99);
    }
    assert!(test.notices.is_empty(), "refused transport sent a notice");
    let quiet_deadline = Instant::now() + Duration::from_millis(100);
    assert!(
        test.connection.next_event(Some(quiet_deadline)).is_none(),
        "refused transport sent an event"
    );
    let description = test.call::<EngineDescribeMethod>(&Empty {});
    assert_eq!(description.transport.frame, 1234);
    assert_eq!(description.transport.state, TransportState::Stopped);
    assert_eq!(description.counters.underruns, 0);
    assert!(description.exports.is_empty());
    let records = test.server.received();
    assert_eq!(
        records
            .iter()
            .filter(|r| matches!(r, Received::Transport(_)))
            .count(),
        7
    );
}

#[test]
fn completed_export_renames_and_replaces_the_placeholder() {
    let steps = 7;
    let mut test = Test::new(Options {
        export_steps: steps,
        export_interval: Duration::from_millis(5),
        ..Default::default()
    });
    test.load(1);
    let run = test.export("completed");
    fs::write(&run.output_path, b"previous").unwrap();
    assert!(test.call::<ExportRunMethod>(&run).accepted);
    let finished = test.notice::<ExportFinishedMethod>();
    assert_eq!(finished.outcome, Outcome::Completed);
    assert!(!PathBuf::from(&run.temp_path).exists());
    let text = fs::read_to_string(&run.output_path).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines[0], "utai stand-in export");
    assert_eq!(serde_json::from_str::<ExportRun>(lines[1]).unwrap(), run);
    let progress: Vec<_> = (0..steps)
        .map(|_| test.notice::<ExportProgressMethod>())
        .collect();
    assert!(progress.iter().all(|p| p.total_frames == 1000));
    assert_eq!(progress.last().unwrap().rendered_frames, 1000);
    assert!(
        !test
            .notices
            .iter()
            .any(|m| matches!(m,Envelope::Notification{method,..} if method == EXPORT_PROGRESS))
    );
    assert!(
        test.connection
            .next_event(Some(Instant::now() + Duration::from_millis(100)))
            .is_none()
    );
}

#[test]
fn an_export_fails_without_a_file_unless_the_last_load_was_of_its_revision() {
    let mut test = Test::new(Options::default());
    let run = test.export("refused");
    let export = |test: &mut Test| {
        assert!(test.call::<ExportRunMethod>(&run).accepted);
        let finished = test.notice::<ExportFinishedMethod>();
        assert_eq!(
            PathBuf::from(&run.output_path).exists(),
            finished.outcome == Outcome::Completed
        );
        assert!(!PathBuf::from(&run.temp_path).exists());
        finished.error
    };
    assert_eq!(export(&mut test).unwrap().code, "AUDIO_NO_PROJECT");
    test.load(2);
    assert_eq!(export(&mut test).unwrap().code, "AUDIO_NO_PROJECT");
    test.load(1);
    test.server
        .set_options(|options| options.fail_load_project = true)
        .unwrap();
    let Envelope::Error { error: refusal, .. } = test.load(1) else {
        panic!("the load was not refused");
    };
    for _ in 0..2 {
        assert_eq!(export(&mut test).as_ref(), Some(&refusal.data));
    }
    test.server
        .set_options(|options| options.fail_load_project = false)
        .unwrap();
    test.load(1);
    assert_eq!(export(&mut test), None);
}

#[test]
fn cancelled_export_removes_the_temporary_file() {
    let mut test = Test::new(Options {
        export_steps: 50,
        ..Default::default()
    });
    test.load(1);
    let run = test.export("cancelled");
    assert!(test.call::<ExportRunMethod>(&run).accepted);
    let _ = test.notice::<ExportProgressMethod>();
    assert!(PathBuf::from(&run.temp_path).exists());
    assert!(
        test.call::<TaskCancelMethod>(&TaskCancel {
            task_id: run.task_id.clone()
        })
        .accepted
    );
    assert!(
        !test
            .notices
            .iter()
            .any(|m| matches!(m,Envelope::Notification{method,..} if method == EXPORT_FINISHED)),
        "export finished before cancel answer"
    );
    let finished = test.notice::<ExportFinishedMethod>();
    assert_eq!(finished.outcome, Outcome::Cancelled);
    assert!(!PathBuf::from(&run.temp_path).exists());
    assert!(!PathBuf::from(&run.output_path).exists());
}

#[test]
fn held_answers_do_not_change_transport_until_released() {
    let mut test = Test::new(Options {
        hold_transport: true,
        ..Default::default()
    });
    let sender = test.connection.sender();
    let id = sender.allocate_request_id().unwrap();
    sender
        .send_request::<TransportCommandMethod>(
            id,
            &TransportCommand {
                seq: 8,
                op: TransportOp::Seek,
                frame: Some(789),
                r#loop: None,
                stops: None,
            },
            SendWait::NoWait,
        )
        .unwrap();
    let before = test.call::<EngineDescribeMethod>(&Empty {});
    assert_eq!(before.transport.frame, 0);
    test.server.release_held_answers();
    let until = Instant::now() + Duration::from_secs(5);
    match test.connection.next_event(Some(until)) {
        Some(ConnectionEvent::Event(Event::Message(message @ Envelope::Response { .. }))) => {
            let result =
                envelope::typed_result::<TransportCommandMethod>(&message, "core").unwrap();
            assert_eq!(result.seq, 8);
        }
        other => panic!("expected held result: {other:?}"),
    }
    assert_eq!(test.notice::<TransportStateChangedMethod>().frame, 789);
    assert_eq!(test.server.held_answers_sent(), 1);
}

#[test]
fn the_next_core_hears_of_the_state_and_of_the_exports_of_the_one_before() {
    let mut test = Test::new(Options::default());
    test.load(1);
    let command = |command| serde_json::from_value::<TransportCommand>(command).unwrap();
    let seek = command(serde_json::json!({"seq":5,"op":"seek","frame":77}));
    test.call::<TransportCommandMethod>(&command(serde_json::json!({"seq":4,"op":"play"})));
    test.call::<TransportCommandMethod>(&seek);
    let done = test.export("done");
    assert!(test.call::<ExportRunMethod>(&done).accepted);
    let finished = test.notice::<ExportFinishedMethod>();
    test.notices.clear();
    let slow = |options: &mut Options| options.export_steps = 1000;
    test.server.set_options(slow).unwrap();
    let runs = test.export("runs");
    assert!(test.call::<ExportRunMethod>(&runs).accepted);
    let progress = test.notice::<ExportProgressMethod>();
    let described = test.call::<EngineDescribeMethod>(&Empty {});
    assert_eq!(
        (&described.exports[0].run, &described.exports[0].finished),
        (&runs, &None)
    );
    assert!(described.exports[0].rendered_frames >= progress.rendered_frames);

    test.server.end_connection();
    test.connection = connect(&test.run);
    test.notices.clear();
    let described = test.call::<EngineDescribeMethod>(&Empty {});
    assert_eq!(
        (
            described.loaded_revision,
            described.transport.seq,
            described.transport.frame
        ),
        (1, 5, 77)
    );
    assert_eq!(described.transport.state, TransportState::Playing);
    assert_eq!(described.exports.len(), 2);
    assert_eq!(
        (&described.exports[0].run, &described.exports[0].finished),
        (&runs, &None)
    );
    let ended = ExportState {
        run: done,
        rendered_frames: 1000,
        finished: Some(finished),
    };
    assert_eq!(described.exports[1], ended);
    assert_eq!(test.notice::<ExportProgressMethod>().task_id, "runs");
    let task_id = "runs".into();
    assert!(
        test.call::<TaskCancelMethod>(&TaskCancel { task_id })
            .accepted
    );
    let cancelled = test.notice::<ExportFinishedMethod>();
    assert_eq!(cancelled.outcome, Outcome::Cancelled);
    test.notices.clear();

    // A test can say something else, and it can keep an answer back.
    let other = EngineDescription {
        loaded_revision: 9,
        ..described
    };
    let change = |options: &mut Options| {
        options.describe = Some(other.clone());
        options.unanswered = vec![TRANSPORT_COMMAND];
    };
    test.server.set_options(change).unwrap();
    let sender = test.connection.sender();
    let id = sender.allocate_request_id().unwrap();
    sender
        .send_request::<TransportCommandMethod>(id, &seek, SendWait::NoWait)
        .unwrap();
    assert_eq!(test.call::<EngineDescribeMethod>(&Empty {}), other);
    test.server.notify::<ExportProgressMethod>(&progress);
    assert_eq!(test.notice::<ExportProgressMethod>(), progress);
    let received = test.server.received();
    assert_eq!(
        received[received.len() - 2..],
        [Received::Transport(seek), Received::Describe]
    );
}

#[test]
fn exports_go_on_without_a_connection_until_the_stand_in_stops() {
    let mut test = Test::new(Options::default());
    test.load(1);
    let unheard = test.export("unheard");
    assert!(test.call::<ExportRunMethod>(&unheard).accepted);
    test.server.end_connection();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !PathBuf::from(&unheard.output_path).exists() {
        assert!(Instant::now() < deadline, "export deadline");
        thread::sleep(Duration::from_millis(10));
    }

    test.connection = connect(&test.run);
    test.notices.clear();
    // The file is there a moment before its end is known.
    let ended = loop {
        let mut exports = test.call::<EngineDescribeMethod>(&Empty {}).exports;
        assert!(Instant::now() < deadline, "export deadline");
        if let Some(finished) = exports.remove(0).finished {
            break finished;
        }
    };
    assert_eq!(ended.outcome, Outcome::Completed);

    let slow = |options: &mut Options| options.export_steps = 1000;
    test.server.set_options(slow).unwrap();
    let cut = test.export("cut");
    assert!(test.call::<ExportRunMethod>(&cut).accepted);
    while test.notice::<ExportProgressMethod>().task_id != "cut" {}
    assert!(PathBuf::from(&cut.temp_path).exists());
    test.server.stop();
    assert!(!PathBuf::from(&cut.temp_path).exists());
    assert!(!PathBuf::from(&cut.output_path).exists());
}

#[test]
fn option_changes_validate_atomically_and_releases_do_not_cover_later_commands() {
    let mut test = Test::new(Options {
        hold_transport: true,
        ..Default::default()
    });
    assert!(
        test.server
            .set_options(|options| options.export_steps = 0)
            .is_err()
    );
    assert!(
        test.server
            .set_options(|options| options.export_interval = Duration::MAX)
            .is_err()
    );
    test.server.release_held_answers();
    let sender = test.connection.sender();
    let id = sender.allocate_request_id().unwrap();
    sender
        .send_request::<TransportCommandMethod>(
            id,
            &TransportCommand {
                seq: 1,
                op: TransportOp::Seek,
                frame: Some(99),
                r#loop: None,
                stops: None,
            },
            SendWait::NoWait,
        )
        .unwrap();
    assert_eq!(
        test.call::<EngineDescribeMethod>(&Empty {}).transport.frame,
        0
    );
    assert_eq!(test.server.held_answers_sent(), 0);
    assert!(
        test.connection
            .next_event(Some(Instant::now() + Duration::from_millis(100)))
            .is_none()
    );
    test.server.release_held_answers();
    let deadline = Instant::now() + Duration::from_secs(5);
    assert!(matches!(
        test.connection.next_event(Some(deadline)),
        Some(ConnectionEvent::Event(Event::Message(
            Envelope::Response { .. }
        )))
    ));
    assert_eq!(test.notice::<TransportStateChangedMethod>().frame, 99);
}

#[test]
fn worker_role_is_refused_with_a_coded_invalid_request() {
    use utai_ipc::{Decoder, Frame, Transport};
    let _watchdog = Test::new(Options::default());
    let run = RunId::generate().unwrap();
    let _server = utai_stand_in_audio::start(run.clone(), Options::default()).unwrap();
    let stream = pipe::connect(
        &PipeName::new(&run, PipeSuffix::Audio),
        "worker",
        Some("audio"),
        Some(Instant::now() + Duration::from_secs(5)),
    )
    .unwrap();
    let mut raw = stream.into_parts();
    struct Close(Arc<dyn utai_ipc::transport::Close>);
    impl Drop for Close {
        fn drop(&mut self) {
            self.0.close();
        }
    }
    let _close = Close(raw.closer.clone());
    let mut hello = utai_stand_in_audio::hello().unwrap();
    hello.role = Role("worker".into());
    let request =
        serde_json::json!({"jsonrpc":"2.0","id":1,"method":"session.hello","params":hello});
    let deadline = Instant::now() + Duration::from_secs(5);
    raw.writer
        .write_all(
            &Frame::Json(serde_json::to_vec(&request).unwrap()).encode(),
            Some(deadline),
        )
        .unwrap();
    let mut decoder = Decoder::new(
        utai_protocol::constants::MAX_MESSAGE_BYTES as usize,
        "audio",
    );
    let mut buffer = [0; 8192];
    loop {
        let size = raw.reader.read(&mut buffer, Some(deadline)).unwrap();
        assert_ne!(size, 0, "missing refusal");
        if let Some(frame) = decoder.feed(&buffer[..size]).into_iter().next() {
            let Frame::Json(body) = frame.unwrap() else {
                panic!("expected JSON")
            };
            let reply: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(reply["error"]["code"], -32600);
            assert_eq!(reply["error"]["data"]["code"], "IPC_FRAME_MALFORMED");
            assert!(
                reply["error"]["data"]["englishDetail"]
                    .as_str()
                    .unwrap()
                    .contains("worker")
            );
            break;
        }
    }
}
