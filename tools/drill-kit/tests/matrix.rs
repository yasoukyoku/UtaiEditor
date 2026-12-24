// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(windows)]
//! The judge of the crash matrix with evidence made here. tests/programs.rs gives it that of real crashes.
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use utai_drill_kit::{
    Status,
    crash::{Content, NewDump},
    dump::Dump,
    matrix::{
        cells::{CELLS, Cell, Leaves},
        judge::{Evidence, Exit, Expected, Left, NewWindow, Process, Record, Told, is_of, judge},
    },
};

const PID: u32 = 4242;
const THREAD: u32 = 77;
const DUMP: &str = "child-20260101T000000000Z-4242.dmp";
const RECORD: &str = "child-20260101T000000000Z-4242.json";

fn cell(name: &str) -> &'static Cell {
    CELLS.iter().find(|cell| cell.name == name).unwrap()
}
fn process(instance: &str, pid: u32, exit: Exit) -> Process {
    Process {
        instance: instance.into(),
        pid,
        begun_ms: Some(1),
        ended_ms: Some(2),
        took: Some(Duration::from_millis(1)),
        exit,
        ..Process::default()
    }
}
fn dump(name: &str, pid: u32, thread: u32) -> NewDump {
    NewDump {
        path: PathBuf::from(name),
        bytes: 5,
        content: Content::Complete(Dump {
            pid: Some(pid),
            thread: Some(thread),
            code: Some(0xC000_0005),
            stacks: vec![THREAD, THREAD + 1],
        }),
    }
}
fn facts(evidence: &mut Evidence) -> &mut Dump {
    match &mut evidence.dumps[0].content {
        Content::Complete(facts) => facts,
        _ => unreachable!(),
    }
}
/// What `proc.ended` and the record both say.
fn end() -> Value {
    json!({
        "role": "test", "instance": "child", "pid": PID, "processStartTime": "1", "exitCode": "0xC0000005",
        "exitCodeName": "STATUS_ACCESS_VIOLATION", "endClass": "nativeCrash",
    })
}
fn with(mut fields: Value, more: Value) -> Value {
    fields
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    fields
}
/// The evidence of the cell `accessViolation` when all is well.
fn good() -> Evidence {
    let ended = with(end(), json!({"dumpPath": format!("logs/crash/{DUMP}")}));
    let mut child = process("child", PID, Exit::Ended(ended));
    child.trigger = Some((THREAD, "accessViolation".into()));
    let record = json!({
        "dumpFile": DUMP, "dumpBytes": 5, "trigger": "crashHandler", "exceptionCode": "0xC0000005",
    });
    Evidence {
        run: "01234567".into(),
        guardian: process("guardian", 1, Exit::Code(0)),
        children: vec![child],
        survivors: vec![],
        gone: Duration::ZERO,
        windows: Ok(vec![]),
        dumps: vec![dump(DUMP, PID, THREAD)],
        records: vec![Record {
            file: RECORD.into(),
            fields: Ok(with(end(), record)),
        }],
        other_files: vec![],
        captures: vec![(
            "guardian".into(),
            json!({"errorMode": "0x8003", "leavesDumps": false}),
        )],
        left: None,
        told: vec![],
        loads: vec![],
        notes: vec![],
    }
}
/// The same end without a dump, for `reason`.
fn without_dump(reason: &str) -> Evidence {
    let mut evidence = good();
    evidence.dumps.clear();
    let fields = with(end(), json!({"noDumpReason": reason}));
    evidence.children[0].exit = Exit::Ended(fields.clone());
    evidence.records[0].fields = Ok(fields);
    evidence
}
/// The checks that do not pass.
fn failed(expected: &Expected, evidence: &Evidence) -> Vec<(&'static str, Status)> {
    judge(expected, evidence)
        .into_iter()
        .filter(|check| check.status != Status::Pass)
        .map(|check| (check.code, check.status))
        .collect()
}
fn window(pid: u32, owner: Option<&str>) -> NewWindow {
    NewWindow {
        pid,
        class: "#32770".into(),
        owner: owner.map(Into::into),
    }
}
/// The fields of `proc.ended`.
fn ended(evidence: &mut Evidence) -> &mut Value {
    match &mut evidence.children[0].exit {
        Exit::Ended(fields) => fields,
        _ => unreachable!(),
    }
}
fn recorded(evidence: &mut Evidence) -> &mut Value {
    evidence.records[0].fields.as_mut().unwrap()
}

