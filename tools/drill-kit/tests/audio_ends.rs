// SPDX-License-Identifier: GPL-3.0-or-later
//! Controls with made-up lines for the cases in which audio ends: each rule has a run that breaks it.
#![cfg(windows)]
use serde_json::{Value, json};
use utai_drill_kit::{
    Check,
    Status::{self, CouldNotJudge, Finding},
    app_case::Doing,
    audio_ends::{Seen, SeenOff, judge_ended, judge_loads, judge_off},
    readings,
};
use utai_harness::logs::Line;
use utai_protocol::types::Task;

fn line(role: &str, event: &str, fields: Value) -> Line {
    let value =
        json!({"t": "2026-01-02T03:04:05.000+00:00", "role": role, "evt": event, "f": fields});
    Line {
        file: format!("{role}.jsonl"),
        number: 1,
        value,
    }
}
fn guardian(event: &str, instance: &str, pid: u32) -> Line {
    line("guardian", event, json!({"instance": instance, "pid": pid}))
}
/// The lines of a run in which audio was started this many times, and ended before each further start.
fn starts(count: u32) -> Vec<Line> {
    let mut lines = vec![
        guardian("proc.started", "core", 1),
        guardian("proc.started", "audio", 11),
        guardian("proc.started", "shell", 3),
    ];
    for number in 1..count {
        lines.push(guardian("proc.ended", "audio", 10 + number));
        lines.push(guardian("proc.started", "audio", 11 + number));
    }
    lines
}
/// The codes that did not pass, with their status.
fn not_passed(checks: &[Check]) -> Vec<(&'static str, Status)> {
    let others = checks.iter().filter(|check| check.status != Status::Pass);
    others.map(|check| (check.code, check.status)).collect()
}
const HEARD: &str = "2026-01-02T03:04:05.020Z restarting, 2026-01-02T03:04:05.300Z running";

/// The task of an export that ended with the process 11.
fn task() -> Task {
    let error =
        json!({"code": "EXPORT_INTERRUPTED", "params": {"path": "x"}, "englishDetail": "x"});
    serde_json::from_value(json!({
        "taskId": "a", "kind": "export", "state": "failed", "startedAt": "2026-01-02T03:04:00.000Z",
        "progress": {"done": 1, "total": 2, "unit": "frames"}, "error": error,
        "diagnostic": {"role": "audio", "pid": 11, "lastLogLines": []},
    }))
    .unwrap()
}

/// A run in which audio ended once.
struct Run {
    doing: Doing,
    seen: Seen,
    lines: Vec<Line>,
}
impl Run {
    fn good(doing: Doing) -> Self {
        let seen = Seen {
            heard: Some(readings::heard(HEARD).unwrap()),
            drawn: vec![],
            same_page: Some(true),
            transport: Some("paused at frame 1000".into()),
            recorded: Some(1000),
            quiet: Some(true),
            again: Some(Ok(48_000)),
            task: Some(task()),
            failure: Some("EXPORT_INTERRUPTED: x".into()),
            left: Some(false),
            exported: Some(Ok(())),
        };
        let lines = starts(2);
        Self { doing, seen, lines }
    }
    fn playing(change: impl FnOnce(&mut Seen)) -> Self {
        let mut run = Self::good(Doing::Playing);
        change(&mut run.seen);
        run
    }
    fn exporting(change: impl FnOnce(&mut Seen)) -> Self {
        let mut run = Self::good(Doing::Exporting);
        change(&mut run.seen);
        run
    }
    fn lines(change: impl FnOnce(&mut Vec<Line>)) -> Self {
        let mut run = Self::good(Doing::Playing);
        change(&mut run.lines);
        run
    }
    fn judged(&self) -> Vec<(&'static str, Status)> {
        not_passed(&judge_ended(self.doing, &self.seen, &self.lines))
    }
}

