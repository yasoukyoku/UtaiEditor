// SPDX-License-Identifier: GPL-3.0-or-later
//! The records of exports: what core does with a disk that is slow or full, and what it tells of the exports of the core
//! before.
use super::{
    audio::{asked_for, cancel, cancelled, completed, gone, is_accepted, told as audio_says},
    *,
};
use crate::exports::tests::run_to;
use std::{
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const RUNS: &str = "11111111-0000-4000-8000-000000000001";
const DONE: &str = "22222222-0000-4000-8000-000000000002";
const BROKEN: &str = "33333333-0000-4000-8000-000000000003";
const GONE: &str = "44444444-0000-4000-8000-000000000004";
const HELD: &str = "55555555-0000-4000-8000-000000000005";
const TOLD: &str = "66666666-0000-4000-8000-000000000006";
const TOLD_HELD: &str = "77777777-0000-4000-8000-000000000007";

fn commands() -> [DocCommand; 3] {
    [set_format(), add_track(), add_clip(CLIP, 10)]
}
fn slow(options: &mut Options) {
    options.export_steps = 1000;
    options.export_interval = Duration::from_secs(1);
}
fn output(root: &Root) -> PathBuf {
    root.0.join("out.wav")
}
/// An export of another core, with its record as that core left it, and with its partial file if that is still there.
fn left(root: &Root, task: &str, stage: Stage, partial: bool) -> ExportRun {
    let run = run_to(output(root).to_str().unwrap(), task);
    if partial {
        fs::write(&run.temp_path, "a part").unwrap();
    }
    let record = json!({"utaiExport":1,"run":run,"stage":stage});
    let path = record_of(root, task);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, record.to_string()).unwrap();
    run
}
fn record_of(root: &Root, task: &str) -> PathBuf {
    root.0.join(format!(r"recovery\exports\{task}.json"))
}
fn stage_of(root: &Root, task: &str) -> Value {
    let record = fs::read(record_of(root, task)).unwrap();
    serde_json::from_slice::<Value>(&record).unwrap()["stage"].take()
}
/// Somebody writes this file.
fn writer(path: impl AsRef<Path>) -> fs::File {
    let mut options = fs::OpenOptions::new();
    options.append(true).open(path).unwrap()
}
fn tasks(client: &mut Client) -> Vec<Task> {
    client.call::<TaskListMethod>(&Empty {}).unwrap().tasks
}
/// The state of each task, with the code of its error.
fn states(client: &mut Client) -> BTreeMap<String, (TaskState, String)> {
    let state = |task: Task| {
        let code = task.error.map(|error| error.code).unwrap_or_default();
        (task.task_id, (task.state, code))
    };
    tasks(client).into_iter().map(state).collect()
}
fn state(client: &mut Client, task: &str) -> Option<TaskState> {
    states(client).remove(task).map(|(state, _)| state)
}
/// Waits until core says this of its tasks.
fn tells(client: &mut Client, expected: &[(&str, TaskState, &str)]) {
    let expected = expected.iter().map(|(task, state, code)| {
        let of_it = (state.clone(), code.to_string());
        (task.to_string(), of_it)
    });
    let expected = expected.collect();
    peers::wait_until(|| states(client) == expected);
}
fn exports_of(core: &Running) -> usize {
    let asked = core.asked_of_audio();
    asked.iter().filter(|a| a.starts_with("export")).count()
}
fn no_time_for_the_record() -> (String, Value) {
    let params = json!({"component":"core","timeout_ms":AUDIO_REQUEST_TIMEOUT_MS});
    (IPC_TIMEOUT.into(), params)
}
/// Begins an export that takes very long.
fn begin_a_long_one(core: &Running, client: &mut Client) -> String {
    core.audio.set_options(slow).unwrap();
    let export = core.export(client);
    let task = client.result::<ExportStartMethod>(&export).unwrap();
    task.task_id
}
/// Ends core and gives its data root to the next one.
fn leave(core: Running) -> Root {
    leave_in(core, IN_TIME)
}
fn leave_in(mut core: Running, milliseconds: u32) -> Root {
    send_shutdown(&core.guardian.connection, milliseconds);
    core.ended();
    std::mem::replace(&mut core.root, Root::new())
}
/// A core beside this audio that is just before its records.
fn before_the_records(audio: Options, root: Root) -> (Running, mpsc::Sender<()>) {
    patient(Duration::ZERO, audio, root)
}
/// The same, with this time on top of the limits of an export.
fn patient(export_grace: Duration, audio: Options, root: Root) -> (Running, mpsc::Sender<()>) {
    let mut gate = None;
    let gated = |script: &mut Script| gate = Some(opening_waits(script));
    let core = Running::patient(export_grace, audio, root, gated);
    let (stands, open) = gate.unwrap();
    stands.recv_timeout(DEADLINE).unwrap();
    (core, open)
}