#[test]
fn each_part_of_the_evidence_fails_its_own_check() {
    use Status::{CouldNotJudge, Finding};
    let expected = &cell("accessViolation").expected()[0];
    assert_eq!(failed(expected, &good()), []);
    type Change = fn(&mut Evidence);
    let one: [(&str, Status, Change); 34] = [
        ("CELL_ENDED", Finding, |e| e.children[0].took = None),
        ("CELL_ENDED", Finding, |e| e.guardian.took = None),
        ("CELL_ENDED", Finding, |e| {
            e.children[0].took = Some(Duration::from_secs(10));
        }),
        // Each of them ended although nothing had made it end.
        ("CELL_ENDED", Finding, |e| e.children[0].begun_ms = None),
        ("CELL_ENDED", Finding, |e| e.guardian.begun_ms = None),
        ("CELL_ENDED", Finding, |e| {
            e.survivors = vec!["test-child.exe".into()]
        }),
        ("CELL_WINDOW", Finding, |e| {
            e.windows = Ok(vec![window(PID, None)])
        }),
        ("CELL_WINDOW", Finding, |e| {
            e.windows = Ok(vec![window(1, None)])
        }),
        ("CELL_WINDOW", Finding, |e| {
            e.windows = Ok(vec![window(9, Some("werfault.exe"))]);
        }),
        ("CELL_WINDOW", CouldNotJudge, |e| {
            e.windows = Err("EnumWindows".into())
        }),
        ("CELL_EXIT", Finding, |e| e.guardian.exit = Exit::Code(1)),
        ("CELL_EXIT", CouldNotJudge, |e| {
            e.guardian.exit = Exit::Unknown
        }),
        ("CELL_EXIT", Finding, |e| {
            ended(e)["exitCode"] = "0xC0000374".into();
            recorded(e)["exitCode"] = "0xC0000374".into();
        }),
        ("CELL_CLASS", Finding, |e| {
            ended(e)["exitCodeName"] = "unknown".into();
            recorded(e)["exitCodeName"] = "unknown".into();
        }),
        ("CELL_CLASS", Finding, |e| {
            ended(e)["endClass"] = Value::Null;
            recorded(e)["endClass"] = Value::Null;
        }),
        ("CELL_DUMP", Finding, |e| {
            e.dumps[0] = dump(DUMP, PID, THREAD + 1)
        }),
        ("CELL_DUMP", Finding, |e| {
            e.dumps[0] = dump(DUMP, PID + 1, THREAD)
        }),
        ("CELL_DUMP", Finding, |e| {
            e.dumps[0].content = Content::Unfinished
        }),
        ("CELL_DUMP", Finding, |e| {
            e.dumps[0].content = Content::Unreadable("OS 32".into());
        }),
        ("CELL_DUMP", Finding, |e| facts(e).stacks.clear()),
        ("CELL_DUMP", Finding, |e| facts(e).stacks = vec![THREAD + 1]),
        ("CELL_DUMP", Finding, |e| {
            e.dumps.push(dump("other-20260101T000000000Z-9.dmp", 9, 9));
        }),
        ("CELL_DUMP", Finding, |e| {
            e.other_files.push(format!("{DUMP}.part"))
        }),
        ("CELL_TRIGGER", CouldNotJudge, |e| {
            e.children[0].trigger = None
        }),
        ("CELL_TRIGGER", Finding, |e| {
            e.children[0].trigger = Some((THREAD, "accessViolation --thread".into()));
        }),
        ("CELL_RECORD", Finding, |e| e.records.clear()),
        ("CELL_RECORD", Finding, |e| {
            recorded(e)["trigger"] = "panicHook".into()
        }),
        ("CELL_RECORD", Finding, |e| {
            recorded(e)["exceptionCode"] = "0xC0000374".into()
        }),
        ("CELL_RECORD", Finding, |e| {
            recorded(e)["processStartTime"] = "2".into()
        }),
        ("CELL_RECORD", Finding, |e| {
            recorded(e)["dumpBytes"] = 6.into()
        }),
        ("CELL_RECORD", Finding, |e| {
            ended(e)["dumpPath"] = Value::Null
        }),
        ("CELL_RECORD", Finding, |e| {
            recorded(e)["noDumpReason"] = "notRequested".into()
        }),
        ("CELL_CAPTURE", Finding, |e| e.captures.clear()),
        ("CELL_CAPTURE", Finding, |e| {
            e.captures[0].1["errorMode"] = "0x3".into()
        }),
    ];
    for (index, (code, status, change)) in one.into_iter().enumerate() {
        let mut evidence = good();
        change(&mut evidence);
        assert_eq!(
            failed(expected, &evidence),
            [(code, status)],
            "change {index}"
        );
    }
}

