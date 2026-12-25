// SPDX-License-Identifier: GPL-3.0-or-later
//! What the task of an export tells of the audio process that ended with it.
use super::{
    alone::{AUDIO_PID, Alone},
    audio::asked_for,
    *,
};
use crate::exports::tests::run_to;
use std::path::Path;

const RUNS: &str = "11111111-0000-4000-8000-000000000001";
const CANCELLED: &str = "22222222-0000-4000-8000-000000000002";
const RECORDS: &str = "33333333-0000-4000-8000-000000000003";

/// The words of the guardian about the end of this process, but for the lines.
fn crash(pid: u32) -> Value {
    json!({"role":"audio","pid":pid,"exitCode":"0xC0000005","exitCodeName":"STATUS_ACCESS_VIOLATION",
        "endClass":"nativeCrash","noDumpReason":"interrupted"})
}
fn with(mut words: Value, name: &str, value: Value) -> Value {
    words[name] = value;
    words
}

#[test]
fn an_export_that_ends_with_its_audio_process_tells_how_that_ended() {
    let own = std::process::id();
    for (partial, prints) in [("there", true), ("gone", false), ("held", false)] {
        let (mut core, mut client) = Running::with(&[set_format(), add_track(), add_clip(CLIP, 1)]);
        let slow = |options: &mut Options| {
            options.export_steps = 1000;
            options.export_interval = Duration::from_secs(1);
        };
        core.audio.set_options(slow).unwrap();
        let export = core.export(&client);
        let task = client.result::<ExportStartMethod>(&export, 5).unwrap();
        let run = asked_for(&core);
        assert_eq!(run.task_id, task.task_id);

        // The process that comes after it writes into the next file.
        let logs = core.root.0.join("logs");
        let log = Logger::new(&logs, "audio", "audio", core.run.as_str()).unwrap();
        for n in 0..25 {
            write_log(&log, Level::Info, "test.line", json!({"n":n}), None);
        }
        let events = fs::read_to_string(log.current_path().unwrap()).unwrap();
        let events: Vec<_> = events.lines().skip(5).collect();
        assert_eq!(events.len(), 20);
        let next = json!({"evt":"test.line","pid":own + 1,"f":{}}).to_string();
        let name = format!("audio.{}.1.jsonl", &core.run.as_str()[..8]);
        fs::write(logs.join(name), next + "\n").unwrap();

        core.audio.stop();
        // The stand-in tidies up, and a process that dies does not.
        let mut holder = None;
        if partial != "gone" {
            fs::write(&run.temp_path, "a part").unwrap();
        }
        if partial == "held" {
            let file = fs::OpenOptions::new().append(true).open(&run.temp_path);
            holder = Some(file.unwrap());
        }
        let printed = ["2026-01-01T00:00:00.000+00:00 err The last word."];
        let printed = if prints { &printed[..] } else { &[] };
        let words = with(crash(own), "lastLogLines", json!(printed));
        let words = with(words, "instance", json!("audio"));
        let sender = core.guardian.connection.sender();
        sender
            .send_notification::<ProcEndedMethod>(&decode(words), SendWait::NoWait)
            .unwrap();

        let ended = client.terminal(&run.task_id);
        let (state, code) = match partial {
            "there" => (TaskState::Failed, "EXPORT_INTERRUPTED"),
            _ => (TaskState::Lost, "EXPORT_LOST"),
        };
        let error = ended.error.as_ref().unwrap();
        assert_eq!((&ended.state, error.code.as_str()), (&state, code));
        let lines = if prints {
            json!(printed)
        } else {
            json!(events)
        };
        let expected = with(crash(own), "lastLogLines", lines);
        assert_eq!(json!(ended.diagnostic), expected, "{partial}");
        assert_eq!(Path::new(&run.temp_path).exists(), partial == "held");
        // A window that comes later reads the same, and the next audio is not asked for the export again.
        core.audio = utai_stand_in_audio::start(core.run.clone(), Options::default()).unwrap();
        let mut later = core.client();
        let tasks = later.call::<TaskListMethod>(&Empty {}).unwrap().tasks;
        assert_eq!(tasks, [ended]);
        core.asks(&["describe", "load 3"]);
        drop((holder, log));
        core.end();
    }
}

