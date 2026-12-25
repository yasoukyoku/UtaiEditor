// SPDX-License-Identifier: GPL-3.0-or-later
//! Controls with made-up lines for the cases in which the shell ends or is closed: each rule has a run that breaks it.
#![cfg(windows)]
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};
use utai_drill_kit::{
    Check, Status,
    app_case::Doing,
    interface::{
        Exported, Place, Seen, SeenClosed, SeenCoreOff, SeenOff, judge_closed, judge_core_off,
        judge_ended, judge_off,
    },
};
use utai_harness::logs::Line;

fn line(role: &str, pid: u32, event: &str, fields: Value) -> Line {
    let value = json!({"t": "2026-01-02T03:04:05.000+00:00", "role": role, "pid": pid, "evt": event, "f": fields});
    Line {
        file: format!("{role}.jsonl"),
        number: 1,
        value,
    }
}
fn guardian(event: &str, instance: &str) -> Line {
    line("guardian", 1, event, json!({"instance": instance}))
}
/// The codes that did not pass, with their status.
fn not_passed(checks: &[Check]) -> Vec<(&'static str, Status)> {
    let others = checks.iter().filter(|check| check.status != Status::Pass);
    others.map(|check| (check.code, check.status)).collect()
}
fn place(left: i32) -> Place {
    Place {
        handle: "1".into(),
        rect: [left, 0, left + 800, 600],
    }
}

/// A run in which the shell ended once.
struct Run {
    doing: Doing,
    seen: Seen,
    lines: Vec<Line>,
}
impl Run {
    fn good(doing: Doing) -> Self {
        let places = BTreeMap::from([("main".to_owned(), place(0)), ("w2".into(), place(100))]);
        let seen = Seen {
            active: Some(true),
            active_after: Some(false),
            places_after: Some(places.clone()),
            places,
            report: Some(true),
            report_went: Some(true),
            progress: Some((48_000 * 5, 5_200)),
            recording: Some(Ok(48_000 * 9)),
            export: Some(Exported::Whole),
            report_for_renderer: Some(false),
        };
        let mut lines = vec![
            guardian("proc.started", "core"),
            guardian("proc.started", "audio"),
            guardian("proc.started", "shell"),
            guardian("shell.toTheFront", "shell"),
            guardian("proc.ended", "shell"),
            guardian("proc.restarting", "shell"),
            guardian("proc.started", "shell"),
            line(
                "guardian",
                1,
                "session.reported",
                json!({"instance": "shell", "method": "shell.rendererGone"}),
            ),
            line("audio", 3, "stream.open", json!({})),
            line("shell", 4, "clock.connected", json!({})),
            line("shell", 5, "clock.connected", json!({})),
        ];
        let mut ended = line("audio", 3, "export.ended", json!({}));
        ended.value["t"] = json!("2026-01-02T03:04:06.000+00:00");
        lines.push(ended);
        Self { doing, seen, lines }
    }
    fn playing() -> Self {
        Self::good(Doing::Playing)
    }
    fn exporting() -> Self {
        Self::good(Doing::Exporting)
    }
    fn seen(mut self, change: impl FnOnce(&mut Seen)) -> Self {
        change(&mut self.seen);
        self
    }
    fn with(mut self, line: Line) -> Self {
        self.lines.push(line);
        self
    }
    fn without(mut self, event: &str) -> Self {
        let is_it = |line: &Line| line.value["evt"] == event;
        self.lines
            .remove(self.lines.iter().rposition(is_it).unwrap());
        self
    }
    fn judged(&self) -> Vec<(&'static str, Status)> {
        not_passed(&judge_ended(self.doing, &self.seen, &self.lines))
    }
}