#[test]
fn audio_is_asked_for_an_export_only_when_its_record_is_on_the_disk() {
    let (core, mut client) = Running::with(&commands());
    core.audio.set_options(slow).unwrap();
    let (stands, open) = core.export_gate(|calls| &mut calls.write);
    let export = core.export(&client);
    stands.recv_timeout(DEADLINE).unwrap();
    core.heartbeats(2);
    assert_eq!(snapshot(&mut client).revision, 3);
    assert_eq!(tasks(&mut client), []);
    assert!(!told(&client), "{:?}", client.saved);
    assert_eq!(exports_of(&core), 0);
    drop(open);
    let task = client.result::<ExportStartMethod>(&export).unwrap();
    let run = asked_for(&core);
    assert_eq!(run.task_id, task.task_id);
    let record = fs::read(record_of(&core.root, &task.task_id)).unwrap();
    let expected = json!({"utaiExport":1,"run":run,"stage":"open"});
    assert_eq!(serde_json::from_slice::<Value>(&record).unwrap(), expected);
    // The record says that audio has accepted the cancel until the task has ended.
    let cancel = cancel(&client, &task.task_id);
    assert!(is_accepted(&mut client, &cancel));
    let ended = client.terminal(&task.task_id);
    assert_eq!(ended.state, TaskState::Cancelled);
    until(|| core.records().is_empty());
    assert_eq!(
        core.export_calls.lock().unwrap().written,
        [Stage::Open, Stage::Cancelled(By::Page)]
    );

    // Audio does not take this one, so nothing is left of it.
    let refuses = |options: &mut Options| options.refuse_exports = true;
    core.audio.set_options(refuses).unwrap();
    let export = core.export(&client);
    assert_eq!(refusal(&mut client, &export).0, "EXPORT_FAILED");
    until(|| core.records().is_empty());
    assert_eq!(tasks(&mut client).len(), 1);
    core.end();
}

#[test]
fn an_export_without_a_record_is_not_begun_and_the_page_hears_why() {
    let (core, mut client) = Running::with(&commands());
    // Nothing can be written there.
    let folder = core.root.0.join(r"recovery\exports");
    fs::write(&folder, "").unwrap();
    let export = core.export(&client);
    let (code, params) = refusal(&mut client, &export);
    assert_eq!(code, "STORAGE_CANNOT_WRITE");
    let path = params["path"].as_str().unwrap();
    assert!(path.starts_with(folder.to_str().unwrap()), "{path}");
    fs::remove_file(&folder).unwrap();

    // The disk never gives an answer. All but the export goes on.
    let (stands, open) = core.export_gate(|calls| &mut calls.write);
    let export = core.export(&client);
    stands.recv_timeout(DEADLINE).unwrap();
    core.heartbeats(2);
    assert_eq!(refusal(&mut client, &export), no_time_for_the_record());
    core.heartbeats(2);
    drop(open);
    // A record that comes all the same goes again.
    until(|| folder.is_dir() && core.records().is_empty());
    let export = core.export(&client);
    let task = client.result::<ExportStartMethod>(&export).unwrap();
    let ended = client.terminal(&task.task_id);
    assert_eq!(ended.state, TaskState::Completed);
    assert_eq!(tasks(&mut client), [ended]);
    assert_eq!(exports_of(&core), 1);
    core.end();
}