/// The code of a dump without an exception stands only in its record.
#[test]
fn a_dump_without_an_exception_names_no_thread_and_its_record_names_the_code() {
    let mut expected = cell("requestDumps").expected().remove(0);
    let ended_with = |fields: Value| {
        let more = json!({"exitCode": "0x00000000", "exitCodeName": "STATUS_SUCCESS", "endClass": "silentExit"});
        with(fields, more)
    };
    let mut evidence = good();
    evidence.children[0].trigger = Some((THREAD, "requestDump".into()));
    *ended(&mut evidence) = ended_with(ended(&mut evidence).clone());
    *recorded(&mut evidence) = ended_with(recorded(&mut evidence).clone());
    recorded(&mut evidence)["trigger"] = "panicHook".into();
    recorded(&mut evidence)["exceptionCode"] = "0x20550020".into();
    (facts(&mut evidence).thread, facts(&mut evidence).code) = (None, None);
    let dumps = [("CELL_DUMP", Status::Finding)];
    let records = [("CELL_RECORD", Status::Finding)];
    // The cell wants three of them.
    assert_eq!(failed(&expected, &evidence), dumps);
    if let Leaves::Dumps { count, .. } = &mut expected.ends[0].1.leaves {
        *count = 1;
    }
    assert_eq!(failed(&expected, &evidence), []);
    let mut other = evidence.clone();
    recorded(&mut other)["exceptionCode"] = "0xC0000005".into();
    assert_eq!(failed(&expected, &other), records);
    let mut other = evidence.clone();
    facts(&mut other).stacks = vec![THREAD + 1];
    assert_eq!(failed(&expected, &other), dumps);
    facts(&mut evidence).thread = Some(THREAD);
    assert_eq!(failed(&expected, &evidence), dumps);
}

/// The children of these cells run until the guardian ends, and its job has to end them.
#[test]
fn a_child_that_ends_before_the_interrupted_guardian_is_a_finding() {
    let expected = &cell("guardianAccessViolation").expected()[0];
    let running = |instance: &str, pid: u32| Process {
        instance: instance.into(),
        pid,
        ..Process::default()
    };
    let mut evidence = good();
    evidence.guardian.exit = Exit::Code(0xC000_0005);
    evidence.children = vec![running("left", 8), running("deaf", 9)];
    assert_eq!(failed(expected, &evidence), []);
    let mut early = evidence.clone();
    early.children[1].exit = Exit::Ended(json!({"exitCode": "0x00000000"}));
    let not_ended = [("CELL_ENDED", Status::Finding)];
    assert_eq!(failed(expected, &early), not_ended);
    let mut left = evidence.clone();
    left.survivors = vec!["tc-guardianAccessViolation-1.exe".into()];
    assert_eq!(failed(expected, &left), not_ended);
    // The kit does not make a guardian crash that does not say how, and the line that is missing is the finding.
    evidence.captures.clear();
    evidence.guardian = running("guardian", 1);
    assert_eq!(
        failed(expected, &evidence),
        [
            ("CELL_ENDED", Status::CouldNotJudge),
            ("CELL_EXIT", Status::CouldNotJudge),
            ("CELL_CAPTURE", Status::Finding),
        ]
    );
}

