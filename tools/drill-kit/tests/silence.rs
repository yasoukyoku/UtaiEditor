// SPDX-License-Identifier: GPL-3.0-or-later
//! What the silence case makes of the page's reading, the shell's log and the looks at the sessions.
#![cfg(windows)]
use serde_json::json;
use std::{fs, path::PathBuf, time::Duration};
use utai_drill_kit::{
    Error, Status, app_judge,
    application::ShellDescription,
    processes::{Identity, Process},
    sessions::{Seen, Session},
    shell_layout::{Layout, ShellKind},
    silence::{self, Evidence, Stage},
    sound::{Packet, QUIET, Recording},
    stacked,
};
use utai_harness::{Deadline, logs::Line, plan::Stdout};

fn good() -> Evidence {
    Evidence {
        tone: Some("running".into()),
        peak: Some("0.0100".into()),
        before: Some(0),
        after: Some(1),
        sessions: Some(Ok(seen([Ok(vec![])]))),
        loopback: None,
    }
}
/// What the control sees when each witness notices the tone.
fn noticed() -> Evidence {
    Evidence {
        sessions: Some(Ok(own_session(true))),
        loopback: Some(Ok(0.01)),
        ..good()
    }
}
/// A look that found a session of the shell.
fn own_session(active: bool) -> Seen {
    let shell = Identity {
        pid: 10,
        start: 100,
    };
    let own = Session {
        pid: shell.pid,
        active,
    };
    let list = vec![Process {
        pid: shell.pid,
        parent: 1,
        start: Ok(shell.start),
        name: "made-up.exe".into(),
        image: Ok("made-up.exe".into()),
    }];
    let mut owned = Seen::default();
    owned.add(shell, Ok(vec![own]), || Ok(list));
    assert_eq!(owned.owners.len(), 1);
    owned
}
/// The looks at a machine that lists no process.
fn seen<const N: usize>(looks: [Result<Vec<Session>, Error>; N]) -> Seen {
    let shell = Identity {
        pid: 10,
        start: 100,
    };
    let mut seen = Seen::default();
    for look in looks {
        seen.add(shell, look, || Ok(vec![]));
    }
    seen
}
/// The exit code of the case, and the codes and results of its checks.
fn judged(evidence: &Evidence) -> (u8, Vec<(&'static str, Status)>) {
    judged_as(evidence, false)
}
fn judged_as(evidence: &Evidence, unmuted: bool) -> (u8, Vec<(&'static str, Status)>) {
    let checks = silence::judge(evidence, unmuted);
    let results = checks.iter().map(|check| (check.code, check.status));
    (stacked::round_exit(&checks), results.collect())
}

#[test]
fn a_reported_tone_passes_unless_the_shell_has_an_active_session() {
    let codes = ["SILENCE_TONE", "SILENCE_REPORT", "SILENCE_MUTE"];
    let passed = codes.map(|code| (code, Status::Pass)).to_vec();
    assert_eq!(judged(&good()), (0, passed.clone()));
    let with_session = |active| {
        judged(&Evidence {
            sessions: Some(Ok(own_session(active))),
            ..good()
        })
    };
    // Nobody hears a session in which no stream runs.
    assert_eq!(with_session(false), (0, passed.clone()));
    let mut heard = passed;
    heard[2].1 = Status::Finding;
    assert_eq!(with_session(true), (1, heard));
}

#[test]
fn the_control_passes_only_if_each_witness_noticed_the_tone() {
    let codes = [
        "SILENCE_TONE",
        "SILENCE_REPORT",
        "SILENCE_SESSION",
        "SILENCE_LOOPBACK",
    ];
    let passed = codes.map(|code| (code, Status::Pass)).to_vec();
    assert_eq!(judged_as(&noticed(), true), (0, passed.clone()));
    let late = || Error::timeout("made up", "an answer", 5000);
    let missed = [
        (
            1,
            Evidence {
                after: Some(0),
                ..noticed()
            },
        ),
        (
            1,
            Evidence {
                after: None,
                ..noticed()
            },
        ),
    ];
    let sessions = [
        None,
        Some(Err(late())),
        Some(Ok(seen([Ok(vec![])]))),
        Some(Ok(own_session(false))),
    ];
    let loopbacks = [None, Some(Err(late())), Some(Ok(0.0)), Some(Ok(QUIET))];
    let missed = missed
        .into_iter()
        .chain(sessions.map(|sessions| {
            let evidence = Evidence {
                sessions,
                ..noticed()
            };
            (2, evidence)
        }))
        .chain(loopbacks.map(|loopback| {
            let evidence = Evidence {
                loopback,
                ..noticed()
            };
            (3, evidence)
        }));
    for (witness, evidence) in missed {
        // A witness that noticed nothing is worth nothing, but it is no finding on the shell.
        let mut void = passed.clone();
        void[witness].1 = Status::CouldNotJudge;
        assert_eq!(judged_as(&evidence, true), (4, void), "{evidence:?}");
    }
    // No tone, so no report is asked for.
    let mut silent = passed;
    silent[0].1 = Status::CouldNotJudge;
    silent.remove(1);
    let evidence = Evidence {
        tone: Some("suspended".into()),
        ..noticed()
    };
    assert_eq!(judged_as(&evidence, true), (4, silent));
}

#[test]
fn the_loudest_sample_counts_with_either_sign_and_only_in_a_whole_recording() {
    let loudest = |packets: &[&[f32]], errors| {
        let packets = packets.iter().map(|samples| Packet {
            arrival_qpc: 0,
            device_hns: 0,
            flags: 0,
            samples: samples.to_vec(),
        });
        silence::loudest(Recording {
            frequency: 1,
            rate: 48_000,
            channels: 2,
            endpoint_id: String::new(),
            remote: false,
            finished: true,
            errors,
            packets: packets.collect(),
        })
        .ok()
    };
    let samples: &[&[f32]] = &[&[0.0, 0.1], &[-0.4, 0.2], &[]];
    assert_eq!(loudest(samples, vec![]), Some(0.4));
    assert_eq!(loudest(&[], vec![]), Some(0.0));
    let lost = Error::data("recorder", "a whole recording");
    assert_eq!(loudest(samples, vec![lost]), None);
}

#[test]
fn an_app_root_with_another_page_is_refused_before_anything_starts() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("silence-page-{}", std::process::id()));
    let page = root.join("app").join(env!("CARGO_PKG_VERSION")).join("ui");
    fs::create_dir_all(&page).unwrap();
    let layout = Layout {
        kind: ShellKind::Tauri,
        exe: "absent.exe".into(),
        args: vec![],
        stdout: Stdout::Text,
        user_data: None,
        description: ShellDescription::tauri(),
        unmuted: false,
    };
    let refused = || match silence::run(&root, &layout) {
        Ok(_) => panic!("the case began"),
        Err(error) => error.to_string(),
    };
    let message = "app root does not hold the build of pages/gates";
    assert!(refused().contains(message));
    fs::write(page.join("index.html"), "<title>UtaiEditor</title>").unwrap();
    assert!(refused().contains(message));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_page_that_does_not_play_a_tone_cannot_be_judged() {
    // A tone that the autoplay rule stopped looks like an engine that reports nothing, and so does a context that runs
    // without a sound.
    let whole = Some("0.0100");
    let readings = [
        (None, None),
        (Some("none"), whole),
        (Some("suspended"), whole),
        (Some("closed"), whole),
        (Some("running"), None),
        (Some("running"), Some("0.0000")),
        (Some("running"), Some("")),
    ];
    for (tone, peak) in readings {
        for after in [None, Some(0), Some(1)] {
            let evidence = Evidence {
                tone: tone.map(str::to_string),
                peak: peak.map(str::to_string),
                after,
                ..good()
            };
            let expected = vec![
                ("SILENCE_TONE", Status::CouldNotJudge),
                ("SILENCE_MUTE", Status::Pass),
            ];
            let place = format!("{tone:?} {peak:?} {after:?}");
            assert_eq!(judged(&evidence), (4, expected), "{place}");
        }
    }
}

/// An application made up from what it answers.
struct MadeUp {
    peak: &'static str,
    /// From which question about the sessions on the shell has an active one, and the log a report.
    heard_from: usize,
    reported_from: usize,
    asked: usize,
    pressed: usize,
}
impl MadeUp {
    fn new(heard_from: usize) -> Self {
        Self {
            peak: "0.0100",
            heard_from,
            reported_from: 3,
            asked: 0,
            pressed: 0,
        }
    }
    /// Plays the tone within the limit and gives what the case saw.
    fn play(&mut self, limit: Duration) -> Evidence {
        self.play_as(limit, false)
    }
    fn play_as(&mut self, limit: Duration, unmuted: bool) -> Evidence {
        let mut evidence = Evidence::default();
        let overall = Deadline::after("silence case", "the made-up tone", limit);
        silence::play(self, &mut evidence, unmuted, &overall)
            .unwrap_or_else(|error| panic!("{error}"));
        evidence
    }
}
impl Stage for MadeUp {
    fn press(&mut self) -> utai_harness::Result<()> {
        self.pressed += 1;
        Ok(())
    }
    fn read(&mut self, output: &str) -> utai_harness::Result<String> {
        let text = match output {
            "tone-state" => "running",
            "tone-peak" => self.peak,
            _ => panic!("the page has no output {output}"),
        };
        Ok(text.into())
    }
    fn reports(&mut self) -> utai_harness::Result<usize> {
        Ok(usize::from(self.asked >= self.reported_from))
    }
    fn heard(&mut self) -> bool {
        self.asked += 1;
        self.asked >= self.heard_from
    }
}

#[test]
fn an_active_session_of_the_shell_ends_the_wait_at_once() {
    // Before the page has said that it plays, and after that.
    for heard_from in [1, 5] {
        let mut stage = MadeUp::new(heard_from);
        let evidence = stage.play(Duration::from_secs(60));
        assert_eq!((stage.pressed, stage.asked), (1, heard_from));
        assert_eq!((evidence.before, evidence.after), (Some(0), None));
    }
}

#[test]
fn the_control_plays_the_whole_tone_although_a_session_is_active() {
    let mut stage = MadeUp::new(1);
    let evidence = stage.play_as(Duration::from_secs(60), true);
    assert_eq!(stage.pressed, 1);
    assert_eq!((evidence.before, evidence.after), (Some(0), Some(1)));
}

#[test]
fn the_report_has_the_time_of_the_tone() {
    let mut stage = MadeUp::new(usize::MAX);
    let evidence = stage.play(Duration::from_secs(60));
    assert_eq!(stage.pressed, 1);
    // The report came later than the page's word that it plays.
    assert_eq!((evidence.before, evidence.after), (Some(0), Some(1)));
}

#[test]
fn a_context_that_runs_without_a_sound_is_not_taken_for_the_tone() {
    let mut stage = MadeUp::new(usize::MAX);
    stage.peak = "0.0000";
    let evidence = stage.play(Duration::from_millis(200));
    assert_eq!(stage.pressed, 1);
    assert_eq!(evidence.peak.as_deref(), Some("0.0000"));
    assert_eq!(evidence.after, None);
}

#[test]
fn a_tone_without_a_new_report_is_a_finding() {
    for reports in [0, 1] {
        let evidence = Evidence {
            before: Some(reports),
            after: Some(reports),
            ..good()
        };
        let (exit, checks) = judged(&evidence);
        assert_eq!((exit, checks[1]), (1, ("SILENCE_REPORT", Status::Finding)));
    }
    let unread = Evidence {
        after: None,
        ..good()
    };
    let (exit, checks) = judged(&unread);
    assert_eq!(
        (exit, checks[1]),
        (4, ("SILENCE_REPORT", Status::CouldNotJudge))
    );
}

#[test]
fn a_mute_that_too_few_looks_saw_is_not_a_pass() {
    let failed = || Err(Error::data("look", "sessions"));
    let judged = |sessions| {
        let (exit, checks) = judged(&Evidence { sessions, ..good() });
        assert_eq!(checks[2].0, "SILENCE_MUTE");
        (exit, checks[2].1)
    };
    let late = Error::timeout("audio sessions", "the end of the last look", 5000);
    let few = [seen([]), seen([failed()]), seen([Ok(vec![]), failed()])];
    let mut unseen = vec![None, Some(Err(late))];
    unseen.extend(few.map(|seen| Some(Ok(seen))));
    for sessions in unseen {
        assert_eq!(judged(sessions), (4, Status::CouldNotJudge));
    }
    // A device that went away during a look, or a program of somebody else that ended, takes nothing away.
    let ended = Session {
        pid: 77,
        active: true,
    };
    let most = seen([Ok(vec![ended]), failed(), Ok(vec![])]);
    assert_eq!((most.failed, most.unknown), (1, 1));
    assert_eq!(judged(Some(Ok(most))), (0, Status::Pass));
}

fn line(number: usize, role: &str, event: &str, window: &str) -> Line {
    Line {
        file: format!("{role}.0123abcd.0.jsonl"),
        number,
        value: json!({"t":"2026-12-24T10:00:00.000+00:00","lvl":"error","role":role,"evt":event,"f":{"windowId":window}}),
    }
}

#[test]
fn the_tone_is_played_only_in_a_window_that_the_engine_calls_what_it_is_meant_to_be() {
    let opened = |muted: serde_json::Value, unmuted| {
        let mut line = line(1, "shell", "window.opened", "main");
        line.value["f"] = json!({"window":"main","kind":"main","engine":1,"muted":muted});
        silence::opened_as_meant(&line, unmuted)
    };
    assert!(opened(json!(true), false));
    assert!(opened(json!(false), true));
    // A shell that mutes is no control, and one that does not mute may play nothing outside of it.
    assert!(!opened(json!(true), true));
    assert!(!opened(json!(false), false));
    let without = line(1, "shell", "window.opened", "main");
    for unmuted in [false, true] {
        for no in [json!(null), json!("true"), json!("false"), json!(0)] {
            assert!(!opened(no, unmuted));
        }
        assert!(!silence::opened_as_meant(&without, unmuted));
    }
}

#[test]
fn only_the_reports_of_main_after_the_press_are_the_case_s_own() {
    let report = "shell.uiAudioEmitted";
    let lines = [
        line(1, "shell", report, "main"),
        line(2, "shell", "shell.failed", "main"),
        line(3, "shell", report, "main"),
        line(4, "shell", report, "w2"),
        line(5, "shell", report, "main"),
    ];
    assert_eq!(silence::reports(&lines), 4);
    let left = |before| -> Vec<usize> {
        let left = silence::without_own_reports(&lines, before);
        left.iter().map(|line| line.number).collect()
    };
    assert_eq!(left(Some(1)), [1, 2, 4]);
    assert_eq!(left(Some(0)), [2, 4]);
    // Without a press nothing is the case's own.
    assert_eq!(left(None), [1, 2, 3, 4, 5]);

    // What is left is judged as in every other case.
    let own = [line(1, "shell", report, "main")];
    let judged = |before| {
        let ending = i64::MAX;
        app_judge::events(&silence::without_own_reports(&own, before), ending).len()
    };
    assert_eq!((judged(Some(0)), judged(None)), (0, 1));
}