#[test]
fn an_end_of_audio_has_a_control_for_each_rule() {
    let heard = |text: &str| Some(readings::heard(text).unwrap());
    assert_eq!(Run::good(Doing::Playing).judged(), []);
    assert_eq!(Run::good(Doing::Exporting).judged(), []);
    let first_running = "2026-01-02T03:04:01.000Z running, ";
    let run = Run::playing(|seen| seen.heard = heard(&format!("{first_running}{HEARD}")));
    assert_eq!(run.judged(), []);
    // The recording can be a block behind.
    let run = Run::playing(|seen| seen.recorded = Some(488));
    assert_eq!(run.judged(), []);
    for (code, status, run) in [
        (
            "AUDIO_STARTS",
            Finding,
            Run::lines(|lines| *lines = starts(3)),
        ),
        (
            "AUDIO_STARTS",
            Finding,
            Run::lines(|lines| lines.push(guardian("proc.started", "core", 4))),
        ),
        // The next process is there before the end of the one before it.
        (
            "AUDIO_ONE_AT_A_TIME",
            Finding,
            Run::lines(|lines| lines.swap(3, 4)),
        ),
        (
            "AUDIO_SAME_PAGE",
            Finding,
            Run::playing(|seen| seen.same_page = Some(false)),
        ),
        (
            "AUDIO_SAME_PAGE",
            Finding,
            Run::lines(|lines| lines.push(line("shell", "page.replaced", json!({})))),
        ),
        (
            "AUDIO_SAME_PAGE",
            Finding,
            Run::lines(|lines| lines.push(line("shell", "shell.rendererGone", json!({})))),
        ),
        (
            "AUDIO_SAME_PAGE",
            CouldNotJudge,
            Run::playing(|seen| seen.same_page = None),
        ),
        // The page never heard that anything had happened.
        (
            "AUDIO_TOLD",
            Finding,
            Run::playing(|seen| seen.heard = heard("2026-01-02T03:04:05.300Z running")),
        ),
        (
            "AUDIO_TOLD",
            Finding,
            Run::playing(|seen| {
                seen.heard = heard(&HEARD.replace(" running", " down"));
            }),
        ),
        (
            "AUDIO_TOLD",
            CouldNotJudge,
            Run::playing(|seen| seen.heard = None),
        ),
        (
            "AUDIO_PLACE",
            Finding,
            Run::playing(|seen| seen.transport = Some("playing at frame 1000".into())),
        ),
        (
            "AUDIO_PLACE",
            Finding,
            Run::playing(|seen| seen.transport = Some("paused at frame 0".into())),
        ),
        (
            "AUDIO_PLACE",
            Finding,
            Run::playing(|seen| seen.recorded = Some(487)),
        ),
        (
            "AUDIO_PLACE",
            CouldNotJudge,
            Run::playing(|seen| seen.recorded = None),
        ),
        (
            "AUDIO_QUIET",
            Finding,
            Run::playing(|seen| seen.quiet = Some(false)),
        ),
        (
            "AUDIO_PLAYS_ON",
            Finding,
            Run::playing(|seen| seen.again = Some(Err("another frame".into()))),
        ),
        (
            "AUDIO_EXPORT_TOLD",
            Finding,
            Run::exporting(|seen| seen.task.as_mut().unwrap().diagnostic = None),
        ),
        // The diagnosis of another process.
        (
            "AUDIO_EXPORT_TOLD",
            Finding,
            Run::exporting(|seen| {
                let task = seen.task.as_mut().unwrap();
                task.diagnostic.as_mut().unwrap().pid = 12;
            }),
        ),
        (
            "AUDIO_EXPORT_TOLD",
            Finding,
            Run::exporting(|seen| seen.task.as_mut().unwrap().error = None),
        ),
        (
            "AUDIO_EXPORT_TOLD",
            CouldNotJudge,
            Run::exporting(|seen| seen.task = None),
        ),
        (
            "AUDIO_EXPORT_SHOWN",
            Finding,
            Run::exporting(|seen| seen.failure = Some("none".into())),
        ),
        (
            "AUDIO_EXPORT_LEFT",
            Finding,
            Run::exporting(|seen| seen.left = Some(true)),
        ),
        (
            "AUDIO_EXPORTS_AGAIN",
            Finding,
            Run::exporting(|seen| seen.exported = Some(Err("shorter".into()))),
        ),
    ] {
        assert_eq!(run.judged(), [(code, status)]);
    }
    // The times since the end are recorded with the check, and nobody judges them.
    let run = Run::good(Doing::Playing);
    let checks = judge_ended(run.doing, &run.seen, &run.lines);
    let told = checks.iter().find(|check| check.code == "AUDIO_TOLD");
    let numbers = json!({"heardMs": [["restarting", 20], ["running", 300]], "drawnMs": []});
    assert_eq!(told.unwrap().numbers, numbers);
}