#[test]
fn an_export_whose_record_is_being_written_goes_with_its_document_with_audio_and_with_core() {
    let ways = ["another document", "no audio", "silent audio", "the end"];
    for way in ways {
        let (mut core, mut client) = Running::with(&commands());
        let (stands, open) = core.export_gate(|calls| &mut calls.write);
        let export = core.export(&client);
        stands.recv_timeout(DEADLINE).unwrap();
        match way {
            "another document" => {
                let bytes = journal_of(OTHER_DOCUMENT, &made_by(&commands()[..2]));
                in_doubt(&core, &mut client, move |path| {
                    fs::write(path, bytes).unwrap()
                });
                let next = send(&client, &gain(-3.0));
                for id in [&next, &export] {
                    assert_eq!(refusal(&mut client, id), not_recorded(&core.root));
                }
                drop(open);
            }
            "no audio" => {
                core.audio.stop();
                while client.notice::<EngineStatusMethod>().state != EngineState::Restarting {}
                drop(open);
                assert_eq!(refusal(&mut client, &export), gone());
            }
            // There is a new link, but audio has not said yet what it has.
            "silent audio" => {
                let silent = |options: &mut Options| options.unanswered = vec![ENGINE_DESCRIBE];
                core.audio.set_options(silent).unwrap();
                core.audio.end_connection();
                let describes = || {
                    let asked = core.asked_of_audio();
                    asked.iter().filter(|asked| *asked == "describe").count()
                };
                until(|| describes() == 2);
                drop(open);
                assert_eq!(refusal(&mut client, &export), gone());
            }
            _ => {
                send_shutdown(&core.guardian.connection, IN_TIME);
                assert_eq!(refusal(&mut client, &export), ending());
                // Core waits until the disk has no word of it any more.
                core.heartbeats(1);
                drop(open);
                core.ended();
                assert_eq!(core.records(), [""; 0]);
            }
        }
        let written = core.root.0.join(r"recovery\exports");
        until(|| written.is_dir() && core.records().is_empty());
        assert_eq!(exports_of(&core), 0, "{way}");
        if core.core.is_some() {
            assert_eq!(tasks(&mut client), []);
            core.end();
        }
    }
}

#[test]
fn a_new_core_tells_how_the_exports_of_the_core_before_ended_and_tidies_up() {
    // Audio tells of its exports before core can read the records, or after it.
    for audio_first in [true, false] {
        let root = Root::new();
        let runs = left(&root, RUNS, Stage::Open, false);
        let done = left(&root, DONE, Stage::Open, false);
        let broken = left(&root, BROKEN, Stage::Open, true).temp_path;
        left(&root, GONE, Stage::Open, false);
        let held = left(&root, HELD, Stage::Open, true).temp_path;
        let known = left(&root, TOLD, Stage::Ended, true).temp_path;
        let known_held = left(&root, TOLD_HELD, Stage::Ended, true).temp_path;
        let holders = [writer(&held), writer(&known_held)];
        fs::write(output(&root), "the file before").unwrap();

        let exports = json!([
            {"run":runs,"renderedFrames":5},
            {"run":done,"renderedFrames":9,"finished":completed(DONE)},
        ]);
        let mut audio = Options {
            describe: audio_says(0, TransportState::Stopped, exports),
            ..Default::default()
        };
        if !audio_first {
            audio.unanswered = vec![ENGINE_DESCRIBE];
        }
        let (core, open) = before_the_records(audio, root);
        let mut client = Client::connect(&core.run, "shell", None).unwrap();
        if audio_first {
            while client.notice::<EngineStatusMethod>().state != EngineState::Running {}
            let expected = [
                (RUNS, TaskState::Running, ""),
                (DONE, TaskState::Completed, ""),
            ];
            tells(&mut client, &expected);
            assert!(Path::new(&broken).exists());
            drop(open);
        } else {
            drop(open);
            let running = |task| (task, TaskState::Running, "");
            let expected = [RUNS, DONE, BROKEN, GONE, HELD].map(running);
            tells(&mut client, &expected);
            let answers = |options: &mut Options| options.unanswered.clear();
            core.audio.set_options(answers).unwrap();
            core.audio.end_connection();
        }
        // A window hears of each end, also of the one that audio told while nobody was there.
        for (task, state, code) in [
            (DONE, TaskState::Completed, None),
            (BROKEN, TaskState::Failed, Some("EXPORT_INTERRUPTED")),
            (GONE, TaskState::Lost, Some("EXPORT_LOST")),
            (HELD, TaskState::Lost, Some("EXPORT_LOST")),
        ] {
            let of_it = |message: &Envelope| {
                matches!(message, Envelope::Notification { method, params }
                if method == TASK_UPDATED && params["task"]["taskId"] == task && params["task"]["state"] != "running")
            };
            let Envelope::Notification { params, .. } = client.find(of_it) else {
                unreachable!()
            };
            let update: TaskUpdated = decode(params);
            let error = update.task.error;
            let seen = error.as_ref().map(|error| error.code.as_str());
            assert_eq!((update.task.state, seen), (state, code), "{task}");
            if let Some(error) = error {
                let path = json!({"path":output(&core.root)});
                assert_eq!(json!(error.params), path);
            }
        }
        until(|| core.records() == [RUNS, GONE, HELD, TOLD_HELD]);
        assert!(!Path::new(&broken).exists() && !Path::new(&known).exists());
        assert!(Path::new(&held).exists() && Path::new(&known_held).exists());
        assert_eq!(state(&mut client, RUNS), Some(TaskState::Running));
        // The user has not to hear twice of the end of these.
        for told in [TOLD, TOLD_HELD] {
            assert_eq!(state(&mut client, told), None);
        }
        core.audio.notify::<ExportFinishedMethod>(&completed(RUNS));
        assert_eq!(client.terminal(RUNS).state, TaskState::Completed);
        let before = fs::read(output(&core.root)).unwrap();
        assert_eq!(before, b"the file before");

        // The next core looks once more for what this one could not remove, or did not find.
        let root = leave(core);
        assert_eq!(records_of(&root), [GONE, HELD, TOLD_HELD]);
        for task in [GONE, HELD, TOLD_HELD] {
            assert_eq!(stage_of(&root, task), "ended");
        }
        drop(holders);
        let core = Running::start(root, |_| {});
        let mut client = core.client();
        until(|| core.records().is_empty());
        assert!(!Path::new(&held).exists() && !Path::new(&known_held).exists());
        assert_eq!(tasks(&mut client), []);
        core.end();
    }
}

