// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(windows)]
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};
use utai_drill_kit::{
    Check, Status, app_judge,
    application::ShellDescription,
    check_line,
    crash::{self, Content, Evidence, NewDump, WINDOWS},
    dump::Dump,
    page_links,
    stacked::{self, Answer, Attempt, Reply, WindowResult},
};
use utai_harness::logs::Line;

const ROOT: &str = r"\\server\share\root";
const FOLDER: &str = r"\\?\UNC\server\share\root\webview\158\EBWebView\Crashpad\reports";
const OLD: &str = "offset -1234, round trip 312 us";
const NEW: &str = "offset 48210, round trip 298 us";
const PID: u32 = 4242;
const THREAD: u32 = 77;

fn reading(id: &str) -> String {
    match id {
        "main" => "main main {}".into(),
        _ => format!("{id} slice {{\"from\":\"main\"}}"),
    }
}
/// A window that showed `clock`; without one its controls were not found.
fn seen(id: &str, clock: Option<&str>, before: Option<&str>) -> WindowResult {
    let attempt = match clock {
        Some(clock) => Attempt {
            sync: Answer::Text(clock.into()),
            window: (Some(clock) != before).then(|| Answer::Text(reading(id))),
        },
        None => Attempt {
            sync: Answer::Refused {
                code: "timeout".into(),
                step: "AutomationElement.FindFirst control".into(),
            },
            window: None,
        },
    };
    stacked::window_result(id, &[attempt], before, false)
}
fn dump(name: &str, content: Content) -> NewDump {
    NewDump {
        path: PathBuf::from(format!(
            r"{ROOT}\webview\158\EBWebView\Crashpad\reports\{name}.dmp"
        )),
        bytes: 1,
        content,
    }
}
fn facts(pid: Option<u32>, thread: u32) -> Content {
    Content::Complete(Dump {
        pid,
        thread: Some(thread),
        code: Some(0xc000_0005),
        stacks: vec![thread],
    })
}
fn ours() -> Content {
    facts(Some(PID), THREAD)
}
fn shell(event: &str, fields: Value) -> Line {
    Line {
        file: "shell.0a1b2c3d.0.jsonl".into(),
        number: 1,
        value: json!({"t":"2026-01-01T00:00:01.000+00:00","lvl":"warn","role":"shell","evt":event,"f":fields}),
    }
}
/// What a shell writes when a window loses its renderer: the end of the old page, then the loss.
fn losses(windows: &[&str]) -> Vec<Line> {
    let mut lines = Vec::new();
    for id in windows {
        lines.push(shell(
            "page.replaced",
            json!({"view":format!("{id}:1"),"reason":"rendererGone","stats":{"sinceQpc":1,"byMethod":{}}}),
        ));
        lines.push(shell(
            "shell.rendererGone",
            json!({"windowId":id,"kind":"renderProcessExited","reason":"crashed","exitCode":"0xC0000005","action":"reload"}),
        ));
    }
    lines
}
/// The case as it should go: w3's renderer crashed, w3 has a new page, the others their old ones.
fn good() -> Evidence {
    let handles: Vec<String> = ["1", "2", "3"].map(String::from).into();
    Evidence {
        before: WINDOWS.map(|id| seen(id, Some(OLD), None)).into(),
        baseline: 0,
        pid: PID,
        thread: Some(Ok(THREAD)),
        ended: Some(true),
        dumps: vec![dump("ours", ours())],
        after: vec![
            seen("main", Some(OLD), None),
            seen("w2", Some(OLD), None),
            seen("w3", Some(NEW), Some(OLD)),
        ],
        handles: Some([handles.clone(), handles]),
    }
}
fn judge(evidence: &Evidence, lines: &[Line]) -> Vec<Check> {
    crash::judge(evidence, lines, Some(FOLDER), ROOT)
}
/// Everything that did not pass, as code, window and status.
fn wrong(checks: &[Check]) -> Vec<(&'static str, String, Status)> {
    checks
        .iter()
        .filter(|check| check.status != Status::Pass)
        .map(|check| {
            let window = check.numbers["window"].as_str().unwrap_or("").to_string();
            assert!(
                window.is_empty() || check.detail.starts_with(&format!("{window}: ")),
                "a finding prints its detail alone: {}",
                check.detail
            );
            (check.code, window, check.status)
        })
        .collect()
}
fn finding(code: &'static str, window: &str) -> Vec<(&'static str, String, Status)> {
    vec![(code, window.into(), Status::Finding)]
}
fn unjudged(code: &'static str, window: &str) -> Vec<(&'static str, String, Status)> {
    vec![(code, window.into(), Status::CouldNotJudge)]
}
fn dump_status(checks: &[Check]) -> Status {
    checks
        .iter()
        .find(|check| check.code == "CRASH_DUMP")
        .unwrap()
        .status
}
fn codes(findings: &[utai_harness::finding::Finding]) -> Vec<String> {
    findings
        .iter()
        .map(|finding| finding.code.to_string())
        .collect()
}
fn log_codes(lines: &[Line], lost: &[&str]) -> Vec<String> {
    let lost: Vec<String> = lost.iter().map(|id| id.to_string()).collect();
    codes(&crash::log_findings(lines, &lost, i64::MAX).unwrap())
}

