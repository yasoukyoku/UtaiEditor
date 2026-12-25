// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use utai_harness::{
    Deadline,
    finding::Finding,
    logs::Line,
    verdict::{self, Context, ExpectedEnd, Pair},
};
use utai_protocol::types::MethodStats;

fn wait() -> Deadline {
    Deadline::after(
        "byte verdict",
        "all required link reports",
        Duration::from_secs(1),
    )
}
fn context() -> Context {
    Context {
        tap_frames: 480_000,
        path_json_bytes: 0,
        members: 2,
    }
}
fn expected(shell: bool) -> Vec<ExpectedEnd> {
    let mut expected = vec![
        ExpectedEnd::new("core", "audio", "core", 10),
        ExpectedEnd::new("core", "test", "core", 20),
        ExpectedEnd::new("guardian", "audio", "guardian", 10),
        ExpectedEnd::new("guardian", "core", "guardian", 30),
        ExpectedEnd::new("guardian", "test", "guardian", 20),
    ];
    if shell {
        expected.extend([
            ExpectedEnd::new("core", "shell", "core", 40),
            ExpectedEnd::new("core", "shell", "shell", 30),
        ]);
    }
    expected
}
fn lines(shell: bool) -> Vec<Line> {
    let table = verdict::table();
    expected(shell).iter().enumerate().map(|(index, expected)| {
        let peer = if expected.pair.0 == expected.end { &expected.pair.1 } else { &expected.pair.0 };
        let methods: BTreeMap<_, _> = table[&expected.pair].methods.keys().map(|name| (name.clone(), json!({"msgsIn":1,"bytesIn":80,"msgsOut":1,"bytesOut":70,"maxBytes":80}))).collect();
        Line { file: format!("{}.0.jsonl", expected.end), number: index + 1,
            value: json!({"role":expected.end,"evt":"link.stats","t":"2026-01-01T00:00:01.000+00:00","f":{"peer":peer,"peerPid":expected.peer_pid,"stats":{"sinceQpc":1,"byMethod":methods},
                "uncountedFrames":0,"uncountedBytes":0,"unsentFrames":0,"inboundWaits":0,"discardedEvents":0,"panickedThreads":0,"generation":3}}) }
    }).collect()
}
fn findings(lines: &[Line], expected: &[ExpectedEnd], context: &Context) -> Vec<Finding> {
    verdict::judge(
        &verdict::read(lines, expected),
        expected,
        &verdict::table(),
        context,
        &wait(),
    )
    .unwrap()
    .findings
}
fn codes_in(lines: &[Line], context: &Context) -> Vec<String> {
    findings(lines, &expected(false), context)
        .into_iter()
        .map(|f| f.code)
        .collect()
}
fn codes(lines: &[Line], shell: bool) -> Vec<String> {
    findings(lines, &expected(shell), &context())
        .into_iter()
        .map(|f| f.code)
        .collect()
}
// Lines of expected(false), in its order.
const CORE_AUDIO: usize = 0;
const GUARDIAN_TEST: usize = 4;
fn single(mutator: impl FnOnce(&mut Vec<Line>), code: &str) {
    let mut input = lines(false);
    mutator(&mut input);
    assert_eq!(codes(&input, false), [code]);
}
#[test]
fn complete_guardian_core_audio_and_shell_sets_pass_with_unknown_extra_fields() {
    assert!(codes(&lines(false), false).is_empty());
    assert!(codes(&lines(true), true).is_empty());
}
#[test]
fn removed_doubled_and_wrong_pid_lines_each_have_one_finding() {
    single(
        |v| {
            v.remove(0);
        },
        "LINK_MISSING",
    );
    single(|v| v.push(v[0].clone()), "LINK_DUPLICATE");
    single(|v| v[0].value["f"]["peerPid"] = 999.into(), "LINK_MISSING");
}
#[test]
fn unknown_pair_has_one_finding() {
    single(
        |v| v[0].value["f"]["peer"] = "other".into(),
        "LINK_UNKNOWN_PAIR",
    );
}
#[test]
fn every_missing_field_and_each_wrong_field_type_has_one_finding() {
    for key in [
        "peer",
        "peerPid",
        "stats",
        "uncountedFrames",
        "uncountedBytes",
        "unsentFrames",
        "inboundWaits",
        "discardedEvents",
        "panickedThreads",
    ] {
        single(
            |v| {
                v[0].value["f"].as_object_mut().unwrap().remove(key);
            },
            "LINK_FIELDS",
        );
        single(
            |v| v[0].value["f"][key] = json!(["wrong type"]),
            "LINK_FIELDS",
        );
    }
    single(
        |v| {
            v[0].value["f"]["stats"]["byMethod"]["session.hello"]["maxBytes"] =
                "not a number".into()
        },
        "LINK_FIELDS",
    );
}
#[test]
fn actual_unknown_name_and_bounded_unknown_and_protocol_rows_are_all_refused() {
    for method in ["new.audioPayload", "<unknown>", "<protocol>"] {
        single(
            |v| {
                v[0].value["f"]["stats"]["byMethod"][method] =
                    json!({"msgsIn":1,"bytesIn":1,"msgsOut":0,"bytesOut":0,"maxBytes":1})
            },
            "LINK_METHOD",
        );
    }
}
#[test]
fn exact_ceiling_passes_and_one_byte_more_is_found() {
    let mut input = lines(false);
    input[0].value["f"]["stats"]["byMethod"]["transport.stateChanged"]["maxBytes"] = 256.into();
    assert!(codes(&input, false).is_empty());
    input[0].value["f"]["stats"]["byMethod"]["transport.stateChanged"]["maxBytes"] = 257.into();
    assert_eq!(codes(&input, false), ["LINK_CEILING"]);
}
#[test]
fn uncounted_frames_bytes_and_panicked_threads_are_independent_findings() {
    for (key, code) in [
        ("uncountedFrames", "LINK_UNCOUNTED_FRAMES"),
        ("uncountedBytes", "LINK_UNCOUNTED_BYTES"),
        ("panickedThreads", "LINK_PANICKED_THREADS"),
    ] {
        single(|v| v[0].value["f"][key] = 1.into(), code);
    }
}