#[test]
fn core_and_audio_each_need_their_own_capture_line() {
    let expected = &cell("product").expected()[0];
    let child = |(index, instance): (usize, &&str)| {
        let pid = 10 + index as u32;
        let end = json!({"instance": instance, "pid": pid, "exitCode": "0x00000001", "exitCodeName": "unknown",
            "endClass": "errorExit"});
        process(instance, pid, Exit::Ended(end))
    };
    let mut evidence = good();
    evidence.dumps.clear();
    evidence.records.clear();
    evidence.children = ["timer", "core", "audio"]
        .iter()
        .enumerate()
        .map(child)
        .collect();
    for log in ["core", "audio"] {
        let fields = json!({"errorMode": "0x8003", "leavesDumps": true});
        evidence.captures.push((log.into(), fields));
    }
    assert_eq!(failed(expected, &evidence), []);
    for index in 0..3 {
        let mut other = evidence.clone();
        other.captures.remove(index);
        let finding = [("CELL_CAPTURE", Status::Finding)];
        assert_eq!(failed(expected, &other), finding, "line {index}");
    }
}

fn told(log: &str, event: &str, about: &str) -> Told {
    Told {
        log: log.into(),
        event: event.into(),
        about: about.into(),
        code: None,
    }
}
/// The evidence of the cell `audioRestarted` when all is well: audio ended, was started again and loaded the project
/// again, and the kit ended the guardian.
fn restarted() -> Evidence {
    let mut evidence = good();
    evidence.dumps.clear();
    evidence.records.clear();
    evidence.guardian.exit = Exit::Code(1);
    let end = json!({"instance": "audio", "pid": 12, "exitCode": "0x00000001", "exitCodeName": "unknown",
        "endClass": "errorExit"});
    let running = |instance: &str, pid| Process {
        instance: instance.into(),
        pid,
        ..Process::default()
    };
    evidence.children = vec![
        running("timer", 10),
        running("core", 11),
        process("audio", 12, Exit::Ended(end)),
    ];
    let leaves = json!({"errorMode": "0x8003", "leavesDumps": true});
    for log in ["core", "audio", "audio"] {
        evidence.captures.push((log.into(), leaves.clone()));
    }
    let said = [
        "proc.started",
        "proc.ended",
        "proc.restarting",
        "proc.started",
    ];
    for log in ["guardian", "core"] {
        evidence.told.push(told(log, "proc.started", "timer"));
        evidence
            .told
            .extend(said.iter().map(|event| told(log, event, "audio")));
    }
    evidence.loads = vec![
        "audio.01234567.1.jsonl".into(),
        "audio.01234567.2.jsonl".into(),
    ];
    evidence
}

#[test]
fn what_becomes_of_the_instance_of_a_cell_is_judged_in_its_order() {
    let expected = &cell("audioRestarted").expected()[0];
    assert_eq!(failed(expected, &restarted()), []);
    type Change = fn(&mut Evidence);
    let one: [(&str, Change); 8] = [
        // The guardian did not start it again.
        ("CELL_NEWS", |e| e.told.truncate(4)),
        ("CELL_NEWS", |e| e.told.swap(2, 3)),
        // Core missed one.
        ("CELL_NEWS", |e| {
            e.told.remove(8);
        }),
        ("CELL_NEWS", |e| {
            e.told.retain(|told| told.log == "guardian")
        }),
        // Core heard with the end that audio stays off.
        ("CELL_NEWS", |e| {
            e.told[7].code = Some("PROC_STAYS_OFF".into())
        }),
        // The next process did not get the project.
        ("CELL_NEWS", |e| {
            e.loads.pop();
        }),
        // The next process did not say how it is prepared for a crash.
        ("CELL_CAPTURE", |e| {
            e.captures.pop();
        }),
        ("CELL_CAPTURE", |e| {
            e.captures[3].1["errorMode"] = "0x3".into()
        }),
    ];
    for (index, (code, change)) in one.into_iter().enumerate() {
        let mut evidence = restarted();
        change(&mut evidence);
        assert_eq!(
            failed(expected, &evidence),
            [(code, Status::Finding)],
            "change {index}"
        );
    }
    // Events about another instance do not count.
    let mut other = restarted();
    other.told.push(told("core", "proc.ended", "timer"));
    assert_eq!(failed(expected, &other), []);
    // Core hears nothing about itself.
    let expected = &cell("coreEnded").expected()[0];
    let news = expected.news.as_ref().unwrap();
    assert_eq!((news.about, news.core.as_deref()), ("core", Some(&[][..])));
}