#[test]
fn a_crash_of_the_third_window_passes_every_check() {
    let lines = losses(&["w3"]);
    let checks = judge(&good(), &lines);
    assert_eq!(wrong(&checks), []);
    let codes: Vec<_> = checks.iter().map(|check| check.code).collect();
    assert_eq!(
        codes,
        [
            "CRASH_TARGET",
            "CRASH_DUMP",
            "CRASH_OTHERS",
            "CRASH_OTHERS",
            "CRASH_BACK",
            "ENGINE_WINDOW_HANDLE"
        ]
    );
    assert_eq!(log_codes(&lines, &["w3"]), [""; 0]);
}

#[test]
fn a_crash_of_mains_renderer_is_not_judged_and_leaves_no_finding() {
    let mut evidence = good();
    evidence.after = vec![
        seen("main", Some(NEW), Some(OLD)),
        seen("w2", Some(OLD), None),
        seen("w3", Some(OLD), None),
    ];
    let lines = losses(&["main"]);
    let checks = judge(&evidence, &lines);
    assert_eq!(wrong(&checks), unjudged("CRASH_TARGET", "main"));
    assert_eq!(stacked::round_exit(&checks), 4);
    assert_eq!(log_codes(&lines, &["main"]), [""; 0]);
    // The control: with no window that may lose its page, the same lines are findings.
    assert_eq!(
        codes(&page_links::read(&lines, &[]).unwrap().findings),
        ["PAGE_END_COUNT"]
    );
    assert_eq!(
        codes(&app_judge::events(&lines, i64::MAX)),
        ["SHELL_LINK_LOSS"]
    );
}

#[test]
fn a_shared_renderer_is_a_finding_for_the_other_window_also_when_its_line_comes_late() {
    // The reads began when only main's line was there, so w3 was read without waiting for a new clock.
    let mut evidence = good();
    let lines = losses(&["main", "w3"]);
    // Main lost its page also when its old clock was the last one that the driver read.
    for clock in [NEW, OLD] {
        evidence.after = vec![
            seen("main", Some(clock), Some(OLD)),
            seen("w2", Some(OLD), None),
            seen("w3", Some(NEW), None),
        ];
        assert_eq!(
            wrong(&judge(&evidence, &lines)),
            finding("CRASH_OTHERS", "main")
        );
    }
    assert_eq!(log_codes(&lines, &["main", "w3"]), [""; 0]);
}

#[test]
fn a_loss_that_the_case_did_not_make_stays_a_finding() {
    let left = |lines: &[Line], lost: &[String]| {
        codes(&crash::log_findings(lines, lost, i64::MAX).unwrap())
    };
    // w2 had lost its page before the crash.
    let lines = losses(&["w2", "w3"]);
    let mut evidence = good();
    evidence.baseline = 1;
    let lost = crash::lost(&lines, &evidence);
    assert_eq!(lost, ["w3"]);
    assert_eq!(left(&lines, &lost), ["PAGE_END_COUNT", "SHELL_LINK_LOSS"]);
    // The case crashed nothing: the renderer ended by itself.
    let lines = losses(&["w3"]);
    evidence.baseline = 0;
    for thread in [None, Some(Err("OS 5".into()))] {
        evidence.thread = thread;
        let lost = crash::lost(&lines, &evidence);
        assert_eq!(left(&lines, &lost), ["PAGE_END_COUNT", "SHELL_LINK_LOSS"]);
        assert_eq!(
            wrong(&judge(&evidence, &lines)),
            unjudged("CRASH_TARGET", "")
        );
    }
}

