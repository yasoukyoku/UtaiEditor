// SPDX-License-Identifier: GPL-3.0-or-later
//! Core and an audio process that worked for another core before, or that ends.
use super::*;

/// What audio says of itself after its work for another core.
pub(super) fn told(
    revision: u64,
    state: TransportState,
    exports: Value,
) -> Option<EngineDescription> {
    let transport = json!({"seq":41,"state":state,"frame":480,"epoch":1,"stops":2});
    let counters = json!({"underruns":0,"starvation":0,"clockDiscontinuities":0,"rebuildsByReason":{},"poolBytes":0,
        "readAheadFillFrames":0,"callbackUs":{"p50":0.0,"p99":0.0,"max":0.0}});
    let told = json!({"epoch":1,"loadedRevision":revision,"transport":transport,"exports":exports,
        "counters":counters});
    decode(told)
}
fn export_of_another_core(task: &str) -> Value {
    json!({"taskId":task,"revision":2,"outputPath":r"\\server\share\a.wav","tempPath":r"\\server\share\a.tmp",
        "format":"wav","bitDepth":24,"sampleFormat":"int","rangeFrames":{"startFrame":100,"endFrame":1100},
        "includeMetronome":false,"startedAt":"2026-01-01T00:00:00.000+00:00"})
}
fn ask(client: &Client, op: TransportOp) -> Id {
    client.send::<TransportCommandMethod>(&TransportCommand {
        seq: 0,
        frame: (op == TransportOp::Seek).then_some(5),
        op,
        r#loop: None,
        stops: None,
    })
}
/// The number that core gave a request for transport that audio took.
fn taken(client: &mut Client, id: &Id) -> u64 {
    let answer = client.result::<TransportCommandMethod>(id, 5).unwrap();
    assert!(answer.accepted);
    answer.seq
}
fn state_of(client: &mut Client, task: &str) -> TaskState {
    let tasks = client.call::<TaskListMethod>(&Empty {}).unwrap().tasks;
    tasks.into_iter().find(|t| t.task_id == task).unwrap().state
}
/// What a Play gets while audio may still have a document that is not the one of core.
fn another_document() -> (String, Value) {
    let params = json!({"component":"audio","timeout_ms":0});
    (IPC_TIMEOUT.into(), params)
}
/// Asks for Play again and again until audio takes it, and returns the number that core gave that one.
fn plays_at_last(client: &mut Client) -> u64 {
    let mut number = 0;
    let taken = || {
        let play = ask(client, TransportOp::Play);
        let Envelope::Response { result, .. } = client.answer(&play, 5) else {
            return false;
        };
        number = decode::<TransportResult>(result).seq;
        true
    };
    peers::wait_until(taken, 10);
    number
}