/// The evidence of the cells `audioEnded` and `coreEnded` when all is well: the guardian ended each process of `about` with
/// code 1 until it started none again, and then the other two as the kit asked. That is after the first process of core and
/// after three restarts of audio. Core hears of the others, not of itself.
fn ended_for_good(about: &str) -> Evidence {
    let restarts = if about == "audio" { 3 } else { 0 };
    let mut evidence = good();
    evidence.dumps.clear();
    evidence.records.clear();
    let instances = ["timer", "core", "audio"];
    let child = |(index, instance): (usize, &&str)| {
        let pid = 10 + index as u32;
        let end = json!({"instance": instance, "pid": pid, "exitCode": "0x00000001", "exitCodeName": "unknown",
            "endClass": "errorExit"});
        process(instance, pid, Exit::Ended(end))
    };
    evidence.children = instances.iter().enumerate().map(child).collect();
    let leaves = json!({"errorMode": "0x8003", "leavesDumps": true});
    evidence.captures.push(("core".into(), leaves.clone()));
    for _ in 0..=restarts {
        evidence.captures.push(("audio".into(), leaves.clone()));
    }
    for instance in instances {
        evidence
            .told
            .push(told("guardian", "proc.started", instance));
        if instance != "core" {
            evidence.told.push(told("core", "proc.started", instance));
        }
    }
    for event in ["proc.ended", "proc.restarting", "proc.started"].repeat(restarts) {
        evidence.told.push(told("guardian", event, about));
        evidence.told.push(told("core", event, about));
    }
    evidence.told.push(told("guardian", "proc.ended", about));
    if about == "audio" {
        evidence
            .told
            .push(told("guardian", "proc.notRestarted", about));
        evidence.told.push(Told {
            code: Some("PROC_RESTART_BUDGET_SPENT".into()),
            ..told("core", "proc.ended", about)
        });
    }
    for other in instances.into_iter().filter(|instance| *instance != about) {
        evidence.told.push(told("guardian", "proc.ended", other));
    }
    evidence
}

#[test]
fn an_end_that_is_not_started_again_is_judged_by_what_was_said_and_heard() {
    type Change = fn(&mut Evidence);
    fn first(evidence: &Evidence, log: &str, event: &str) -> usize {
        let is = |told: &Told| told.log == log && told.event == event;
        evidence.told.iter().position(is).unwrap()
    }
    let cells: [(&str, &[Change]); 2] = [
        (
            "audio",
            &[
                // The guardian started it a fourth time.
                |e| {
                    let last = first(e, "guardian", "proc.notRestarted");
                    let again = ["proc.restarting", "proc.started", "proc.ended"];
                    let again = again.map(|event| told("guardian", event, "audio"));
                    e.told.splice(last..last, again);
                },
                // It started it only twice. Each event has a line of core behind it.
                |e| {
                    let first = first(e, "guardian", "proc.restarting");
                    e.told.drain(first..first + 6);
                },
                // Core missed one of its ends.
                |e| {
                    let first = first(e, "core", "proc.ended");
                    e.told.remove(first);
                },
                // A process of audio loaded the project, which nobody made.
                |e| e.loads.push("audio.01234567.1.jsonl".into()),
            ],
        ),
        (
            "core",
            &[
                |e| {
                    let again = [told("guardian", "proc.restarting", "core")];
                    e.told.splice(6..6, again);
                },
                // Core heard of itself.
                |e| e.told.push(told("core", "proc.ended", "core")),
                |e| e.told.insert(0, told("core", "proc.started", "core")),
            ],
        ),
    ];
    for (about, changes) in cells {
        let expected = &cell(&format!("{about}Ended")).expected()[0];
        assert_eq!(failed(expected, &ended_for_good(about)), [], "{about}");
        for (index, change) in changes.iter().enumerate() {
            let mut evidence = ended_for_good(about);
            change(&mut evidence);
            assert_eq!(
                failed(expected, &evidence),
                [("CELL_NEWS", Status::Finding)],
                "{about} change {index}"
            );
        }
    }
    // Core heard no reason why audio stays off, or another one.
    for code in [None, Some("PROC_STAYS_OFF")] {
        let mut evidence = ended_for_good("audio");
        let heard = |told: &&mut Told| told.log == "core" && told.event == "proc.ended";
        evidence.told.iter_mut().rfind(heard).unwrap().code = code.map(Into::into);
        let expected = &cell("audioEnded").expected()[0];
        let finding = [("CELL_NEWS", Status::Finding)];
        assert_eq!(failed(expected, &evidence), finding, "{code:?}");
    }
}