#[test]
fn a_window_that_is_dead_without_a_loss_line_is_a_finding() {
    let mut evidence = good();
    evidence.after[2] = seen("w3", None, None);
    let mut expected = unjudged("CRASH_TARGET", "");
    expected.extend(finding("CRASH_OTHERS", "w3"));
    assert_eq!(wrong(&judge(&evidence, &[])), expected);
    // Every window still shows its page: the renderer served none of them.
    evidence.after[2] = seen("w3", Some(OLD), None);
    let checks = judge(&evidence, &[]);
    assert_eq!(wrong(&checks), unjudged("CRASH_TARGET", ""));
    assert_eq!(stacked::round_exit(&checks), 4);
}

#[test]
fn the_dump_must_be_of_this_crash_and_finished() {
    let unreadable = || dump("a", Content::Unreadable("OS 32".into()));
    let without_exception = Content::Complete(Dump {
        pid: Some(PID),
        thread: None,
        code: None,
        stacks: vec![THREAD],
    });
    for (dumps, expected) in [
        (vec![dump("a", without_exception)], Status::CouldNotJudge),
        (vec![], Status::Finding),
        (
            vec![dump("a", facts(Some(PID), THREAD + 1))],
            Status::Finding,
        ),
        (
            vec![dump("a", facts(Some(PID + 1), THREAD))],
            Status::Finding,
        ),
        (vec![dump("a", facts(None, THREAD))], Status::Finding),
        (vec![dump("a", Content::Unfinished)], Status::Finding),
        (vec![unreadable()], Status::CouldNotJudge),
        // A second process may fail in the same moment: its dump does not matter while ours is good.
        (
            vec![dump("a", Content::Unfinished), dump("b", ours())],
            Status::Pass,
        ),
        (vec![unreadable(), dump("b", ours())], Status::Pass),
        (
            vec![dump("a", facts(Some(9), 9)), dump("b", ours())],
            Status::Pass,
        ),
    ] {
        let mut evidence = good();
        evidence.dumps = dumps;
        let checks = judge(&evidence, &losses(&["w3"]));
        assert_eq!(dump_status(&checks), expected, "{:?}", evidence.dumps);
    }
}

#[test]
fn a_crash_handler_that_does_not_answer_is_a_finding_and_a_refused_thread_is_not() {
    let mut evidence = good();
    evidence.after[2] = seen("w3", Some(OLD), None);
    evidence.dumps.clear();
    evidence.ended = Some(false);
    let mut expected = unjudged("CRASH_TARGET", "");
    expected.extend(finding("CRASH_DUMP", ""));
    assert_eq!(wrong(&judge(&evidence, &[])), expected);
    evidence.thread = Some(Err("OS 5".into()));
    assert_eq!(wrong(&judge(&evidence, &[])), unjudged("CRASH_TARGET", ""));
}