#[test]
fn audio_tells_first_then_what_waited_goes_on_and_then_it_gets_the_document() {
    let ours = made_by(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let audio = Options {
        describe: told(9, TransportState::Playing, json!([])),
        unanswered: vec![ENGINE_DESCRIBE],
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &journal_of(OTHER_DOCUMENT, &ours));
    let mut client = Client::connect(&core.run, "shell", None).unwrap();
    let seek = ask(&client, TransportOp::Seek);
    let play = ask(&client, TransportOp::Play);
    let export = core.export(&client);
    core.asks(&["describe"]);
    drop(open);
    client.settle();
    core.asks(&["describe"]);

    // Audio does not answer the first link, and it does answer the next one.
    let answers = |options: &mut Options| options.unanswered.clear();
    core.audio.set_options(answers).unwrap();
    core.audio.end_connection();
    assert_eq!(taken(&mut client, &seek), 42);
    assert_eq!(refusal(&mut client, &play), another_document());
    let task = client.result::<ExportStartMethod>(&export, 5).unwrap();
    assert_eq!(client.terminal(&task.task_id).state, TaskState::Completed);
    core.asks(&[
        "describe", "describe", "Seek 42", "Stop 43", "load 0", "load 3", "export 3",
    ]);
    let first = client.notice::<TransportStateChangedMethod>(5);
    assert_eq!((first.seq, first.state), (41, TransportState::Playing));
    // Now audio has the document of core.
    let play = ask(&client, TransportOp::Play);
    assert_eq!(taken(&mut client, &play), 44);
    core.end();
}

#[test]
fn a_play_that_waits_keeps_the_count_of_the_stops_that_were_known_when_it_came() {
    let ours = made_by(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let audio = Options {
        unanswered: vec![ENGINE_DESCRIBE],
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &journal_of(OTHER_DOCUMENT, &ours));
    let mut client = Client::connect(&core.run, "shell", None).unwrap();
    let play = |client: &Client, stops| {
        client.send::<TransportCommandMethod>(&TransportCommand {
            seq: 0,
            op: TransportOp::Play,
            frame: None,
            r#loop: None,
            stops,
        })
    };
    // It comes to a new core that has not heard of audio.
    let mut plays = vec![play(&client, None)];
    client.call::<TaskListMethod>(&Empty {}).unwrap();
    core.asks(&["describe"]);
    let answers = |options: &mut Options| options.unanswered.clear();
    core.audio.set_options(answers).unwrap();
    core.audio.end_connection();
    let mut changed = client.notice::<TransportStateChangedMethod>(5);
    assert_eq!(changed.stops, 0);
    changed.stops = 3;
    core.audio.notify::<TransportStateChangedMethod>(&changed);
    assert_eq!(client.notice::<TransportStateChangedMethod>(5), changed);
    plays.push(play(&client, None));
    // The page may know less than core.
    plays.push(play(&client, Some(1)));
    // Another audio process has heard of more Stops, and the next Play comes before it.
    let mut next = told(0, TransportState::Stopped, json!([])).unwrap();
    next.transport.seq = 0;
    next.transport.stops = 5;
    core.audio
        .set_options(|options| options.unanswered.push(ENGINE_DESCRIBE))
        .unwrap();
    core.audio.end_connection();
    until(|| core.asked_of_audio().len() == 3);
    plays.push(play(&client, None));
    client.call::<TaskListMethod>(&Empty {}).unwrap();
    core.audio
        .set_options(|options| {
            options.unanswered.clear();
            options.describe = Some(next);
        })
        .unwrap();
    core.audio.end_connection();
    assert_eq!(client.notice::<TransportStateChangedMethod>(5).stops, 5);

    drop(open);
    for play in &plays {
        taken(&mut client, play);
    }
    let received = core.audio.received().into_iter();
    let counts = received.filter_map(|request| match request {
        Received::Transport(command) => Some(command.stops),
        _ => None,
    });
    assert_eq!(
        counts.collect::<Vec<_>>(),
        [Some(0), Some(3), Some(1), Some(3)]
    );
    core.end();
}

#[test]
fn core_keeps_the_place_of_a_playing_audio_until_the_link_ends_and_no_window_gets_it() {
    enum Says {
        State(TransportState, i64),
        Position(u32, i64),
    }
    use Says::{Position, State};
    use TransportState::{Paused, Playing};
    let (core, mut client) = Running::with(&[]);
    for (index, (says, state, frame)) in [
        (vec![Position(1, 900)], "stopped", 0),
        (
            vec![State(Playing, 500), Position(1, 900), Position(1, 1400)],
            "playing",
            1400,
        ),
        // Another audio process.
        (vec![State(Playing, 500), Position(2, 900)], "playing", 500),
        // A Seek.
        (
            vec![State(Playing, 500), Position(1, 900), State(Playing, 50)],
            "playing",
            50,
        ),
        (
            vec![State(Playing, 500), State(Paused, 700), Position(1, 900)],
            "paused",
            700,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        for says in says {
            match says {
                State(state, frame) => {
                    let mut changed = told(0, state, json!([])).unwrap().transport;
                    changed.frame = frame;
                    core.audio.notify::<TransportStateChangedMethod>(&changed);
                }
                Position(epoch, frame) => core
                    .audio
                    .notify::<TransportPositionMethod>(&TransportPosition { epoch, frame }),
            }
        }
        // Audio refuses a loop that is none, and the answer comes after what it said.
        let refused = ask(&client, TransportOp::SetLoop);
        let refused = client.result::<TransportCommandMethod>(&refused, 5);
        assert!(!refused.unwrap().accepted);
        core.audio.end_connection();
        until(|| core.root.logged("core.audioDown").len() > index);
        let down = &core.root.logged("core.audioDown")[index];
        assert_eq!(
            (&down["state"], &down["frame"]),
            (&json!(state), &json!(frame))
        );
        while client.notice::<EngineStatusMethod>(5).state != EngineState::Running {}
    }
    let is_position = |message: &Envelope| matches!(message, Envelope::Notification { method, .. } if method == TRANSPORT_POSITION);
    assert!(!client.saved.iter().any(is_position));
    core.end();
}

#[test]
fn while_the_journal_is_opened_audio_goes_on_and_core_hears_how_its_exports_end() {
    let ours = made_by(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let finished = |task: &str| ExportFinished {
        task_id: task.into(),
        outcome: Outcome::Completed,
        error: None,
    };
    let exports = json!([
        {"run":export_of_another_core("runs"),"renderedFrames":250},
        {"run":export_of_another_core("ended"),"renderedFrames":1000,"finished":finished("ended")},
    ]);
    let audio = Options {
        describe: told(3, TransportState::Playing, exports),
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &journal_of(OTHER_DOCUMENT, &ours));
    let mut client = core.client();
    let tasks = client.call::<TaskListMethod>(&Empty {}).unwrap().tasks;
    let seen: Vec<_> = tasks
        .iter()
        .map(|t| {
            let times = (t.started_at.as_str(), t.ended_at.as_deref());
            let progress = (t.progress.done, t.progress.total);
            (t.task_id.as_str(), &t.state, progress, times)
        })
        .collect();
    let times = ("2026-01-01T00:00:00.000+00:00", None);
    assert_eq!(
        seen,
        [
            ("runs", &TaskState::Running, (250, Some(1000)), times),
            ("ended", &TaskState::Completed, (1000, Some(1000)), times)
        ]
    );
    core.audio.notify::<ExportFinishedMethod>(&finished("runs"));
    assert_eq!(client.terminal("runs").state, TaskState::Completed);
    let pause = ask(&client, TransportOp::Pause);
    assert_eq!(taken(&mut client, &pause), 42);
    // The end that another core may have told already is no news.
    let of_the_ended = |message: &Envelope| matches!(message, Envelope::Notification { params, .. } if params["task"]["taskId"] == "ended");
    assert!(!client.saved.iter().any(of_the_ended));
    core.asks(&["describe", "Pause 42"]);

    // The same document plays on.
    drop(open);
    assert_eq!(refetched(&mut client), 3);
    core.asks(&["describe", "Pause 42", "load 3"]);
    assert_eq!(core.end(), ours);
}

/// Core with a journal whose opening ends when a file `open` is there. It ends itself when there is a file `end`.
#[test]
#[ignore = "the program that the next test starts"]
fn core_with_a_long_journal() {
    let config = Config::read().unwrap();
    fs::create_dir_all(&config.log_dir).unwrap();
    let log = Logger::new(&config.log_dir, "core", "core", config.run.as_str()).unwrap();
    let log = Arc::new(log);
    let files = records::Files::new(config.data_root.clone(), log.clone());
    // The test that started this one removes the folder.
    let root = std::mem::ManuallyDrop::new(Root(config.data_root.clone()));
    let (disk, script) = Disk::new(&root);
    let (open, end) = (config.app_root.join("open"), config.app_root.join("end"));
    thread::spawn(move || {
        until(|| end.exists());
        std::process::exit(0)
    });
    script.lock().unwrap().meanwhile = Some(Box::new(move |_| until(|| open.exists())));
    serve(config, log, disk, files);
}

#[test]
fn a_long_opening_is_no_hang_for_the_guardian_and_keeps_no_stop_from_audio() {
    /// Its end is the end of everything that it started.
    struct Started(std::process::Child);
    impl Drop for Started {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let root = Root::new();
    let recovery = root.0.join(r"data\recovery");
    fs::create_dir_all(&recovery).unwrap();
    let ours = made_by(&[set_format()]);
    let journal = journal_of(OTHER_DOCUMENT, &ours);
    fs::write(recovery.join("document.utai-journal"), journal).unwrap();

    let limit = 3000;
    let this = std::env::current_exe().unwrap();
    let name = "runtime::tests::audio::core_with_a_long_journal";
    let child = json!({"role":"core","instance":"core","exe":this,"args":["--exact",name,"--ignored"],
        "heartbeatTimeoutMs":limit});
    let plan = root.0.join("plan.json");
    fs::write(&plan, json!({"children":[child]}).to_string()).unwrap();
    let run = RunId::generate().unwrap();
    let audio = Options {
        describe: told(1, TransportState::Playing, json!([])),
        ..Default::default()
    };
    let audio = utai_stand_in_audio::start(run.clone(), audio).unwrap();
    let mut programs = this.ancestors().map(|folder| folder.join("UtaiEditor.exe"));
    let guardian = programs.find(|program| program.is_file());
    let mut command = std::process::Command::new(guardian.expect("cargo build -p utai-guardian"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("UTAI_") {
            command.env_remove(key);
        }
    }
    // With streams that lead nowhere the guardian takes this for a program and never opens a window.
    let nowhere = std::process::Stdio::null;
    command.stdin(nowhere()).stdout(nowhere()).stderr(nowhere());
    command.arg("--plan").arg(&plan);
    command.arg("--app-root").arg(&root.0);
    command.args(["--run-id", run.as_str()]);
    let mut guardian = Started(command.spawn().unwrap());
    let log = root
        .0
        .join(format!(r"logs\guardian.{}.0.jsonl", &run.as_str()[..8]));
    let says = |event: &str| -> Option<Value> {
        let text = fs::read_to_string(&log).unwrap_or_default();
        let lines = text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok());
        lines.into_iter().find(|line: &Value| line["evt"] == event)
    };
    until(|| says("proc.ready").is_some());
    let over = Instant::now() + Duration::from_millis(limit + 1000);
    let mut client = Client::connect(&run, "shell", None).unwrap();
    while client.notice::<EngineStatusMethod>(5).state != EngineState::Running {}
    thread::sleep(over.saturating_duration_since(Instant::now()));
    let stop = ask(&client, TransportOp::Stop);
    assert_eq!(taken(&mut client, &stop), 42);
    let received = audio.received();
    assert!(
        matches!(&received[..], [Received::Describe, Received::Transport(stop)] if stop.op == TransportOp::Stop)
    );
    fs::write(root.0.join("open"), "").unwrap();
    assert_eq!(snapshot(&mut client), ours.snapshot());
    fs::write(root.0.join("end"), "").unwrap();
    let ended = || guardian.0.try_wait().unwrap().is_some();
    peers::wait_until(ended, 10);
    assert!(says("proc.hang").is_none());
    let end = says("proc.ended").unwrap();
    let silent = end["f"]["longestSilenceMs"].as_u64().unwrap();
    assert!(silent < limit, "{end}");
}

#[test]
fn without_a_document_audio_is_silent_and_play_says_why() {
    let mut damaged = journal_of(OTHER_DOCUMENT, &made_by(&[set_format(), add_track()]));
    damaged[20] ^= 1;
    let audio = Options {
        describe: told(2, TransportState::Stopped, json!([])),
        hold_transport: true,
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &damaged);
    let mut client = core.client();
    let early = ask(&client, TransportOp::Play);
    core.asks(&["describe", "Play 42"]);
    drop(open);
    assert_eq!(refetched(&mut client), 0);
    // Audio has not said yet that it plays.
    core.asks(&["describe", "Play 42", "Stop 43", "load 0"]);
    let corrupt = json!({"path":core.root.journal()});
    let play = ask(&client, TransportOp::Play);
    let refused = refusal(&mut client, &play);
    assert_eq!(refused, ("STORAGE_CORRUPT".into(), corrupt.clone()));
    let answers = |options: &mut Options| options.hold_transport = false;
    core.audio.set_options(answers).unwrap();
    assert_eq!(taken(&mut client, &early), 42);
    let play = ask(&client, TransportOp::Play);
    let refused = refusal(&mut client, &play);
    assert_eq!(refused, ("STORAGE_CORRUPT".into(), corrupt));

    // A new document has nothing to play, and that is no error once audio has said that it let the old one go.
    let new = recover(&client, DocRecoverChoice::New);
    client.result::<DocRecoverMethod>(&new, 5).unwrap();
    assert_eq!(plays_at_last(&mut client), 44);
    let format = send(&client, &set_format());
    client.result::<DocApplyMethod>(&format, 5).unwrap();
    core.asks(&[
        "describe", "Play 42", "Stop 43", "load 0", "Play 44", "load 1",
    ]);
    core.end();
}

#[test]
fn a_journal_that_is_held_for_a_moment_leaves_audio_alone_until_core_has_tried_again() {
    let ours = made_by(&[set_format(), add_track()]);
    for held_on in [false, true] {
        let audio = Options {
            describe: told(2, TransportState::Playing, json!([])),
            ..Default::default()
        };
        let (core, open) = opening_beside(audio, &journal_of(OTHER_DOCUMENT, &ours));
        let mut client = core.client();
        let writer = core.root.writer();
        drop(open);
        assert_eq!(refetched(&mut client), 0);
        let held = json!({"path":core.root.journal(),"os_error":32});
        let held = ("STORAGE_CANNOT_READ".to_owned(), held);
        let play = ask(&client, TransportOp::Play);
        assert_eq!(refusal(&mut client, &play), held);
        // A user who does not wait for core does not stop the sound with that.
        let again = recover(&client, DocRecoverChoice::Again);
        assert_eq!(refusal(&mut client, &again), held);
        let pause = ask(&client, TransportOp::Pause);
        assert_eq!(taken(&mut client, &pause), 42);
        let mut asked = vec!["describe", "Pause 42"];
        core.asks(&asked);
        if held_on {
            asked.extend(["Stop 43", "load 0"]);
            core.asks(&asked);
        }
        drop(writer);
        assert_eq!(refetched(&mut client), 2);
        asked.push("load 2");
        core.asks(&asked);
        assert_eq!(core.end(), ours);
    }
}

#[test]
fn audio_that_keeps_another_document_is_asked_again_until_it_lets_go_of_it() {
    let audio = Options {
        describe: told(9, TransportState::Stopped, json!([])),
        fail_load_project: true,
        ..Default::default()
    };
    let ours = made_by(&[set_format()]);
    let (core, open) = opening_beside(audio, &journal_of(OTHER_DOCUMENT, &ours));
    let mut client = core.client();
    drop(open);
    let round = |stop: u64| {
        let stop = format!("Stop {stop}");
        ["describe", &stop, "load 0", "load 1"].map(str::to_owned)
    };
    until(|| core.audio.received().len() >= 8);
    assert_eq!(core.asked_of_audio()[..8], [round(42), round(43)].concat());
    let play = ask(&client, TransportOp::Play);
    refusal(&mut client, &play);
    let takes = |options: &mut Options| options.fail_load_project = false;
    core.audio.set_options(takes).unwrap();
    let play = plays_at_last(&mut client);
    let asked = core.asked_of_audio();
    let end = asked.len() - 5;
    // No Play went to audio before.
    assert_eq!(asked[end..end + 4], round(play - 1));
    assert_eq!(asked[end + 4], format!("Play {play}"));
    let status = core.engine_status();
    assert_eq!((status.state, status.error), (EngineState::Running, None));
    core.end();
}

#[test]
fn a_document_that_was_replaced_is_taken_from_audio_again_until_audio_says_that_it_let_it_go() {
    let ours = [set_format(), add_track(), add_clip(CLIP, 10), gain(-2.0)];
    let mut theirs = ours.clone();
    theirs[2] = add_clip(OTHER_CLIP, 10);
    let theirs = made_by(&theirs);
    for refuses in [true, false] {
        let (core, mut client) = Running::with(&ours);
        until(|| core.asked_of_audio().contains(&"load 4".into()));
        // Both documents have the same number of changes, so the revision says nothing. Audio keeps the old one.
        let keeps = |options: &mut Options| {
            options.fail_load_project = refuses;
            if !refuses {
                options.unanswered = vec![ENGINE_LOAD_PROJECT];
            }
        };
        core.audio.set_options(keeps).unwrap();
        let bytes = journal_of(OTHER_DOCUMENT, &theirs);
        in_doubt(&core, &mut client, move |path| {
            fs::write(path, bytes).unwrap()
        });
        let next = send(&client, &gain(-3.0));
        refusal(&mut client, &next);
        let begins = || {
            let asked = core.asked_of_audio().into_iter().enumerate();
            let describes = asked.filter(|(_, asked)| asked == "describe");
            describes.map(|(begin, _)| begin).collect::<Vec<_>>()
        };
        if !refuses {
            until(|| core.asked_of_audio().contains(&"load 0".into()));
            let play = ask(&client, TransportOp::Play);
            assert_eq!(refusal(&mut client, &play), another_document());
            let answers = |options: &mut Options| options.unanswered.clear();
            core.audio.set_options(answers).unwrap();
            core.audio.end_connection();
        }
        until(|| {
            begins()
                .get(1)
                .is_some_and(|begin| core.audio.received().len() >= begin + 4)
        });
        let begin = begins()[1];
        let round = ["describe", "Stop 2", "load 0", "load 4"];
        assert_eq!(core.asked_of_audio()[begin..begin + 4], round);
        core.audio
            .set_options(|options| options.fail_load_project = false)
            .unwrap();
        plays_at_last(&mut client);
        assert_eq!(core.end(), theirs);
    }
}

#[test]
fn a_project_of_the_core_before_that_is_still_on_its_way_in_audio_is_taken_away_once() {
    let mut damaged = journal_of(OTHER_DOCUMENT, &made_by(&[set_format(), add_track()]));
    damaged[20] ^= 1;
    let audio = Options {
        describe: told(0, TransportState::Playing, json!([])),
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &damaged);
    let mut client = core.client();
    drop(open);
    core.asks(&["describe", "Stop 42", "load 0"]);
    let new = recover(&client, DocRecoverChoice::New);
    client.result::<DocRecoverMethod>(&new, 5).unwrap();
    for command in [add_track(), set_format()] {
        let id = send(&client, &command);
        client.result::<DocApplyMethod>(&id, 5).unwrap();
    }
    core.asks(&["describe", "Stop 42", "load 0", "load 2"]);
    core.end();
}

#[test]
fn a_new_document_that_the_user_began_is_never_the_one_that_audio_has() {
    let mut damaged = journal_of(OTHER_DOCUMENT, &made_by(&[set_format(), add_track()]));
    damaged[20] ^= 1;
    let audio = Options {
        describe: told(2, TransportState::Playing, json!([])),
        unanswered: vec![ENGINE_DESCRIBE],
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &damaged);
    drop(open);
    let mut client = Client::connect(&core.run, "shell", None).unwrap();
    no_document(&mut client);
    let new = recover(&client, DocRecoverChoice::New);
    client.result::<DocRecoverMethod>(&new, 5).unwrap();
    // It gets more changes than the old one had.
    for command in [set_format(), add_track(), add_clip(CLIP, 10)] {
        let id = send(&client, &command);
        client.result::<DocApplyMethod>(&id, 5).unwrap();
    }
    core.asks(&["describe"]);
    let answers = |options: &mut Options| options.unanswered.clear();
    core.audio.set_options(answers).unwrap();
    core.audio.end_connection();
    core.asks(&["describe", "describe", "Stop 42", "load 0", "load 3"]);
    core.end();
}

#[test]
fn a_load_that_takes_too_long_is_an_error_only_until_audio_has_the_project() {
    let ours = made_by(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let audio = Options {
        hold_loads: true,
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &journal_of(OTHER_DOCUMENT, &ours));
    let mut client = core.client();
    drop(open);
    let status = client.notice::<EngineStatusMethod>(15);
    let limit = json!({"component":"audio","timeout_ms":AUDIO_REQUEST_TIMEOUT_MS});
    let error = status.error.unwrap();
    assert_eq!(
        (error.code.as_str(), json!(error.params)),
        (IPC_TIMEOUT, limit.clone())
    );
    assert_eq!(status.state, EngineState::Running);
    let play = ask(&client, TransportOp::Play);
    assert_eq!(refusal(&mut client, &play), (IPC_TIMEOUT.into(), limit));
    core.heartbeats(2);
    assert_eq!(core.root.logged("core.forwardFailed").len(), 1);

    let loads = |options: &mut Options| options.hold_loads = false;
    core.audio.set_options(loads).unwrap();
    let status = client.notice::<EngineStatusMethod>(5);
    assert_eq!((status.state, status.error), (EngineState::Running, None));
    let play = ask(&client, TransportOp::Play);
    assert_eq!(taken(&mut client, &play), 1);
    core.asks(&["describe", "load 3", "Play 1"]);
    core.end();
}

#[test]
fn what_waits_for_the_opening_goes_on_after_it_but_not_the_play_of_a_window_that_is_gone() {
    let ours = made_by(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let (core, open) = opening(&journal_of(OTHER_DOCUMENT, &ours));
    let (mut client, mut other) = (core.client(), core.client());
    let play = ask(&client, TransportOp::Play);
    ask(&other, TransportOp::Seek);
    ask(&other, TransportOp::Play);
    for window in [&mut client, &mut other] {
        window.call::<TaskListMethod>(&Empty {}).unwrap();
    }
    drop(other);
    until(|| core.root.logged("core.sessionEnded").len() == 1);
    core.asks(&["describe"]);
    drop(open);
    taken(&mut client, &play);
    until(|| core.asked_of_audio().contains(&"load 3".into()));
    let mut asked = core.asked_of_audio();
    // The windows have pipes of their own, so their requests have no order.
    asked[1..3].sort();
    let number = |op: &str| {
        asked[1..3]
            .iter()
            .filter(|asked| asked.starts_with(op))
            .count()
    };
    assert_eq!((asked.len(), number("Play"), number("Seek")), (4, 1, 1));
    core.end();
}

#[test]
fn an_export_that_waited_for_audio_leaves_audio_with_the_newest_changes() {
    let ours = made_by(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let audio = Options {
        unanswered: vec![ENGINE_DESCRIBE],
        ..Default::default()
    };
    let (core, open) = opening_beside(audio, &journal_of(OTHER_DOCUMENT, &ours));
    drop(open);
    let mut client = Client::connect(&core.run, "shell", None).unwrap();
    client.settle();
    let export = core.export(&client);
    let change = send(&client, &gain(-3.0));
    client.result::<DocApplyMethod>(&change, 5).unwrap();
    core.asks(&["describe"]);
    let answers = |options: &mut Options| options.unanswered.clear();
    core.audio.set_options(answers).unwrap();
    core.audio.end_connection();
    client.result::<ExportStartMethod>(&export, 5).unwrap();
    core.asks(&[
        "describe", "describe", "load 4", "load 3", "export 3", "load 4",
    ]);
    core.end();
}

#[test]
fn what_waits_for_audio_goes_with_its_document_and_with_core() {
    let ours = [set_format(), add_track(), add_clip(CLIP, 10)];
    let audio = Options {
        unanswered: vec![ENGINE_DESCRIBE],
        ..Default::default()
    };
    let mut core = Running::beside(audio, Root::new(), |_| {});
    let mut client = Client::connect(&core.run, "shell", None).unwrap();
    client.settle();
    for command in &ours {
        apply(&mut client, command);
    }
    let (pause, export) = (ask(&client, TransportOp::Pause), core.export(&client));
    let theirs = made_by(&ours[..2]);
    let bytes = journal_of(OTHER_DOCUMENT, &theirs);
    in_doubt(&core, &mut client, move |path| {
        fs::write(path, bytes).unwrap()
    });
    let next = send(&client, &gain(-3.0));
    for id in [&next, &export] {
        assert_eq!(refusal(&mut client, id), not_recorded(&core.root));
    }
    let export = core.export(&client);
    client.call::<TaskListMethod>(&Empty {}).unwrap();
    core.asks(&["describe"]);
    send_shutdown(&core.guardian.connection, 3000);
    for id in [&pause, &export] {
        assert_eq!(refusal(&mut client, id), ending());
    }
    core.ended();
    assert_eq!(core.asked_of_audio(), ["describe"]);
    assert_eq!(core.root.document(), theirs);
}

#[test]
fn the_end_of_a_link_ends_no_export_and_the_end_of_audio_loses_those_that_it_did_not_tell_of() {
    let (mut core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let slow = |options: &mut Options| {
        options.export_steps = 1000;
        options.export_interval = Duration::from_secs(1);
    };
    core.audio.set_options(slow).unwrap();
    let path = core.root.0.join("out.wav");
    let is_lost = |task: Task| {
        let error = task.error.unwrap();
        let error = (error.code.as_str(), json!(error.params));
        assert_eq!(error, ("EXPORT_LOST", json!({"path":path})));
        assert_eq!(task.state, TaskState::Lost);
    };
    let begin = |core: &Running, client: &mut Client| {
        let id = core.export(client);
        client.result::<ExportStartMethod>(&id, 5).unwrap().task_id
    };
    let runs = |core: &Running, task: &str| {
        let run = |received| match received {
            Received::Export(run) if run.task_id == task => Some(run),
            _ => None,
        };
        let run = || core.audio.received().into_iter().find_map(run);
        until(|| run().is_some());
        json!([{"run":run(),"renderedFrames":7}])
    };

    // The next link says that it runs, and the one after that does not know it.
    let task = begin(&core, &mut client);
    let exports = runs(&core, &task);
    let tells =
        |options: &mut Options| options.describe = told(3, TransportState::Stopped, exports);
    core.audio.set_options(tells).unwrap();
    core.audio.end_connection();
    let update = client.find(5, |message| matches!(message, Envelope::Notification { params, .. } if params["task"]["progress"]["done"] == 7));
    let Envelope::Notification { params, .. } = update else {
        unreachable!()
    };
    assert_eq!(params["task"]["state"], "running");
    let forgets = |options: &mut Options| {
        options.describe = told(3, TransportState::Stopped, json!([]));
    };
    core.audio.set_options(forgets).unwrap();
    core.audio.end_connection();
    is_lost(client.terminal(&task));

    // What audio sent before its end counts, whatever the guardian says before core has read it.
    let ended = |pid: u32| -> ProcEnded {
        decode(json!({"role":"audio","instance":"audio","pid":pid,"lastLogLines":[]}))
    };
    let own = std::process::id();
    let guardian = core.guardian.connection.sender();
    let say = |ended: ProcEnded| {
        guardian
            .send_notification::<ProcEndedMethod>(&ended, SendWait::NoWait)
            .unwrap()
    };
    while client.notice::<EngineStatusMethod>(5).state != EngineState::Running {}
    let (first, second) = (begin(&core, &mut client), begin(&core, &mut client));
    runs(&core, &second);
    say(ended(own));
    until(|| core.root.logged("proc.ended").len() == 1);
    assert_eq!(state_of(&mut client, &first), TaskState::Running);
    core.audio.notify::<ExportFinishedMethod>(&ExportFinished {
        task_id: first.clone(),
        outcome: Outcome::Completed,
        error: None,
    });
    assert_eq!(client.terminal(&first).state, TaskState::Completed);
    core.audio.end_connection();
    is_lost(client.terminal(&second));

    // Without a link the word of the guardian is enough, if it is about the process that had the exports.
    while client.notice::<EngineStatusMethod>(5).state != EngineState::Running {}
    let task = begin(&core, &mut client);
    let run: ExportRun = decode(runs(&core, &task)[0]["run"].take());
    core.audio.stop();
    while client.notice::<EngineStatusMethod>(5).state != EngineState::Down {}
    // The stand-in tidies up, and a process that dies does not.
    fs::write(&run.temp_path, "a part").unwrap();
    say(ended(own + 1));
    until(|| core.root.logged("proc.ended").len() == 2);
    assert_eq!(state_of(&mut client, &task), TaskState::Running);
    let cancel = cancel(&client, &task);
    assert_eq!(refusal(&mut client, &cancel), gone());
    assert!(std::path::Path::new(&run.temp_path).exists());
    say(ended(own));
    let ended = client.terminal(&task);
    let error = ended.error.unwrap();
    assert_eq!(
        (ended.state, error.code.as_str(), json!(error.params)),
        (
            TaskState::Failed,
            "EXPORT_INTERRUPTED",
            json!({"path":path})
        )
    );
    assert!(!std::path::Path::new(&run.temp_path).exists());
    core.end();
}

pub(super) fn cancel(client: &Client, task: &str) -> Id {
    let task_id = task.into();
    client.send::<TaskCancelMethod>(&TaskCancel { task_id })
}
pub(super) fn is_accepted(client: &mut Client, cancel: &Id) -> bool {
    let answer = client.result::<TaskCancelMethod>(cancel, 5).unwrap();
    answer.accepted
}
pub(super) fn gone() -> (String, Value) {
    (IPC_PEER_GONE.into(), json!({"component":"audio"}))
}
/// The export that audio was asked for.
pub(super) fn asked_for(core: &Running) -> ExportRun {
    let run = |received| match received {
        Received::Export(run) => Some(run),
        _ => None,
    };
    let run = || core.audio.received().into_iter().find_map(run);
    until(|| run().is_some());
    run().unwrap()
}
pub(super) fn completed(task: &str) -> ExportFinished {
    ExportFinished {
        task_id: task.into(),
        outcome: Outcome::Completed,
        error: None,
    }
}
pub(super) fn cancelled(task: &str) -> ExportFinished {
    ExportFinished {
        outcome: Outcome::Cancelled,
        ..completed(task)
    }
}

#[test]
fn windows_that_cancel_an_export_share_one_request_and_can_ask_again_after_a_lost_link() {
    let (core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let slow = |options: &mut Options| {
        options.export_steps = 1000;
        options.export_interval = Duration::from_secs(1);
        options.unanswered = vec![TASK_CANCEL];
    };
    core.audio.set_options(slow).unwrap();
    let export = core.export(&client);
    let started = client.result::<ExportStartMethod>(&export, 5).unwrap();
    let run = asked_for(&core);
    assert_eq!(run.task_id, started.task_id);
    let task = run.task_id.as_str();
    let mut other = core.client();
    let (first, second) = (cancel(&client, task), cancel(&other, task));
    client.settle();
    other.settle();
    let cancels = || {
        let asked = core.asked_of_audio();
        asked.iter().filter(|asked| *asked == "cancel").count()
    };
    // Audio takes one request after the other. So with this answer it has passed over the cancel for good.
    let stop = ask(&client, TransportOp::Stop);
    taken(&mut client, &stop);

    let answers = |options: &mut Options| options.unanswered.clear();
    core.audio.set_options(answers).unwrap();
    core.audio.end_connection();
    assert_eq!(refusal(&mut client, &first), gone());
    assert_eq!(refusal(&mut other, &second), gone());
    assert_eq!(cancels(), 1);
    while client.notice::<EngineStatusMethod>(5).state != EngineState::Running {}
    // The export went on without the link.
    let again = cancel(&client, task);
    assert!(is_accepted(&mut client, &again));
    assert_eq!(cancels(), 2);
    assert_eq!(client.terminal(task).state, TaskState::Cancelled);
    core.end();
}

#[test]
fn a_core_that_is_asked_to_end_ends_the_sound_and_the_exports_too() {
    let (mut core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let slow = |options: &mut Options| {
        options.export_steps = 1000;
        options.export_interval = Duration::from_secs(1);
        options.unanswered = vec![TASK_CANCEL];
    };
    core.audio.set_options(slow).unwrap();
    let play = ask(&client, TransportOp::Play);
    taken(&mut client, &play);
    let export = core.export(&client);
    let task = client.result::<ExportStartMethod>(&export, 5).unwrap();
    send_shutdown(&core.guardian.connection, 30_000);
    // The sound does not wait for the export, and does not begin again.
    let asked = [
        "describe", "load 1", "load 2", "load 3", "Play 1", "export 3", "Stop 2", "cancel",
    ];
    core.asks(&asked);
    let play = ask(&client, TransportOp::Play);
    assert_eq!(refusal(&mut client, &play), ending());
    core.audio
        .notify::<ExportFinishedMethod>(&cancelled(&task.task_id));
    core.ended();
    core.asks(&asked);
}

#[test]
fn an_export_without_an_answer_of_audio_has_an_error_and_is_a_task_only_then() {
    let (core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let silent = |options: &mut Options| options.unanswered = vec![EXPORT_RUN];
    core.audio.set_options(silent).unwrap();
    let export = core.export(&client);
    let run = asked_for(&core);
    let task = run.task_id.as_str();
    let tasks = client.call::<TaskListMethod>(&Empty {}).unwrap().tasks;
    assert_eq!(tasks, []);
    // No window can know the id yet.
    let early = cancel(&client, task);
    assert!(!is_accepted(&mut client, &early));

    let ended = json!([{"run":run,"renderedFrames":9,"finished":completed(task)}]);
    let tells = |options: &mut Options| {
        options.describe = told(3, TransportState::Stopped, ended);
    };
    core.audio.set_options(tells).unwrap();
    core.audio.end_connection();
    assert_eq!(refusal(&mut client, &export), gone());
    assert_eq!(client.terminal(task).state, TaskState::Completed);
    assert!(!core.asked_of_audio().contains(&"cancel".into()));
    core.end();
}

#[test]
fn core_cancels_an_export_that_audio_does_not_answer_in_time_and_hears_its_end() {
    let (core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 10)]);
    let silent = |options: &mut Options| options.unanswered = vec![EXPORT_RUN];
    core.audio.set_options(silent).unwrap();
    let export = core.export(&client);
    let run = asked_for(&core);
    let task = run.task_id.as_str();
    let limit = json!({"component":"audio","timeout_ms":AUDIO_REQUEST_TIMEOUT_MS});
    let late = (IPC_TIMEOUT.into(), limit);
    assert_eq!(refusal_within(&mut client, &export, 15), late);
    // Audio does not accept the cancel of core, and core does not send that of a window after it.
    let mut other = core.client();
    let too_late = cancel(&other, task);
    assert!(!is_accepted(&mut other, &too_late));
    assert_eq!(state_of(&mut other, task), TaskState::Running);
    let asked = core.asked_of_audio();
    assert_eq!(asked[asked.len() - 2..], ["export 3", "cancel"]);

    core.audio.notify::<ExportFinishedMethod>(&completed(task));
    assert_eq!(client.terminal(task).state, TaskState::Completed);
    // What comes after the end changes nothing. It is no failure either: audio can go on with what core gave up.
    let failures = || core.root.logged("core.forwardFailed").len();
    let before = failures();
    core.audio.notify::<ExportProgressMethod>(&ExportProgress {
        task_id: task.into(),
        rendered_frames: 5,
        total_frames: 10,
    });
    let failed = ExportFinished {
        outcome: Outcome::Failed,
        ..completed(task)
    };
    core.audio.notify::<ExportFinishedMethod>(&failed);
    let pause = ask(&client, TransportOp::Pause);
    taken(&mut client, &pause);
    assert_eq!(state_of(&mut client, task), TaskState::Completed);
    assert_eq!(failures(), before);
    core.end();
}