/// The guardian may find a hang only after three limits of three seconds. Every other end has ten seconds.
#[test]
fn the_end_of_a_hang_has_three_heartbeat_limits_more_than_every_other_end() {
    for cell in CELLS {
        let limit = if cell.name == "hang" { 19 } else { 10 };
        for expected in cell.expected() {
            assert_eq!(expected.within, Duration::from_secs(limit), "{}", cell.name);
        }
    }
    let expected = &cell("hang").expected()[0];
    let ended_after = |ms| {
        let mut evidence = good();
        evidence.children[0].took = Some(Duration::from_millis(ms));
        failed(expected, &evidence).contains(&("CELL_ENDED", Status::Finding))
    };
    assert!(!ended_after(10_065));
    assert!(!ended_after(18_999));
    assert!(ended_after(19_000));
}

#[test]
fn the_dump_of_a_hang_names_no_code_and_proc_ended_does_not_name_it() {
    let expected = &cell("hang").expected()[0];
    let fields = json!({"role": "test", "instance": "child", "pid": PID, "processStartTime": "1",
        "exitCode": "0x20550010", "exitCodeName": "HANG_TERMINATED_EXIT", "endClass": "hang"});
    let mut evidence = good();
    evidence.children[0].trigger = None;
    evidence.children[0].exit = Exit::Ended(fields.clone());
    let record = json!({"dumpFile": DUMP, "dumpBytes": 5, "trigger": "hangWatchdog"});
    evidence.records[0].fields = Ok(with(fields, record));
    (facts(&mut evidence).thread, facts(&mut evidence).code) = (None, None);
    let said = [
        "proc.started",
        "proc.hang",
        "proc.ended",
        "proc.restarting",
        "proc.started",
        "proc.ended",
        "proc.notRestarted",
    ];
    evidence.told = said
        .iter()
        .map(|event| told("guardian", event, "child"))
        .collect();
    assert_eq!(failed(expected, &evidence), []);
    type Change = fn(&mut Evidence);
    let one: [(&str, Change); 5] = [
        ("CELL_RECORD", |e| {
            ended(e)["dumpPath"] = format!("logs/crash/{DUMP}").into()
        }),
        ("CELL_RECORD", |e| {
            recorded(e)["exceptionCode"] = "0x20550010".into()
        }),
        ("CELL_RECORD", |e| {
            recorded(e)["trigger"] = "crashHandler".into()
        }),
        ("CELL_DUMP", |e| facts(e).code = Some(0xC000_0005)),
        // The next process was ended as well.
        ("CELL_NEWS", |e| {
            e.told.insert(5, told("guardian", "proc.hang", "child"))
        }),
    ];
    for (index, (code, change)) in one.into_iter().enumerate() {
        let mut evidence = evidence.clone();
        change(&mut evidence);
        assert_eq!(
            failed(expected, &evidence),
            [(code, Status::Finding)],
            "change {index}"
        );
    }
}

#[test]
fn a_shell_that_goes_on_ending_is_started_again_three_times() {
    let expected = &cell("shellEnded").expected()[0];
    let mut good = good();
    good.dumps.clear();
    good.records.clear();
    let end = json!({"instance": "child", "pid": PID, "exitCode": "0x00000001", "exitCodeName": "unknown",
        "endClass": "errorExit"});
    good.children[0].exit = Exit::Ended(end);
    let with_restarts = |restarts: usize| {
        let mut said = ["proc.started", "proc.ended", "proc.restarting"].repeat(restarts);
        said.extend(["proc.started", "proc.ended", "proc.notRestarted"]);
        let mut evidence = good.clone();
        let of_child = |event: &&str| told("guardian", event, "child");
        evidence.told = said.iter().map(of_child).collect();
        failed(expected, &evidence)
    };
    assert_eq!(with_restarts(3), []);
    for restarts in [0, 2, 4] {
        let finding = [("CELL_NEWS", Status::Finding)];
        assert_eq!(with_restarts(restarts), finding, "{restarts}");
    }
}

#[test]
fn a_window_of_another_program_is_no_finding() {
    let mut evidence = good();
    evidence.windows = Ok(vec![window(9, Some("notepad.exe")), window(8, None)]);
    assert_eq!(
        failed(&cell("accessViolation").expected()[0], &evidence),
        []
    );
}