#[test]
fn the_next_core_knows_whose_cancel_audio_had_accepted() {
    for audio_first in [true, false] {
        let root = Root::new();
        let runs = left(&root, RUNS, Stage::Cancelled(By::Page), false);
        let ended = [(DONE, By::Page), (BROKEN, By::Core), (GONE, By::Quit)];
        let partials = ended.map(|(task, by)| {
            let run = left(&root, task, Stage::Cancelled(by), true);
            PathBuf::from(run.temp_path)
        });
        // Audio still tidies up.
        let exports = json!([{"run":runs,"renderedFrames":5}]);
        let mut audio = Options {
            describe: audio_says(0, TransportState::Stopped, exports),
            ..Default::default()
        };
        if !audio_first {
            audio.unanswered = vec![ENGINE_DESCRIBE];
        }
        // Core waits 10 s for the end of a cancel that audio has accepted. A busy machine needs longer for this test.
        let (core, open) = patient(HANG, audio, root);
        let mut client = Client::connect(&core.run, "shell", None).unwrap();
        let running = |task| (task, TaskState::Running, "");
        if audio_first {
            tells(&mut client, &[running(RUNS)]);
            drop(open);
        } else {
            drop(open);
            tells(&mut client, &[RUNS, DONE, BROKEN, GONE].map(running));
            let answers = |options: &mut Options| options.unanswered.clear();
            core.audio.set_options(answers).unwrap();
            core.audio.end_connection();
        }
        let expected = |runs| {
            [
                (RUNS, runs, ""),
                (DONE, TaskState::Cancelled, ""),
                (BROKEN, TaskState::Failed, IPC_TIMEOUT),
                (GONE, TaskState::Failed, "EXPORT_INTERRUPTED"),
            ]
        };
        tells(&mut client, &expected(TaskState::Running));
        until(|| core.records() == [RUNS]);
        assert!(!partials.iter().any(|partial| partial.exists()));
        core.audio.notify::<ExportFinishedMethod>(&cancelled(RUNS));
        tells(&mut client, &expected(TaskState::Cancelled));
        let root = leave(core);
        assert_eq!(records_of(&root), [""; 0]);
    }
}