#[test]
fn a_shell_that_ends_once_has_a_control_for_each_rule() {
    use Status::{CouldNotJudge, Finding};
    assert_eq!(Run::playing().judged(), []);
    assert_eq!(Run::exporting().judged(), []);
    let moved = |by: i32| {
        Run::playing().seen(|seen| {
            let after = seen.places_after.as_mut().unwrap();
            after.insert("w2".into(), place(100 + by));
        })
    };
    // Electron gives a place that can be a pixel off.
    assert_eq!(moved(1).judged(), []);
    for (code, status, run) in [
        (
            "INTERFACE_STARTS",
            Finding,
            Run::playing().with(guardian("proc.started", "audio")),
        ),
        (
            "INTERFACE_STARTS",
            Finding,
            Run::playing().with(guardian("proc.restarting", "shell")),
        ),
        (
            "INTERFACE_REPORT",
            Finding,
            Run::playing().seen(|seen| seen.report = Some(false)),
        ),
        (
            "INTERFACE_REPORT_WENT",
            Finding,
            Run::playing().seen(|seen| seen.report_went = Some(false)),
        ),
        ("INTERFACE_WINDOWS", Finding, moved(2)),
        (
            "INTERFACE_WINDOWS",
            Finding,
            Run::playing().seen(|seen| {
                seen.places_after.as_mut().unwrap().remove("w2");
            }),
        ),
        (
            "INTERFACE_WINDOWS",
            CouldNotJudge,
            Run::playing().seen(|seen| seen.places_after = None),
        ),
        (
            "INTERFACE_KEYBOARD",
            Finding,
            Run::playing().seen(|seen| seen.active = Some(false)),
        ),
        (
            "INTERFACE_KEYBOARD",
            Finding,
            Run::playing().seen(|seen| seen.active_after = Some(true)),
        ),
        (
            "INTERFACE_KEYBOARD",
            Finding,
            Run::playing().with(guardian("shell.toTheFront", "shell")),
        ),
        (
            "INTERFACE_KEYBOARD",
            CouldNotJudge,
            Run::playing().seen(|seen| seen.active_after = None),
        ),
        (
            "INTERFACE_CLOCK",
            Finding,
            Run::playing().without("clock.connected"),
        ),
        (
            "INTERFACE_STREAM",
            Finding,
            Run::playing().with(line("audio", 3, "stream.open", json!({}))),
        ),
        (
            "INTERFACE_SOUND",
            Finding,
            Run::playing().seen(|seen| seen.progress = Some((48_000 * 5, 5_600))),
        ),
        (
            "INTERFACE_RECORDING",
            Finding,
            Run::playing().seen(|seen| seen.recording = Some(Err("a gap".into()))),
        ),
        (
            "INTERFACE_RENDERER",
            Finding,
            Run::playing().without("session.reported"),
        ),
        (
            "INTERFACE_RENDERER",
            Finding,
            Run::playing().seen(|seen| seen.report_for_renderer = Some(true)),
        ),
        (
            "INTERFACE_EXPORT",
            Finding,
            Run::exporting().seen(|seen| seen.export = Some(Exported::NotThere)),
        ),
        (
            "INTERFACE_EXPORT",
            Finding,
            Run::exporting().seen(|seen| seen.export = Some(Exported::Wrong("short".into()))),
        ),
    ] {
        assert_eq!(run.judged(), [(code, status)]);
    }
    // An export that was over before the shell ended says nothing.
    let mut early = Run::exporting();
    early.lines.last_mut().unwrap().value["t"] = json!("2026-01-02T03:04:04.000+00:00");
    assert_eq!(early.judged(), [("INTERFACE_EXPORT", CouldNotJudge)]);
}

#[test]
fn a_shell_that_goes_on_ending_has_a_control_for_each_rule() {
    use Status::{CouldNotJudge, Finding};
    let good = || SeenOff {
        starts: vec![4, 8],
        report_went: Some(true),
        exit: Some((0, Duration::from_millis(300))),
    };
    let shown = |state: &str| line("report", 6, "report.shown", json!({"state": state}));
    let pressed = |button: &str| line("report", 6, "report.pressed", json!({"button": button}));
    let lines = [
        shown("away"),
        shown("keeps-closing"),
        pressed("tryAgain"),
        shown("keeps-closing"),
        pressed("exit"),
    ];
    assert_eq!(not_passed(&judge_off(&good(), &lines)), []);
    // Without the second state the report never came to its lasting form again, and without the last press Exit did nothing.
    assert_eq!(
        not_passed(&judge_off(&good(), &lines[..3])),
        [("OFF_SHOWN", Finding), ("OFF_PRESSED", Finding)]
    );
    let judged = |change: fn(&mut SeenOff)| {
        let mut seen = good();
        change(&mut seen);
        not_passed(&judge_off(&seen, &lines))
    };
    assert_eq!(
        judged(|seen| seen.starts = vec![5, 9]),
        [("OFF_STARTS", Finding)]
    );
    assert_eq!(
        judged(|seen| seen.report_went = Some(false)),
        [("OFF_AGAIN", Finding)]
    );
    assert_eq!(
        judged(|seen| seen.exit = Some((1, Duration::ZERO))),
        [("OFF_EXIT", Finding)]
    );
    assert_eq!(
        judged(|seen| seen.exit = None),
        [("OFF_EXIT", CouldNotJudge)]
    );
}