#[test]
fn invalid_stats_do_not_hide_a_nonzero_independent_counter() {
    let mut input = lines(false);
    input[0].value["f"]["stats"] = Value::Null;
    input[0].value["f"]["uncountedFrames"] = 1.into();
    assert_eq!(
        codes(&input, false),
        ["LINK_FIELDS", "LINK_UNCOUNTED_FRAMES"]
    );
}
#[test]
fn many_small_messages_exceed_budget_without_exceeding_any_ceiling() {
    single(
        |v| {
            v[0].value["f"]["stats"]["byMethod"]["transport.command"]["msgsIn"] = 100_000.into();
            v[0].value["f"]["stats"]["byMethod"]["transport.command"]["bytesIn"] = 8_000_000.into();
        },
        "LINK_BUDGET",
    );
}
fn with_paths_and_members() -> Context {
    Context {
        tap_frames: 480_000,
        path_json_bytes: 100,
        members: 3,
    }
}
#[test]
fn path_and_member_allowances_end_exactly_at_their_ceilings() {
    for (end, method, ceiling) in [
        (CORE_AUDIO, "export.run", 528 + 2 * 100),
        (GUARDIAN_TEST, "diag.jobMembers", 128 + 320 * 3),
    ] {
        let mut input = lines(false);
        input[end].value["f"]["stats"]["byMethod"][method]["maxBytes"] = ceiling.into();
        assert!(codes_in(&input, &with_paths_and_members()).is_empty());
        input[end].value["f"]["stats"]["byMethod"][method]["maxBytes"] = (ceiling + 1).into();
        assert_eq!(
            codes_in(&input, &with_paths_and_members()),
            ["LINK_CEILING"],
            "{method}"
        );
    }
}
#[test]
fn a_method_without_a_path_gets_no_path_allowance() {
    let mut input = lines(false);
    input[CORE_AUDIO].value["f"]["stats"]["byMethod"]["transport.stateChanged"]["maxBytes"] =
        (256 + 100).into();
    assert_eq!(
        codes_in(&input, &with_paths_and_members()),
        ["LINK_CEILING"]
    );
}
#[test]
fn the_budget_counts_both_directions_together() {
    // 192000 bytes for 480000 frames; each direction alone stays below, both together exceed it.
    let mut input = lines(false);
    let row = &mut input[CORE_AUDIO].value["f"]["stats"]["byMethod"]["transport.command"];
    *row = json!({"msgsIn":1000,"bytesIn":96_000,"msgsOut":1000,"bytesOut":96_000,"maxBytes":96});
    assert_eq!(codes(&input, false), ["LINK_BUDGET"]);
}
#[test]
fn zero_tap_frames_cannot_prove_a_budget() {
    let context = Context {
        tap_frames: 0,
        ..context()
    };
    assert_eq!(codes_in(&lines(false), &context), ["LINK_BUDGET_INPUT"]);
}
#[test]
fn a_caller_names_the_required_methods_of_its_own_run() {
    let mut expected = expected(false);
    expected[CORE_AUDIO].required = Some(BTreeSet::from(["export.progress".into()]));
    let mut input = lines(false);
    // Required by the table but not by this caller.
    input[CORE_AUDIO].value["f"]["stats"]["byMethod"]
        .as_object_mut()
        .unwrap()
        .remove("engine.loadProject");
    assert!(findings(&input, &expected, &context()).is_empty());
    input[CORE_AUDIO].value["f"]["stats"]["byMethod"]
        .as_object_mut()
        .unwrap()
        .remove("export.progress");
    let found = findings(&input, &expected, &context());
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].detail,
        "required methods counted no message: export.progress"
    );
}
#[test]
fn one_required_finding_names_every_missing_method() {
    let mut input = lines(false);
    input[CORE_AUDIO].value["f"]["stats"]["byMethod"] = json!({});
    let found = findings(&input, &expected(false), &context());
    assert_eq!(found.len(), 1);
    assert_eq!(
        found[0].detail,
        "required methods counted no message: engine.describe, engine.loadProject, export.finished, \
         export.run, session.hello, transport.command, transport.stateChanged"
    );
}
#[test]
fn empty_rows_removed_required_row_and_zero_count_required_row_each_have_one_finding() {
    single(
        |v| v[0].value["f"]["stats"]["byMethod"] = json!({}),
        "LINK_REQUIRED",
    );
    single(
        |v| {
            v[0].value["f"]["stats"]["byMethod"]
                .as_object_mut()
                .unwrap()
                .remove("engine.loadProject");
        },
        "LINK_REQUIRED",
    );
    single(
        |v| {
            v[0].value["f"]["stats"]["byMethod"]["engine.loadProject"] =
                json!({"msgsIn":0,"bytesIn":0,"msgsOut":0,"bytesOut":0,"maxBytes":0})
        },
        "LINK_REQUIRED",
    );
}
#[test]
fn shells_own_line_is_judged_and_cannot_replace_cores_required_line() {
    let mut input = lines(true);
    input.last_mut().unwrap().value["f"]["stats"]["byMethod"]["bad.method"] =
        json!({"msgsIn":1,"bytesIn":1,"msgsOut":0,"bytesOut":0,"maxBytes":1});
    assert_eq!(codes(&input, true), ["LINK_METHOD"]);
    let mut input = lines(true);
    input.remove(5);
    assert_eq!(codes(&input, true), ["LINK_MISSING"]);
}
#[test]
fn empty_input_or_empty_expectations_are_errors() {
    assert!(
        verdict::judge(
            &[],
            &expected(false),
            &verdict::table(),
            &context(),
            &wait()
        )
        .is_err()
    );
    assert!(
        verdict::judge(
            &verdict::read(&lines(false), &expected(false)),
            &[],
            &verdict::table(),
            &context(),
            &wait()
        )
        .is_err()
    );
}