#[test]
fn when_audio_stays_off_the_next_core_does_not_wait_for_it() {
    // The guardian says so before core can read the records, or after it.
    for records_first in [true, false] {
        let root = Root::new();
        let broken = left(&root, BROKEN, Stage::Open, true).temp_path;
        left(&root, GONE, Stage::Open, false);
        let audio = Options {
            unanswered: vec![ENGINE_DESCRIBE],
            ..Default::default()
        };
        let (mut core, open) = before_the_records(audio, root);
        core.audio.stop();
        let mut client = Client::connect(&core.run, "shell", None).unwrap();
        let stays_off = json!({"role":"audio","instance":"audio","lastLogLines":[],
            "error":{"code":"PROC_STAYS_OFF","params":{"component":"audio"},"englishDetail":"It stays off."}});
        let stays_off: ProcEnded = decode(stays_off);
        let says = |core: &Running| {
            let sender = core.guardian.connection.sender();
            sender
                .send_notification::<ProcEndedMethod>(&stays_off, SendWait::NoWait)
                .unwrap();
            until(|| !core.root.logged("proc.ended").is_empty());
        };
        if records_first {
            drop(open);
            let running = |task| (task, TaskState::Running, "");
            tells(&mut client, &[BROKEN, GONE].map(running));
            says(&core);
        } else {
            says(&core);
            drop(open);
        }
        let expected = [
            (BROKEN, TaskState::Failed, "EXPORT_INTERRUPTED"),
            (GONE, TaskState::Lost, "EXPORT_LOST"),
        ];
        tells(&mut client, &expected);
        assert!(!Path::new(&broken).exists());
        let root = leave(core);
        assert_eq!(records_of(&root), [GONE]);
    }
}

#[test]
fn a_second_program_without_the_lock_leaves_the_exports_of_the_first_one_alone() {
    let (core, mut client) = Running::with(&commands());
    let task = begin_a_long_one(&core, &mut client);
    // It has the same data root and an audio of its own.
    let same = Root(core.root.0.clone());
    let mut second = Running::start(same, |_| {});
    let mut window = Client::connect(&second.run, "shell", None).unwrap();
    until(|| !core.root.logged("core.noDocument").is_empty());
    second.heartbeats(2);
    assert_eq!(tasks(&mut window), []);
    assert_eq!(stage_of(&core.root, &task), "open");
    send_shutdown(&second.guardian.connection, IN_TIME);
    second.ended();
    assert_eq!(core.records(), [task.as_str()]);
    let cancel = cancel(&client, &task);
    assert!(is_accepted(&mut client, &cancel));
    assert_eq!(client.terminal(&task).state, TaskState::Cancelled);
    // The folder is that of the first one.
    std::mem::forget(std::mem::replace(&mut second.root, Root::new()));
    core.end();
}

/// Core has told the end of an export while its records were still on their way to it.
#[test]
fn a_record_that_was_read_before_the_end_takes_nothing_away_after_it() {
    let root = Root::new();
    let run = left(&root, HELD, Stage::Open, true);
    let holder = writer(&run.temp_path);
    let exports = json!([{"run":run,"renderedFrames":5}]);
    let audio = Options {
        describe: audio_says(0, TransportState::Stopped, exports),
        ..Default::default()
    };
    let (core, open_journal) = before_the_records(audio, root);
    let (stands, open) = core.export_gate(|calls| &mut calls.read);
    let mut client = Client::connect(&core.run, "shell", None).unwrap();
    tells(&mut client, &[(HELD, TaskState::Running, "")]);
    drop(open_journal);
    stands.recv_timeout(DEADLINE).unwrap();
    let forgets = |options: &mut Options| {
        options.describe = audio_says(0, TransportState::Stopped, json!([]));
    };
    core.audio.set_options(forgets).unwrap();
    core.audio.end_connection();
    tells(&mut client, &[(HELD, TaskState::Lost, "EXPORT_LOST")]);
    drop(open);
    let root = leave(core);
    // The partial file is still there, so the next core has to look again.
    assert_eq!(records_of(&root), [HELD]);
    assert_eq!(stage_of(&root, HELD), "ended");
    drop(holder);
}

#[test]
fn a_folder_that_never_answers_holds_up_nothing_but_the_end_of_its_export() {
    let root = Root::new();
    let partial = left(&root, BROKEN, Stage::Open, true).temp_path;
    let (core, open_journal) = before_the_records(Options::default(), root);
    let (stands, open) = core.export_gate(|calls| &mut calls.look);
    let mut client = core.client();
    drop(open_journal);
    stands.recv_timeout(DEADLINE).unwrap();
    for command in commands() {
        let id = send(&client, &command);
        client.result::<DocApplyMethod>(&id).unwrap();
    }
    core.heartbeats(2);
    assert_eq!(state(&mut client, BROKEN), Some(TaskState::Running));
    // The records of other exports do not wait for it.
    let export = core.export(&client);
    let task = client.result::<ExportStartMethod>(&export).unwrap();
    assert_eq!(client.terminal(&task.task_id).state, TaskState::Completed);

    let lost = || state(&mut client, BROKEN) == Some(TaskState::Lost);
    peers::wait_until(lost);
    until(|| core.records() == [BROKEN]);
    // It answers after all, and nobody has to hear of that.
    drop(open);
    until(|| core.records().is_empty());
    assert!(!Path::new(&partial).exists());
    assert_eq!(state(&mut client, BROKEN), Some(TaskState::Lost));
    core.end();
}

