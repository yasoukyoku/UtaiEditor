// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::{Value, json};
use std::collections::BTreeMap;
use utai_drill_kit::{
    Status,
    page_links::{self, PageExpected},
};
use utai_harness::{
    Deadline, HANG,
    finding::Finding,
    logs::Line,
    verdict::{Context, Pair},
};
fn wait() -> Deadline {
    Deadline::after("page links", "pure counts", HANG)
}
fn context() -> Context {
    Context {
        tap_frames: 2_880_000,
        path_json_bytes: 20,
        members: 10,
    }
}
fn pages() -> Vec<PageExpected> {
    vec![PageExpected::new(
        "main",
        1,
        1,
        &[
            "shell.qpcSync",
            "transport.command",
            "transport.stateChanged",
            "export.start",
            "task.updated",
        ],
    )]
}
fn stats(pair: Pair) -> Value {
    let table = page_links::table();
    let methods: BTreeMap<_, _> = table[&pair]
        .methods
        .keys()
        .map(|method| {
            (
                method.clone(),
                json!({"msgsIn":1,"bytesIn":80,"msgsOut":1,"bytesOut":70,"maxBytes":80}),
            )
        })
        .collect();
    json!({"sinceQpc":1,"byMethod":methods})
}
fn line(event: &str, fields: Value) -> Line {
    Line {
        file: "shell.0.jsonl".into(),
        number: 1,
        value: json!({"role":"shell","evt":event,"t":"2026-01-01T00:00:01.000+00:00","f":fields}),
    }
}
fn page_lines() -> Vec<Line> {
    vec![
        line(
            "window.opened",
            json!({"window":"main","kind":"main","engine":1}),
        ),
        line(
            "window.closed",
            json!({"window":"main","stats":stats(Pair::new("shell","page")),"missedNotifications":0}),
        ),
    ]
}
fn judge(lines: &[Line], pages: &[PageExpected]) -> Vec<Finding> {
    page_links::judge(lines, &[], pages, &context(), &wait())
        .unwrap()
        .0
        .findings
}
fn only(lines: &[Line], expected: &[PageExpected], code: &str) {
    let findings = judge(lines, expected);
    assert_eq!(
        findings
            .iter()
            .map(|finding| finding.code.as_str())
            .collect::<Vec<_>>(),
        [code],
        "{findings:?}"
    );
}
#[test]
fn good_page_end_passes_and_absent_counters_are_not_reported() {
    let lines = page_lines();
    assert!(judge(&lines, &pages()).is_empty());
    let read = page_links::read(&lines, &pages()).unwrap();
    let end = &read.ends[0];
    assert_eq!(end.uncounted_frames, None);
    assert_eq!(end.uncounted_bytes, None);
    assert_eq!(end.panicked_threads, None);
    assert_eq!(read.records[0]["missedNotifications"], 0);
    assert_eq!(read.records[0]["counterAvailability"], "not reported");
}
#[test]
fn missing_page_line_is_a_finding() {
    only(&page_lines()[..1], &pages(), "LINK_MISSING");
}
#[test]
fn extra_closed_or_replaced_end_is_one_finding() {
    for event in ["window.closed", "page.replaced"] {
        let mut lines = page_lines();
        let fields = if event == "window.closed" {
            json!({"window":"main","stats":stats(Pair::new("shell","page")),"missedNotifications":0})
        } else {
            json!({"view":"main:1","stats":stats(Pair::new("shell","page"))})
        };
        lines.push(line(event, fields));
        only(&lines, &pages(), "PAGE_END_COUNT");
    }
}
#[test]
fn expected_page_with_null_stats_is_a_finding() {
    let mut lines = page_lines();
    lines[1].value["f"]["stats"] = Value::Null;
    only(&lines, &pages(), "PAGE_STATS_NULL");
}
#[test]
fn unexpected_method_is_a_finding() {
    let mut lines = page_lines();
    let row = lines[1].value["f"]["stats"]["byMethod"]["shell.qpcSync"].clone();
    lines[1].value["f"]["stats"]["byMethod"]["bad.method"] = row;
    only(&lines, &pages(), "LINK_METHOD");
}
/// The slice page asks for its language and the document at its start, when core may not be there yet, and for the tasks
/// after each new link; the ids are the largest of a page.
#[test]
fn a_page_may_ask_core_how_things_are_and_get_a_coded_error() {
    let id = 9_007_199_254_740_991_u64;
    let answer = |code, params, detail: &str| {
        let error = json!({"code":code,"params":params,"englishDetail":detail});
        json!({"jsonrpc":"2.0","id":id,"error":{"code":1,"message":detail,"data":error}})
    };
    let gone = answer(
        "IPC_PEER_GONE",
        json!({"component":"core"}),
        "not sent: core was not reachable for 5000 ms: the pipe of core does not exist",
    );
    // A long path, and a file that core has kept under another name.
    let path = "p".repeat(600);
    let tracks =
        json!([{"id":"0".repeat(36),"name":"Track 1"},{"id":"0".repeat(36),"name":"Track 2"}]);
    let set_aside = json!({"reason":"altered","path":path,"keptAs":path,"detail":"d".repeat(200)});
    let snapshot = json!({"revision":id,"tracks":tracks,"setAside":set_aside});
    let progress = json!({"done":2_880_000,"total":2_880_000,"unit":"frames"});
    let time = "2026-01-01T00:00:00.000Z";
    let task = json!({"taskId":"0".repeat(36),"kind":"export","state":"completed","progress":progress,"startedAt":time,"endedAt":time});
    let link = json!({"state":"starting","error":gone["error"]["data"]});
    let link = json!({"jsonrpc":"2.0","method":"shell.coreLink","params":link});
    let limit = &page_links::table()[&Pair::new("shell", "page")].methods["shell.coreLink"];
    assert!(link.to_string().len() as u64 <= limit.ceiling(0, 0));
    for (method, message) in [
        ("task.list", gone.clone()),
        (
            "task.list",
            json!({"jsonrpc":"2.0","id":id,"result":{"tasks":vec![task; 3]}}),
        ),
        (
            "settings.get",
            json!({"jsonrpc":"2.0","id":id,"method":"settings.get","params":{"key":"ui.language"}}),
        ),
        ("settings.get", gone.clone()),
        ("doc.getSnapshot", gone),
        (
            "doc.getSnapshot",
            answer(
                "STORAGE_CORRUPT",
                json!({"path":path}),
                &format!("The journal is damaged: {}.", "d".repeat(200)),
            ),
        ),
        (
            "doc.getSnapshot",
            json!({"jsonrpc":"2.0","id":id,"result":snapshot}),
        ),
    ] {
        for pair in [Pair::new("shell", "page"), Pair::new("core", "shell")] {
            let limit = &page_links::table()[&pair].methods[method];
            let size = message.to_string().len() as u64;
            assert!(size <= limit.ceiling(600, 0), "{pair:?} {method} {size}");
            assert!(!limit.measured, "{pair:?}");
        }
    }
}
#[test]
fn a_play_or_an_export_may_be_refused_with_the_error_of_an_end_of_audio() {
    let id = 9_007_199_254_740_991_u64;
    // A long one: a start of audio failed, and then both calls of its cleanup, which the detail names in 120 bytes.
    let detail = "d".repeat(120);
    let params = json!({"role":"audio","call":"start waiter thread","os_error":1455});
    let error = json!({"code":"PROC_START_FAILED","params":params,"englishDetail":detail});
    let answer = json!({"jsonrpc":"2.0","id":id,"error":{"code":1,"message":detail,"data":error}});
    for pair in [
        Pair::new("shell", "page"),
        Pair::new("core", "shell"),
        Pair::new("core", "test"),
    ] {
        // The answer names no path.
        for method in ["transport.command", "export.start"] {
            let limit = &page_links::table()[&pair].methods[method];
            assert!(
                answer.to_string().len() as u64 <= limit.ceiling(0, 0),
                "{pair:?} {method}"
            );
        }
    }
}
#[test]
fn one_byte_above_ceiling_is_a_finding() {
    let mut lines = page_lines();
    let ceiling =
        page_links::table()[&Pair::new("shell", "page")].methods["export.start"].ceiling(20, 10);
    lines[1].value["f"]["stats"]["byMethod"]["export.start"]["maxBytes"] = json!(ceiling + 1);
    only(&lines, &pages(), "LINK_CEILING");
}
#[test]
fn each_required_method_must_be_carried() {
    for method in &pages()[0].required {
        let mut lines = page_lines();
        lines[1].value["f"]["stats"]["byMethod"]
            .as_object_mut()
            .unwrap()
            .remove(method);
        only(&lines, &pages(), "LINK_REQUIRED");
    }
}
#[test]
fn replacement_is_judged_even_when_last_closed_page_is_good() {
    let mut lines = page_lines();
    let mut replaced = lines[1].clone();
    replaced.value["evt"] = json!("page.replaced");
    replaced.value["f"] =
        json!({"view":"main:1","stats":stats(Pair::new("shell","page")),"reason":"rendererGone"});
    replaced.value["f"]["stats"]["byMethod"]["transport.stateChanged"]["maxBytes"] = json!(235);
    lines.insert(1, replaced);
    let mut expected = pages();
    let mut second = expected[0].clone();
    second.ordinal = 2;
    expected.push(second);
    only(&lines, &expected, "LINK_CEILING");
}
#[test]
fn many_small_messages_can_exceed_the_audio_share() {
    let mut lines = page_lines();
    lines[1].value["f"]["stats"]["byMethod"]["transport.stateChanged"]["bytesOut"] =
        json!(2_000_000);
    lines[1].value["f"]["stats"]["byMethod"]["transport.stateChanged"]["msgsOut"] = json!(25_000);
    only(&lines, &pages(), "LINK_BUDGET");
}
#[test]
fn each_page_uses_its_own_required_set_and_hears_of_the_link() {
    let carried = |methods: &[&str]| {
        let mut lines = page_lines();
        lines[1].value["f"]["stats"]["byMethod"]
            .as_object_mut()
            .unwrap()
            .retain(|method, _| methods.contains(&method.as_str()));
        lines
    };
    let expected = vec![PageExpected::new("main", 1, 1, &["shell.qpcSync"])];
    let lines = carried(&["shell.qpcSync", "shell.coreLink"]);
    assert!(judge(&lines, &expected).is_empty());
    // Whatever else a page needs, the shell has told it of the link.
    only(&carried(&["shell.qpcSync"]), &expected, "LINK_REQUIRED");
}
#[test]
fn identities_distinguish_windows_engines_and_reloads() {
    let ids = [("main", 1, 1), ("w2", 1, 1), ("main", 2, 1), ("main", 1, 2)]
        .map(|(window, engine, ordinal)| page_links::page_peer(window, engine, ordinal).unwrap());
    assert_eq!(
        ids.into_iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert!(page_links::page_peer("bad", 1, 1).is_err());
}
#[test]
fn core_shell_rule_is_unchanged_and_page_measurements_are_provisional() {
    let table = page_links::table();
    assert_eq!(
        table[&Pair::new("core", "shell")].required,
        utai_harness::verdict::table()[&Pair::new("core", "shell")].required
    );
    assert!(
        table[&Pair::new("shell", "page")]
            .methods
            .values()
            .all(|limit| !limit.measured)
    );
    assert!(
        !table[&Pair::new("shell", "page")]
            .methods
            .contains_key("session.hello")
    );
}

fn control() -> Vec<Finding> {
    page_links::CONTROL
        .iter()
        .map(|(link, end, method)| {
            let mut finding = Finding::new("LINK_CEILING", "control");
            finding.link = Some((*link).into());
            finding.end = Some((*end).into());
            finding.method = Some((*method).into());
            finding
        })
        .collect()
}
#[test]
fn leaking_control_needs_all_five_ends_once_and_no_other_reason() {
    let good = control();
    assert_eq!(page_links::assess_control(&good, true).status, Status::Pass);
    for index in 0..good.len() {
        let mut findings = good.clone();
        findings.remove(index);
        assert_eq!(
            page_links::assess_control(&findings, true).status,
            Status::Finding
        );
    }
    let mut findings = good.clone();
    findings.push(Finding::new("TAP_BITS", "wrong reason"));
    assert_eq!(
        page_links::assess_control(&findings, true).status,
        Status::Finding
    );
    let mut findings = good.clone();
    findings.push(good[0].clone());
    assert_eq!(
        page_links::assess_control(&findings, true).status,
        Status::Finding
    );
    assert_eq!(
        page_links::assess_control(&good, false).status,
        Status::Finding
    );
    assert_eq!(
        page_links::assess_control(&[], true).status,
        Status::Finding
    );
    let mut findings = good;
    let mut budget = Finding::new("LINK_BUDGET", "optional");
    budget.link = Some("core<->shell".into());
    findings.push(budget);
    assert_eq!(
        page_links::assess_control(&findings, true).status,
        Status::Pass
    );
}
#[test]
fn process_and_page_adapters_judge_the_complete_five_end_control() {
    let expected = page_links::expected_process_links(10, 20, 30, 40);
    let mut lines = Vec::new();
    for end in &expected {
        let peer = if end.pair.0 == end.end {
            &end.pair.1
        } else {
            &end.pair.0
        };
        lines.push(Line{file:format!("{}.0.jsonl",end.end),number:1,value:json!({"role":end.end,"evt":"link.stats","t":"2026-01-01T00:00:01.000+00:00","f":{"peer":peer,"peerPid":end.peer_pid,"stats":stats(end.pair.clone()),"uncountedFrames":0,"uncountedBytes":0,"unsentFrames":0,"inboundWaits":0,"discardedEvents":0,"panickedThreads":0}})});
    }
    lines.extend(page_lines());
    assert!(
        page_links::judge(&lines, &expected, &pages(), &context(), &wait())
            .unwrap()
            .0
            .findings
            .is_empty()
    );
    for (link, end, method) in page_links::CONTROL {
        let source = lines
            .iter_mut()
            .find(|line| {
                if *link == "page<->shell" {
                    line.value["evt"] == "window.closed"
                } else {
                    line.value["role"] == *end
                        && line.value["evt"] == "link.stats"
                        && Pair::new(end, line.value["f"]["peer"].as_str().unwrap()).name() == *link
                }
            })
            .unwrap();
        source.value["f"]["stats"]["byMethod"][method]["maxBytes"] = json!(20000);
    }
    let findings = page_links::judge(&lines, &expected, &pages(), &context(), &wait())
        .unwrap()
        .0
        .findings;
    assert_eq!(findings.len(), 5);
    assert_eq!(
        page_links::assess_control(&findings, true).status,
        Status::Pass
    );
}

#[test]
fn a_shell_has_told_the_guardian_that_it_was_ready_and_that_it_was_closed() {
    let expected = [page_links::expected_shell_session(30)];
    let session = |without: Option<&str>| {
        let mut stats = stats(Pair::new("guardian", "shell"));
        // A shell that nothing went wrong with reports neither of these.
        for method in ["shell.refused", "shell.rendererGone"]
            .into_iter()
            .chain(without)
        {
            stats["byMethod"].as_object_mut().unwrap().remove(method);
        }
        let fields = json!({"peer":"shell","peerPid":30,"stats":stats,"uncountedFrames":0,"uncountedBytes":0,"unsentFrames":0,"inboundWaits":0,"discardedEvents":0,"panickedThreads":0});
        Line {
            file: "guardian.0.jsonl".into(),
            number: 1,
            value: json!({"role":"guardian","evt":"link.stats","t":"2026-01-01T00:00:01.000+00:00","f":fields}),
        }
    };
    let findings = |lines: &[Line]| {
        page_links::judge(lines, &expected, &[], &context(), &wait())
            .unwrap()
            .0
            .findings
    };
    assert_eq!(findings(&[session(None)]), []);
    assert_eq!(findings(&[])[0].code, "LINK_MISSING");
    for method in [
        "session.hello",
        "session.heartbeat",
        "shell.pinCheck",
        "shell.ready",
        "session.done",
    ] {
        let found = findings(&[session(Some(method))]);
        assert_eq!(found.len(), 1, "{method}");
        assert_eq!(found[0].code, "LINK_REQUIRED");
        assert!(found[0].detail.contains(method), "{:?}", found[0]);
    }
}
#[test]
fn control_expectation_rejects_any_other_finding_or_finding_check() {
    use utai_drill_kit::Check;
    let findings = control();
    assert_eq!(
        page_links::assess_start_control(&findings, &[], true).status,
        Status::Pass
    );
    for code in ["STEP_FAILED", "EXPORT_OTHER_NAME"] {
        let mut extra = findings.clone();
        extra.push(Finding::new(code, "unexpected"));
        assert_eq!(
            page_links::assess_start_control(&extra, &[], true).status,
            Status::Finding
        );
        assert_eq!(
            page_links::assess_start_control(
                &findings,
                &[Check::new(code, Status::Finding, "unexpected")],
                true
            )
            .status,
            Status::Finding
        );
    }
}
#[test]
fn successful_activity_must_not_leave_the_guardian_alive() {
    use utai_drill_kit::app_judge::guardian_cleanup;
    assert_eq!(guardian_cleanup(true, false).status, Status::Pass);
    assert_eq!(guardian_cleanup(false, true).status, Status::Pass);
    assert_eq!(guardian_cleanup(true, true).status, Status::Finding);
}
#[test]
fn only_exact_duplicate_findings_are_removed() {
    use utai_drill_kit::app_judge::deduplicate;
    let first = Finding::new("STEP_FAILED", "first");
    let second = Finding::new("STEP_FAILED", "second");
    let mut link = Finding::new("LINK_MISSING", "missing");
    link.link = Some("core<->shell".into());
    let mut other = link.clone();
    other.link = Some("page<->shell".into());
    let mut findings = vec![
        first.clone(),
        second.clone(),
        link.clone(),
        other.clone(),
        first,
    ];
    deduplicate(&mut findings);
    assert_eq!(findings.len(), 4);
    assert!(findings.contains(&second) && findings.contains(&link) && findings.contains(&other));
}

#[test]
fn run_expectations_keep_control_exit_one_and_later_begin_failures() {
    use utai_drill_kit::app_judge::{run_summary, start_expectation};
    let control = json!({"exitCode":1,"checks":[{"code":"CONTROL_LEAK","result":"pass"}],"findings":[{"code":"LINK_CEILING"}]});
    assert!(start_expectation("control", &control));
    assert!(!start_expectation("plain", &control));
    let summary = run_summary(
        &[json!({"mode":"control","exitCode":1,"expectationMet":true})],
        "tauri",
    );
    assert_eq!(summary["expectationMet"], true);
    assert_eq!(summary["exitCode"], 1);
    for (first, expected) in [(0, 3), (4, 3), (1, 1)] {
        let summary = run_summary(
            &[
                json!({"exitCode":first,"expectationMet":true}),
                json!({"exitCode":3,"expectationMet":false}),
            ],
            "tauri",
        );
        assert_eq!(summary["exitCode"], expected);
        assert_eq!(summary["expectationMet"], false);
    }
    let skipped = run_summary(
        &[
            json!({"exitCode":1,"expectationMet":false}),
            json!({"exitCode":null,"expectationMet":false,"checks":[{"code":"START_SKIPPED","result":"could not judge"}]}),
        ],
        "tauri",
    );
    assert_eq!(skipped["starts"].as_array().unwrap().len(), 2);
    assert_eq!(skipped["expectationMet"], false);
}

#[test]
fn playing_failures_have_distinct_codes_and_retain_the_source_code() {
    use utai_drill_kit::app_judge::playing_failure;
    assert!(playing_failure(&[], "none").is_none());
    let line = Line {
        file: "audio.jsonl".into(),
        number: 7,
        value: json!({"evt":"stream.openFailed","code":"AUDIO_OUTPUT_UNAVAILABLE"}),
    };
    let check = playing_failure(&[line], "none").unwrap();
    assert_eq!(check.code, "SOUND_OPEN_FAILED");
    assert!(check.detail.contains("AUDIO_OUTPUT_UNAVAILABLE"));
    let check = playing_failure(&[], "IPC_PEER_GONE: peer ended").unwrap();
    assert_eq!(check.code, "PAGE_PLAY_FAILED");
    assert!(check.detail.contains("IPC_PEER_GONE"));
}

#[test]
fn plain_guardian_is_a_build_refusal_before_readiness() {
    use utai_drill_kit::app_judge::{diagnostic_build, start_exit};
    let lines = [Line {
        file: "guardian.jsonl".into(),
        number: 1,
        value: json!({"evt":"guardian.started","f":{"diagnostics":false}}),
    }];
    let checks = vec![diagnostic_build(&lines).unwrap()];
    assert_eq!(checks[0].code, "COULD_NOT_BEGIN");
    assert!(checks[0].detail.contains("--features diag"));
    assert!(!checks.iter().any(|check| check.code == "APP_NOT_READY"));
    assert_eq!(start_exit(&checks, &[]), 3);
    let mut good = lines.to_vec();
    good[0].value["f"]["diagnostics"] = json!(true);
    assert!(diagnostic_build(&good).is_none());
}

#[test]
fn readiness_allows_the_last_child_its_own_limit_and_reports_first_failure() {
    use utai_drill_kit::app_judge::{not_ready, readiness_limit_ms};
    use utai_harness::{plan::Program, run::startup_status};
    let mut programs: Vec<_> = ["core", "audio", "shell"]
        .into_iter()
        .map(|name| Program::new(format!("{name}.exe"), name, name))
        .collect();
    for (program, limit) in programs.iter_mut().zip([30_000, 30_000, 45_000]) {
        program.ready_timeout_ms = limit;
    }
    let make = |number, at, event, instance| Line {
        file: "guardian.jsonl".into(),
        number,
        value: json!({"atMs":at,"evt":event,"f":{"instance":instance,"diagnostics":true}}),
    };
    let mut lines = vec![
        make(1, 0, "guardian.started", "guardian"),
        make(2, 0, "proc.started", "core"),
        make(3, 1000, "proc.ready", "core"),
        make(4, 1000, "proc.started", "audio"),
        make(5, 2000, "proc.ready", "audio"),
        make(6, 2000, "proc.started", "shell"),
        make(7, 46_000, "proc.ready", "shell"),
    ];
    assert!(readiness_limit_ms(&programs) >= 30_000 + 30_000 + 45_000 + 15_000);
    assert!(lines.last().unwrap().value["atMs"].as_u64().unwrap() < readiness_limit_ms(&programs));
    assert!(startup_status(&programs, &lines, &BTreeMap::new(), false, &wait()).unwrap());
    lines.extend([
        make(8, 47_000, "proc.readyTimeout", "shell"),
        make(9, 47_001, "proc.ended", "audio"),
        make(10, 47_002, "proc.ended", "core"),
    ]);
    assert_eq!(
        not_ready(&programs, &lines, "timeout").numbers["child"],
        "shell"
    );
    lines[7].value["evt"] = json!("proc.ended");
    assert_eq!(
        not_ready(&programs, &lines, "ended").numbers["child"],
        "shell"
    );
}

#[test]
fn a_start_without_a_numeric_exit_is_missing_evidence() {
    use utai_drill_kit::app_judge::run_summary;
    for skipped in [
        json!({"exitCode":4}),
        json!({"exitCode":null}),
        json!({}),
        json!({"exitCode":"missing"}),
    ] {
        let summary = run_summary(
            &[json!({"exitCode":0,"expectationMet":true}), skipped],
            "tauri",
        );
        assert_eq!(summary["exitCode"], 4);
        assert_eq!(summary["expectationMet"], false);
    }
}

#[test]
fn run_sequence_persists_skips_and_stops_after_a_build_refusal() {
    use utai_drill_kit::application::{Mode, Outcome, run_starts};
    use utai_harness::run::{RunFolder, tests_parent};
    let modes = [Mode::Plain, Mode::Tapped, Mode::Control];
    for case in ["root occupied", "prelaunch refusal", "build refusal"] {
        let folder =
            RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &wait()).unwrap();
        let mut called = Vec::new();
        let summary = run_starts(&modes, &folder.media, "tauri", |mode| {
            called.push(mode);
            if case == "prelaunch refusal" && mode == Mode::Tapped {
                return Err("missing program".into());
            }
            let exit = if case == "build refusal" && mode == Mode::Tapped {
                3
            } else {
                0
            };
            Ok(Outcome {
                exit_code: exit,
                media: folder.media.clone(),
                root_empty: case != "root occupied",
                result: json!({"exitCode":exit,"checks":if exit==3 {json!([{"code":"COULD_NOT_BEGIN","result":"could not judge"}])}else{json!([])},"findings":[]}),
            })
        });
        let saved: Value =
            serde_json::from_str(&std::fs::read_to_string(folder.media.join("run.json")).unwrap())
                .unwrap();
        assert_eq!(saved, summary);
        let starts = summary["starts"].as_array().unwrap();
        assert_eq!(summary["expectationMet"], false);
        if case == "root occupied" {
            assert_eq!(called, [Mode::Plain]);
            assert_eq!(starts.len(), 3);
            assert_eq!(summary["exitCode"], 4);
            for skipped in &starts[1..] {
                assert_eq!(skipped["exitCode"], 4);
                assert_eq!(skipped["checks"][0]["code"], "START_SKIPPED");
            }
        } else {
            assert_eq!(called, [Mode::Plain, Mode::Tapped]);
            assert_eq!(starts.len(), 2);
            assert_eq!(summary["exitCode"], 3);
            assert_eq!(starts[1]["checks"][0]["code"], "COULD_NOT_BEGIN");
        }
    }
}