#[test]
fn the_dump_lies_in_the_reported_folder_itself() {
    let report = |folder: &str| vec![shell("shell.pinCheck", json!({"crashDumpFolder":folder}))];
    let lines = losses(&["w3"]);
    let electron = format!(r"{ROOT}\webview\electron-45\Crashpad");
    let above = format!(r"{ROOT}\webview\158\EBWebView\Crashpad");
    let mut b = good();
    b.dumps[0].path = PathBuf::from(format!(r"{electron}\reports\ours.dmp"));
    let [below_a, below_b] = [
        ShellDescription::tauri(),
        ShellDescription::electron("webview/electron-45".into()),
    ]
    .map(|shell| shell.engine.unwrap().dumps);
    for (evidence, reported, below, expected) in [
        (&good(), FOLDER, below_a, Status::Pass),
        (&b, &electron, below_b, Status::Pass),
        (
            &good(),
            "//server/share/ROOT/webview/158/EBWebView/Crashpad/reports",
            "",
            Status::Pass,
        ),
        (&good(), &above, "", Status::Finding),
        (&good(), ROOT, "", Status::Finding),
        (
            &b,
            &format!(r"{ROOT}\webview\electron-45"),
            "reports",
            Status::Finding,
        ),
        (&b, &electron, "", Status::Finding),
    ] {
        let folder = crash::dump_folder(&report(reported), below).unwrap();
        let checks = crash::judge(evidence, &lines, Some(&folder), ROOT);
        assert_eq!(dump_status(&checks), expected, "{reported} {below}");
    }
    assert_eq!(crash::dump_folder(&[], ""), None);
    assert_eq!(
        wrong(&crash::judge(&good(), &lines, None, ROOT)),
        unjudged("CRASH_DUMP", "w3")
    );
}

#[test]
fn the_hit_window_needs_a_new_page_and_the_end_of_the_old_one() {
    let lines = losses(&["w3"]);
    for clock in [Some(OLD), None] {
        let mut evidence = good();
        evidence.after[2] = seen("w3", clock, Some(OLD));
        let mut expected = finding("CRASH_BACK", "w3");
        expected.extend(unjudged("ENGINE_WINDOW_HANDLE", ""));
        assert_eq!(wrong(&judge(&evidence, &lines)), expected);
    }
    assert_eq!(
        wrong(&judge(&good(), &lines[1..])),
        finding("CRASH_BACK", "w3")
    );
    let mut evidence = good();
    evidence.after[2].last["text"] = json!("w3 slice {}");
    assert_eq!(
        wrong(&judge(&evidence, &lines)),
        finding("ENGINE_WINDOW_HANDLE", "")
    );
}

#[test]
fn another_window_must_keep_its_page() {
    for clock in [Some(NEW), None] {
        let mut evidence = good();
        evidence.after[1] = seen("w2", clock, None);
        assert_eq!(
            wrong(&judge(&evidence, &losses(&["w3"]))),
            finding("CRASH_OTHERS", "w2")
        );
    }
}

#[test]
fn a_step_that_was_not_reached_never_passes() {
    assert_eq!(
        wrong(&judge(&Evidence::default(), &[])),
        unjudged("CRASH_TARGET", "")
    );
    // A window that gave no clock before the crash cannot show that its page is another one.
    let lines = losses(&["w3"]);
    let mut evidence = good();
    evidence.before[1] = seen("w2", None, None);
    assert_eq!(
        wrong(&judge(&evidence, &lines)),
        unjudged("CRASH_OTHERS", "w2")
    );
    evidence.before[1] = seen("w2", Some(OLD), None);
    // The windows were read again, their handles were not.
    let handles = evidence.handles.take();
    assert_eq!(
        wrong(&judge(&evidence, &lines)),
        unjudged("ENGINE_WINDOW_HANDLE", "")
    );
    // The driver was lost before it read main and w2; w3 lost it.
    evidence.handles = handles;
    evidence.after = vec![
        stacked::window_result("main", &[], None, true),
        stacked::window_result("w2", &[], None, true),
        stacked::window_result(
            "w3",
            &[Attempt {
                sync: Answer::Lost("no answer".into()),
                window: None,
            }],
            Some(OLD),
            true,
        ),
    ];
    let mut expected = unjudged("CRASH_OTHERS", "main");
    expected.extend(unjudged("CRASH_OTHERS", "w2"));
    expected.extend(finding("CRASH_BACK", "w3"));
    expected.extend(unjudged("ENGINE_WINDOW_HANDLE", ""));
    assert_eq!(wrong(&judge(&evidence, &lines)), expected);
    // The case stopped while it waited for the dump.
    evidence.after.clear();
    evidence.ended = None;
    for dumps in [vec![], vec![dump("a", Content::Unfinished)]] {
        evidence.dumps = dumps;
        let mut expected = unjudged("CRASH_DUMP", "w3");
        expected.extend(unjudged("CRASH_OTHERS", "main"));
        expected.extend(unjudged("CRASH_OTHERS", "w2"));
        expected.extend(unjudged("CRASH_BACK", "w3"));
        expected.extend(unjudged("ENGINE_WINDOW_HANDLE", ""));
        assert_eq!(wrong(&judge(&evidence, &lines)), expected);
    }
}