#[test]
fn a_crash_without_a_dump_has_one_record_with_the_reason() {
    let expected = &cell("noClient").expected()[0];
    assert_eq!(failed(expected, &without_dump("notRequested")), []);
    let other = failed(expected, &without_dump("noChannel"));
    assert_eq!(other, [("CELL_RECORD", Status::Finding)]);
    let mut none = without_dump("notRequested");
    none.records.clear();
    assert_eq!(failed(expected, &none), [("CELL_RECORD", Status::Finding)]);
    // A dump that nobody expects is one, whatever its record says.
    assert_eq!(failed(expected, &good())[0], ("CELL_DUMP", Status::Finding));
}

#[test]
fn an_end_that_is_no_crash_leaves_nothing() {
    let expected = &cell("exitOne").expected()[0];
    let mut evidence = good();
    evidence.dumps.clear();
    evidence.records.clear();
    let end = json!({"instance": "child", "pid": PID, "exitCode": "0x00000001", "exitCodeName": "unknown",
        "endClass": "errorExit"});
    evidence.children[0].exit = Exit::Ended(end.clone());
    assert_eq!(failed(expected, &evidence), []);
    // An end with a code always has a class.
    let mut classless = end;
    classless.as_object_mut().unwrap().remove("endClass");
    let mut without = evidence.clone();
    without.children[0].exit = Exit::Ended(classless);
    assert_eq!(
        failed(expected, &without),
        [("CELL_CLASS", Status::Finding)]
    );
    evidence.records = good().records;
    assert_eq!(
        failed(expected, &evidence),
        [("CELL_RECORD", Status::Finding)]
    );
}

#[test]
fn the_next_start_must_finish_what_an_ended_guardian_left() {
    let expected = &cell("guardianEnded").expected()[1];
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(|&name| name.into()).collect() };
    let left = || Left {
        before: names(&["left-1-9.dmp", "left-2-9.dmp.part"]),
        after: names(&["left-1-9.dmp", "left-1-9.json"]),
        said: vec![
            ("crash.previousDump".into(), json!({"file": "left-1-9.dmp"})),
            (
                "crash.folderTrimmed".into(),
                json!({"files": 1, "bytes": 5, "failed": 0}),
            ),
        ],
    };
    let judged = |left: Option<Left>| failed(expected, &Evidence { left, ..good() });
    assert_eq!(judged(Some(left())), []);
    assert_eq!(judged(None), [("CELL_LEFT", Status::CouldNotJudge)]);
    type Change = fn(&mut Left);
    let changes: [(Status, Change); 7] = [
        (Status::Finding, |left| {
            left.after.push("left-2-9.dmp.part".into())
        }),
        (Status::Finding, |left| left.after.clear()),
        (Status::Finding, |left| left.after.truncate(1)),
        (Status::Finding, |left| left.said.truncate(1)),
        (Status::Finding, |left| {
            left.said[0].1["file"] = "left-3-9.dmp".into()
        }),
        (Status::Finding, |left| left.said[1].1["failed"] = 1.into()),
        (Status::CouldNotJudge, |left| left.before.clear()),
    ];
    for (index, (status, change)) in changes.into_iter().enumerate() {
        let mut left = left();
        change(&mut left);
        assert_eq!(
            judged(Some(left)),
            [("CELL_LEFT", status)],
            "change {index}"
        );
    }
    // The unfinished one was whole after all: it has its name, a record and a line.
    let mut whole = left();
    whole.after = names(&[
        "left-1-9.dmp",
        "left-1-9.json",
        "left-2-9.dmp",
        "left-2-9.json",
    ]);
    whole.said[1] = ("crash.previousDump".into(), json!({"file": "left-2-9.dmp"}));
    assert_eq!(judged(Some(whole)), []);
}

#[test]
fn a_file_belongs_to_the_process_in_its_name() {
    assert!(is_of(DUMP, "child", PID));
    assert!(is_of(&format!("{RECORD}.part"), "child", PID));
    for (instance, pid) in [
        ("child", 242),
        ("child", 42420),
        ("chil", PID),
        ("left", PID),
    ] {
        assert!(!is_of(DUMP, instance, pid), "{instance} {pid}");
    }
}