/// The windows go before core does, so what they could not hear is the matter of the next core.
#[test]
fn a_quit_ends_the_exports_and_the_next_core_tells_that_once() {
    for way in ["core first", "audio first", "no time"] {
        let (core, mut client) = Running::with(&commands());
        let task = begin_a_long_one(&core, &mut client);
        let interrupted = (task.as_str(), TaskState::Failed, "EXPORT_INTERRUPTED");
        let mut expected = interrupted.clone();
        let mut stage = json!({"cancelled":"quit"});
        let mut time = IN_TIME;
        match way {
            // The guardian tells both at the same time.
            "audio first" => {
                core.audio.notify::<ExportFinishedMethod>(&cancelled(&task));
                tells(&mut client, &[interrupted]);
            }
            "no time" => {
                let silent = |options: &mut Options| options.unanswered = vec![TASK_CANCEL];
                core.audio.set_options(silent).unwrap();
                time = 1;
                stage = json!("open");
                // The stand-in removes its partial file at the end.
                expected = (task.as_str(), TaskState::Lost, "EXPORT_LOST");
            }
            _ => {}
        }
        drop(client);
        let root = leave_in(core, time);
        assert_eq!(records_of(&root), [task.as_str()]);
        assert_eq!(stage_of(&root, &task), stage, "{way}");
        assert!(!output(&root).exists());

        let core = Running::start(root, |_| {});
        let mut client = core.client();
        tells(&mut client, &[expected]);
        let core = Running::start(leave(core), |_| {});
        let mut client = core.client();
        until(|| core.records().is_empty());
        assert_eq!(tasks(&mut client), []);
        core.end();
    }
}

#[test]
fn a_quit_waits_for_a_look_that_is_on_its_way_and_the_next_core_tells_what_it_found() {
    let root = Root::new();
    let partial = left(&root, BROKEN, Stage::Open, true).temp_path;
    let (mut core, open_journal) = before_the_records(Options::default(), root);
    let (stands, open) = core.export_gate(|calls| &mut calls.look);
    let client = core.client();
    drop(open_journal);
    stands.recv_timeout(DEADLINE).unwrap();
    drop(client);
    send_shutdown(&core.guardian.connection, IN_TIME);
    core.audio.stop();
    until(|| !core.root.logged("core.audioDown").is_empty());
    core.heartbeats(2);
    drop(open);
    core.ended();
    assert!(!Path::new(&partial).exists());
    let root = std::mem::replace(&mut core.root, Root::new());
    assert_eq!(stage_of(&root, BROKEN), json!({"cancelled":"quit"}));
    let core = Running::start(root, |_| {});
    let mut client = core.client();
    tells(
        &mut client,
        &[(BROKEN, TaskState::Failed, "EXPORT_INTERRUPTED")],
    );
    core.end();
}

/// Otherwise the next core would say that nobody knows what became of a finished export.
#[test]
fn a_record_that_somebody_holds_at_the_end_of_an_export_goes_before_core_does() {
    let (mut core, mut client) = Running::with(&commands());
    let task = begin_a_long_one(&core, &mut client);
    const SHARE_READ: u32 = 0x1;
    let mut options = fs::OpenOptions::new();
    let reader = options.read(true).share_mode(SHARE_READ);
    let holder = reader.open(record_of(&core.root, &task)).unwrap();
    core.audio.notify::<ExportFinishedMethod>(&completed(&task));
    assert_eq!(client.terminal(&task).state, TaskState::Completed);
    until(|| !core.root.logged("core.exportFile").is_empty());
    send_shutdown(&core.guardian.connection, IN_TIME);
    core.heartbeats(2);
    assert_eq!(core.records(), [task]);
    drop(holder);
    core.ended();
    assert_eq!(core.records(), [""; 0]);
    assert_eq!(core.root.logged("core.exportFile").len(), 1);
}