/// Core has an export in this state.
fn has_export(alone: &mut Alone, root: &Root, task: &str, state: exports::State) {
    let run = run_to(root.0.join(task).to_str().unwrap(), task);
    let known = ExportState {
        run: run.clone(),
        rendered_frames: 0,
        finished: None,
    };
    alone.core.jobs.adopt(exports::task(known), 0).unwrap();
    let export = Exporting::new(run, state);
    alone.core.exports.insert(task.into(), export);
}

#[test]
fn an_end_of_nobody_does_not_tell_of_the_process_before() {
    let root = Root::new();
    let mut alone = Alone::new(&[set_format()]);
    alone.links(TransportState::Stopped, 0, 1);
    assert_eq!(alone.asked_for(), ["load 1"]);
    alone.audio_ended(crash(AUDIO_PID));
    alone.link_ends();
    alone.links(TransportState::Stopped, 0, 2);
    has_export(&mut alone, &root, RUNS, exports::State::Running);
    // It names no process, so nobody can say how the one with the link ended.
    let error = json!({"code":"PROC_STAYS_OFF","params":{"component":"audio"},"englishDetail":""});
    alone.guardian_says::<ProcEndedMethod>(
        json!({"role":"audio","instance":"audio","lastLogLines":[],"error":error}),
    );
    alone.link_ends();
    let export = &alone.core.exports[RUNS];
    assert!(export.state != exports::State::Running);
    assert!(export.ended.is_none());
}

#[test]
fn only_an_export_that_ends_for_the_end_of_its_process_tells_of_it() {
    let root = Root::new();
    for guardian_first in [true, false] {
        let mut alone = Alone::new(&[set_format()]);
        alone.links(TransportState::Stopped, 0, 1);
        for (task, state) in [
            (RUNS, exports::State::Running),
            (CANCELLED, exports::State::Cancelled(By::Core)),
            (RECORDS, exports::State::Recording),
        ] {
            has_export(&mut alone, &root, task, state);
        }
        let mut words = crash(AUDIO_PID);
        // The guardian could not read how it ended.
        for name in ["exitCode", "exitCodeName", "endClass"] {
            words.as_object_mut().unwrap().remove(name);
        }
        if guardian_first {
            alone.audio_ended(words.clone());
            alone.link_ends();
        } else {
            alone.link_ends();
            alone.audio_ended(words.clone());
        }

        // The cancel is why this one has no file.
        let cancelled = alone.core.jobs.get(CANCELLED).unwrap();
        assert_eq!(cancelled.state, TaskState::Failed);
        assert_eq!(cancelled.diagnostic, None);
        // Audio never had this one. It goes to the next process.
        assert!(alone.core.exports[RECORDS].ended.is_none());

        // The folder of the partial file does not answer. The log does.
        let is_line = |input: &Input| matches!(input, Input::LastEvents(..));
        let inputs = [(); 3].map(|()| alone.next_input());
        let inputs: Vec<_> = inputs.into_iter().filter(is_line).collect();
        let [Input::LastEvents(task, events)] = &inputs[..] else {
            panic!("{}", inputs.len());
        };
        assert_eq!((task.as_str(), events), (RUNS, &vec![]));
        alone.core.last_events(RUNS, vec!["a line".into()]);
        // The guardian says once more how it ended when it cannot start the next one.
        alone.audio_ended(words.clone());
        let limit = Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS);
        alone.core.exports.get_mut(RUNS).unwrap().since -= limit;
        alone.pass(Duration::ZERO);
        let lost = alone.core.jobs.get(RUNS).unwrap();
        assert_eq!(lost.state, TaskState::Lost);
        let expected = with(words, "lastLogLines", json!(["a line"]));
        assert_eq!(json!(lost.diagnostic), expected);
    }
}