#[test]
fn a_shell_link_cannot_be_configured_without_requiring_the_core_end() {
    let mut expected = expected(true);
    expected.remove(5);
    let error = verdict::judge(
        &verdict::read(&lines(true), &expected),
        &expected,
        &verdict::table(),
        &context(),
        &wait(),
    )
    .err()
    .unwrap();
    assert!(error.detail.contains("core end must be required"));
}
#[test]
fn an_independent_adapter_and_an_added_pair_use_the_same_rules_and_table() {
    let pair = Pair::new("third", "fourth");
    let mut table = verdict::table();
    let mut rule = table[&Pair::new("core", "audio")].clone();
    rule.methods.retain(|name, _| name == "session.hello");
    rule.required = BTreeSet::from(["session.hello".into()]);
    table.insert(pair.clone(), rule);
    let hello = |max_bytes| {
        BTreeMap::from([(
            "session.hello".into(),
            MethodStats {
                msgs_in: 1,
                bytes_in: 10,
                msgs_out: 1,
                bytes_out: 10,
                max_bytes,
            },
        )])
    };
    let expected = [ExpectedEnd {
        pair: pair.clone(),
        end: "third".into(),
        peer_pid: 1,
        required: None,
    }];
    let end = verdict::counted(pair.clone(), "third", 1, hello(600));
    let verdict = verdict::judge(&[end], &expected, &table, &context(), &wait()).unwrap();
    assert!(verdict.findings.is_empty());
    assert_eq!(
        verdict.rows[0]["method"],
        Value::String("session.hello".into())
    );
    let end = verdict::counted(pair, "third", 1, hello(601));
    let verdict = verdict::judge(&[end], &expected, &table, &context(), &wait()).unwrap();
    assert_eq!(
        verdict
            .findings
            .iter()
            .map(|f| f.code.as_str())
            .collect::<Vec<_>>(),
        ["LINK_CEILING"]
    );
}
#[test]
fn only_the_link_of_the_guardian_to_core_carries_what_core_hears() {
    let table = verdict::table();
    let stats = |method: &str, max_bytes| {
        let row = |bytes| MethodStats {
            msgs_in: 0,
            bytes_in: 0,
            msgs_out: 1,
            bytes_out: bytes,
            max_bytes: bytes,
        };
        BTreeMap::from([
            ("session.hello".into(), row(10)),
            (method.into(), row(max_bytes)),
        ])
    };
    for (method, bytes) in [
        ("proc.started", 304),
        ("proc.restarting", 288),
        ("proc.ended", 2048),
    ] {
        for (peer, codes) in [("core", vec![]), ("audio", vec!["LINK_METHOD"])] {
            let expected = [ExpectedEnd::new("guardian", peer, "guardian", 1)];
            let pair = Pair::new("guardian", peer);
            let mut stats = stats(method, bytes);
            if peer == "audio" {
                stats.insert("transport.stopAll".into(), stats["session.hello"].clone());
            }
            let end = verdict::counted(pair, "guardian", 1, stats);
            let verdict = verdict::judge(&[end], &expected, &table, &context(), &wait()).unwrap();
            let found: Vec<_> = verdict.findings.iter().map(|f| f.code.as_str()).collect();
            assert_eq!(found, codes, "{method} {peer}");
        }
    }
}
/// The guardian tells audio of the Stops of its report window with its first request, also if there was none, and core only
/// of one that no audio process took.
#[test]
fn audio_always_hears_of_the_stops_and_core_may() {
    let table = verdict::table();
    let row = MethodStats {
        msgs_in: 1,
        bytes_in: 160,
        msgs_out: 1,
        bytes_out: 160,
        max_bytes: 160,
    };
    for (peer, methods, codes) in [
        ("audio", vec!["session.hello", "transport.stopAll"], vec![]),
        ("audio", vec!["session.hello"], vec!["LINK_REQUIRED"]),
        ("core", vec!["session.hello", "transport.stopAll"], vec![]),
        ("core", vec!["session.hello"], vec![]),
        (
            "shell",
            vec!["session.hello", "transport.stopAll"],
            vec!["LINK_METHOD"],
        ),
    ] {
        let expected = [ExpectedEnd::new("guardian", peer, "guardian", 1)];
        let counts = methods.iter().map(|name| ((*name).into(), row.clone()));
        let pair = Pair::new("guardian", peer);
        let end = verdict::counted(pair, "guardian", 1, counts.collect());
        let verdict = verdict::judge(&[end], &expected, &table, &context(), &wait()).unwrap();
        let found: Vec<_> = verdict.findings.iter().map(|f| f.code.as_str()).collect();
        assert_eq!(found, codes, "{peer} {methods:?}");
    }
}
#[test]
fn only_core_and_audio_are_told_to_end() {
    let table = verdict::table();
    let row = MethodStats {
        msgs_in: 0,
        bytes_in: 0,
        msgs_out: 1,
        bytes_out: 128,
        max_bytes: 128,
    };
    for (peer, codes) in [
        ("core", vec![]),
        ("audio", vec![]),
        ("shell", vec!["LINK_METHOD"]),
    ] {
        let expected = [ExpectedEnd::new("guardian", peer, "guardian", 1)];
        let mut methods = vec!["session.hello", "session.shutdown"];
        if peer == "audio" {
            methods.push("transport.stopAll");
        }
        let methods = methods.into_iter().map(|name| (name.into(), row.clone()));
        let pair = Pair::new("guardian", peer);
        let end = verdict::counted(pair, "guardian", 1, methods.collect());
        let verdict = verdict::judge(&[end], &expected, &table, &context(), &wait()).unwrap();
        let found: Vec<_> = verdict.findings.iter().map(|f| f.code.as_str()).collect();
        assert_eq!(found, codes, "{peer}");
    }
}
/// The guardian writes the counts of a shell that has a link to it. A run whose shell has none is complete without them.
#[test]
fn the_link_of_a_shell_to_the_guardian_is_judged_when_there_is_one() {
    let table = verdict::table();
    let row = MethodStats {
        msgs_in: 1,
        bytes_in: 100,
        msgs_out: 0,
        bytes_out: 0,
        max_bytes: 100,
    };
    for (method, codes) in [
        ("session.heartbeat", vec![]),
        ("session.done", vec![]),
        ("shell.ready", vec![]),
        ("shell.pinCheck", vec![]),
        ("shell.refused", vec![]),
        ("shell.rendererGone", vec![]),
        ("proc.ended", vec![]),
        ("shell.windows", vec![]),
        ("shell.windowsBefore", vec![]),
        ("proc.started", vec!["LINK_METHOD"]),
    ] {
        // Only the link of core is expected.
        let expected = [ExpectedEnd::new("guardian", "core", "guardian", 1)];
        let ends =
            [("core", 1, "session.hello"), ("shell", 2, method)].map(|(peer, pid, method)| {
                let methods = ["session.hello", method].map(|name| (name.into(), row.clone()));
                verdict::counted(Pair::new("guardian", peer), "guardian", pid, methods.into())
            });
        let verdict = verdict::judge(&ends, &expected, &table, &context(), &wait()).unwrap();
        let found: Vec<_> = verdict.findings.iter().map(|f| f.code.as_str()).collect();
        assert_eq!(found, codes, "{method}");
    }
}
/// Core refuses a client while audio stays off, and never sends that answer to audio.
#[test]
fn only_the_links_of_clients_have_room_for_a_refusal_which_is_not_measured() {
    let table = verdict::table();
    let limit = |a: &str, b: &str, method: &str| {
        let limit = &table[&Pair::new(a, b)].methods[method];
        (limit.base, limit.measured)
    };
    assert_eq!(limit("core", "audio", "transport.command"), (208, true));
    // Raised above what was measured for them.
    for (method, base) in [("transport.command", 208), ("export.start", 304)] {
        assert!(base < verdict::REFUSAL_BASE);
        assert_eq!(
            limit("core", "test", method),
            (verdict::REFUSAL_BASE, false)
        );
        assert_eq!(
            limit("core", "shell", method),
            (verdict::REFUSAL_BASE, false)
        );
    }
    // The rows that are not raised keep what was measured.
    assert_eq!(limit("core", "test", "task.updated"), (592, true));
}