/// What the page shows of this reason, with the state of audio before it.
fn off(state: &str, reason: &str) -> SeenOff {
    SeenOff {
        engine: Some(format!("{state}: {reason}: x")),
        play: Some(format!("{reason}: x")),
        edited: Some(true),
        loaded: Some(1),
        again: Some("running".into()),
        same_page: Some(true),
    }
}
/// The lines of a run in which audio stayed off after four starts and the user asked for the sound after so many.
fn asked_after(starts_before: usize, starts_of_audio: u32) -> Vec<Line> {
    let mut lines = starts(starts_of_audio);
    let started = |line: &&Line| {
        line.value["evt"] == "proc.started" && line.value["f"]["instance"] == "audio"
    };
    let last = lines.iter().filter(started).nth(starts_before - 1);
    let pid = last.unwrap().value["f"]["pid"].clone();
    let at = lines
        .iter()
        .position(|line| line.value["evt"] == "proc.ended" && line.value["f"]["pid"] == pid);
    lines.insert(at.unwrap() + 1, guardian("proc.startAgain", "audio", 0));
    lines
}

#[test]
fn audio_that_stays_off_has_a_control_for_each_rule() {
    let good = || off("down", "PROC_RESTART_BUDGET_SPENT");
    let judged = |seen: &SeenOff, lines: &[Line]| not_passed(&judge_off(seen, lines));
    let lines = || asked_after(4, 5);
    let again = ("AUDIO_STARTS_AGAIN", Finding);
    assert_eq!(judged(&good(), &lines()), []);
    // Audio came back once more by itself, before the press or after it.
    let one_more = [("AUDIO_STARTS", Finding), again];
    assert_eq!(judged(&good(), &asked_after(5, 6)), one_more);
    assert_eq!(judged(&good(), &asked_after(4, 6)), one_more);
    // The guardian gave it up too early, or started it without having been asked.
    assert_eq!(judged(&good(), &asked_after(3, 5)), [again]);
    assert_eq!(judged(&good(), &starts(5)), [again]);
    let gone = off("down", "IPC_PEER_GONE");
    let both = [("AUDIO_REASON", Finding), ("AUDIO_REFUSED", Finding)];
    assert_eq!(judged(&gone, &lines()), both);
    // It names the reason, but says that audio runs.
    let runs = off("running", "PROC_RESTART_BUDGET_SPENT");
    assert_eq!(judged(&runs, &lines()), [("AUDIO_REASON", Finding)]);
    let mut seen = good();
    seen.edited = Some(false);
    assert_eq!(judged(&seen, &lines()), [("AUDIO_EDITS", Finding)]);
    let nothing = SeenOff::default();
    let open = [
        "AUDIO_SAME_PAGE",
        "AUDIO_REASON",
        "AUDIO_REFUSED",
        "AUDIO_EDITS",
        "AUDIO_STARTS_AGAIN",
    ];
    let open = open.map(|code| (code, CouldNotJudge));
    assert_eq!(judged(&nothing, &lines()), open);
}

#[test]
fn a_project_that_ends_audio_has_a_control_for_each_rule() {
    let good = off("running", "AUDIO_LOAD_ENDED");
    let judged = |seen: &SeenOff, starts_of_audio: u32, more: &[&str]| {
        let mut lines = starts(starts_of_audio);
        lines.push(line("audio", "audio.loaded", json!({})));
        lines.extend(more.iter().map(|event| {
            let role = event.split('.').next().unwrap();
            let role = if role == "proc" { "guardian" } else { role };
            line(role, event, json!({"instance": "audio"}))
        }));
        not_passed(&judge_loads(seen, &lines))
    };
    let loaded = "audio.loaded";
    let again = [("AUDIO_STARTS_AGAIN", Finding)];
    assert_eq!(judged(&good, 3, &[loaded]), []);
    // Core sent the project again by itself, and so audio ended again.
    assert_eq!(judged(&good, 4, &[loaded]), [("AUDIO_STARTS", Finding)]);
    let mut sent = good.clone();
    sent.loaded = Some(2);
    let kept_back = [("AUDIO_KEPT_BACK", Finding)];
    assert_eq!(judged(&sent, 3, &[loaded]), kept_back);
    // The press brought no project, or asked for another audio.
    assert_eq!(judged(&good, 3, &[]), again);
    assert_eq!(judged(&good, 3, &[loaded, "proc.startAgain"]), again);
    let off = off("down", "PROC_RESTART_BUDGET_SPENT");
    let both = [("AUDIO_REASON", Finding), ("AUDIO_REFUSED", Finding)];
    assert_eq!(judged(&off, 3, &[loaded]), both);
    // Audio was not ended within its load, so this run shows nothing.
    let unknown = [("AUDIO_REASON", CouldNotJudge)];
    assert_eq!(judged(&good, 3, &["audio.loadRefused"]), unknown);
}