#[test]
fn a_core_that_stays_off_has_a_control_for_each_rule() {
    use Status::{CouldNotJudge, Finding};
    let away = "away: PROC_STAYS_OFF: The child ended other than cleanly and is not started again.";
    let good = || SeenCoreOff {
        link: Some(away.into()),
        play: Some(away.replace("away: ", "")),
        next_link: Some(away.into()),
    };
    let lines = ["core", "audio", "shell", "shell"].map(|name| guardian("proc.started", name));
    let judged = |change: fn(&mut SeenCoreOff)| {
        let mut seen = good();
        change(&mut seen);
        not_passed(&judge_core_off(&seen, &lines))
    };
    assert_eq!(judged(|_| {}), []);
    // What the shell sees without the guardian: a link that has broken, and one that has not come yet.
    assert_eq!(
        judged(|seen| seen.link = Some("away: IPC_PEER_GONE: peer closed".into())),
        [("CORE_OFF_TOLD", Finding)]
    );
    assert_eq!(
        judged(|seen| seen.play = Some("IPC_PEER_GONE: core is away".into())),
        [("CORE_OFF_REFUSED", Finding)]
    );
    assert_eq!(
        judged(|seen| seen.next_link = Some("starting: IPC_CONNECTION_FAILED: no pipe".into())),
        [("CORE_OFF_NEXT", Finding)]
    );
    assert_eq!(
        judged(|seen| seen.next_link = None),
        [("CORE_OFF_NEXT", CouldNotJudge)]
    );
    let twice = [&lines[..], &lines[..1]].concat();
    assert_eq!(
        not_passed(&judge_core_off(&good(), &twice)),
        [("CORE_OFF_STARTS", Finding)]
    );
}

#[test]
fn a_closed_window_has_a_control_for_each_rule() {
    use Status::{CouldNotJudge, Finding};
    let shell = |event: &str| line("shell", 2, event, json!({}));
    let started = guardian("proc.started", "shell");
    let lines = [
        started.clone(),
        shell("core.closed"),
        shell("window.closed"),
    ];
    let judged = |doing, code, export| {
        let seen = SeenClosed {
            exit: Some((code, Duration::from_secs(1))),
            export,
        };
        not_passed(&judge_closed(doing, &seen, &lines))
    };
    assert_eq!(judged(Doing::Playing, 0, None), []);
    assert_eq!(judged(Doing::Playing, 1, None), [("CLOSE_ENDED", Finding)]);
    let export = |export| judged(Doing::Exporting, 0, Some(export));
    assert_eq!(export(Exported::NotThere), []);
    assert_eq!(
        export(Exported::Wrong("short".into())),
        [("CLOSE_FILE", Finding)]
    );
    assert_eq!(export(Exported::Whole), [("CLOSE_FILE", CouldNotJudge)]);
    // The next shell of a closed one would be a window that nobody asked for.
    let twice = [&lines[..], &lines[..]].concat();
    let seen = SeenClosed {
        exit: Some((0, Duration::from_secs(1))),
        export: None,
    };
    assert_eq!(
        not_passed(&judge_closed(Doing::Playing, &seen, &twice)),
        [("CLOSE_ENDED", Finding)]
    );
    let of_shell = |events: &[&str]| {
        let mut lines = vec![started.clone()];
        lines.extend(events.iter().map(|event| shell(event)));
        not_passed(&judge_closed(Doing::Playing, &seen, &lines))
    };
    assert_eq!(
        of_shell(&["window.closed", "core.closed"]),
        [("CLOSE_GOODBYE", Finding)]
    );
    assert_eq!(of_shell(&["window.closed"]), [("CLOSE_GOODBYE", Finding)]);
    // The guardian ended the shell before its window went.
    assert_eq!(of_shell(&["core.closed"]), []);
}