#[test]
fn one_call_reads_all_windows_and_waits_for_a_new_clock_of_the_lost_ones_only() {
    let earlier: Vec<WindowResult> = good()
        .before
        .into_iter()
        .filter(|window| window.id == "w3")
        .collect();
    let mut tries = 0;
    let reads = stacked::read_windows(
        &[("main", "1"), ("w2", "2"), ("w3", "3")],
        &earlier,
        Duration::from_secs(5),
        |handle, control| {
            let id = WINDOWS[handle.parse::<usize>().unwrap() - 1];
            if id == "w3" && control == "sync" {
                tries += 1;
            }
            let text = match control {
                "window" => reading(id),
                _ if id == "w3" && tries > 2 => NEW.into(),
                _ => OLD.into(),
            };
            Reply::Answered(json!({"ok":true,"data":{"text":text}}))
        },
    );
    assert!(reads.error.is_none());
    let clocks: Vec<_> = reads
        .windows
        .iter()
        .map(|window| window.read_sync.as_deref().unwrap())
        .collect();
    assert_eq!(clocks, [OLD, OLD, NEW]);
    let mut evidence = good();
    evidence.after = reads.windows;
    assert_eq!(wrong(&judge(&evidence, &losses(&["w3"]))), []);
}

#[test]
fn the_result_keeps_the_facts_of_a_dump_and_names_the_window_of_a_check() {
    let place = r"webview\158\ebwebview\crashpad\reports";
    assert_eq!(
        dump("ours", ours()).json(ROOT),
        json!({"name":"ours.dmp","place":place,"size":1,"pid":PID,"thread":THREAD,"code":"0xC0000005","problem":null})
    );
    assert_eq!(
        dump("new", Content::Unfinished).json(ROOT),
        json!({"name":"new.dmp","place":place,"size":1,"pid":null,"thread":null,"code":null,"problem":"not finished"})
    );
    // A folder outside the app root is not named.
    let elsewhere = dump("ours", ours()).json(r"\\server\share\other");
    assert_eq!(elsewhere["place"], Value::Null);
    let checks = judge(&good(), &losses(&["w3"]));
    let printed: Vec<_> = checks
        .iter()
        .map(|check| check_line(&crash::check_json(check)))
        .collect();
    assert_eq!(
        printed,
        [
            "pass CRASH_TARGET w3",
            "pass CRASH_DUMP w3",
            "pass CRASH_OTHERS main",
            "pass CRASH_OTHERS w2",
            "pass CRASH_BACK w3",
            "pass ENGINE_WINDOW_HANDLE",
        ]
    );
}

#[test]
fn new_dumps_are_found_in_every_folder_and_known_ones_left_out() {
    let folder =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("dumps-{}", std::process::id()));
    let reports = folder.join("158/reports");
    fs::create_dir_all(&reports).unwrap();
    assert!(crash::new_dumps(&folder, &[]).is_empty());
    assert!(crash::new_dumps(&folder.join("absent"), &[]).is_empty());
    let old = reports.join("a.dmp");
    fs::write(&old, []).unwrap();
    fs::write(reports.join("b.txt"), b"MDMP").unwrap();
    let known = crash::dump_files(&folder).0;
    assert_eq!(known, [old]);
    fs::write(reports.join("c.dmp"), [0; 32]).unwrap();
    fs::write(folder.join("d.DMP"), b"other").unwrap();
    let found: Vec<_> = crash::new_dumps(&folder, &known)
        .into_iter()
        .map(|new| (new.path, new.bytes, new.content))
        .collect();
    assert_eq!(
        found,
        [
            (reports.join("c.dmp"), 32, Content::Unfinished),
            (
                folder.join("d.DMP"),
                5,
                Content::Unreadable("no minidump signature".into())
            ),
        ]
    );
    fs::remove_dir_all(folder).unwrap();
}
