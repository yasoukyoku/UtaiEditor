// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::json;
use utai_drill_kit::{Status, engine};
use utai_harness::logs::Line;
fn line(role: &str, event: &str, fields: serde_json::Value) -> Line {
    Line {
        file: format!("{role}.0.jsonl"),
        number: 1,
        value: json!({"t":"2026-01-01T00:00:01.000+00:00","role":role,"evt":event,"f":fields}),
    }
}
fn good() -> Vec<Line> {
    let mut lines = Vec::new();
    for index in 1..=4 {
        lines.push(line("shell","page.replaced",json!({"view":format!("main:{index}"),"stats":{"sinceQpc":1,"byMethod":{"shell.qpcSync":{"msgsIn":1,"bytesIn":94,"msgsOut":1,"bytesOut":94,"maxBytes":94}}}})));
        lines.push(line("shell","shell.rendererGone",json!({"windowId":"main","kind":"browserProcessExited","reason":"terminated","exitCode":"0x00000001","action":if index<4{"recreate"}else{"none"}})));
    }
    lines.push(line(
        "shell",
        "shell.failed",
        json!({"error":{"code":"SHELL_WINDOW_FAILED"}}),
    ));
    lines.push(line(
        "shell",
        "link.stats",
        json!({"peer":"core","peerPid":10}),
    ));
    lines.push(line(
        "guardian",
        "proc.ended",
        json!({"pid":20,"exitCode":"0x00000001"}),
    ));
    lines.push(line(
        "core",
        "link.stats",
        json!({"peer":"shell","peerPid":20}),
    ));
    lines
}
fn only(lines: &[Line], code: &str) {
    let bad: Vec<_> = engine::judge_browser(lines, 20, 10)
        .into_iter()
        .filter(|check| check.status != Status::Pass)
        .map(|check| check.code)
        .collect();
    assert_eq!(bad, [code]);
}
#[test]
fn browser_refusal_counts_after_failure_and_core_end_pass() {
    assert!(
        engine::judge_browser(&good(), 20, 10)
            .iter()
            .all(|check| check.status == Status::Pass)
    );
}
#[test]
fn no_shell_counts_after_failure_is_a_finding() {
    let mut lines = good();
    lines.retain(|line| !(line.value["role"] == "shell" && line.value["evt"] == "link.stats"));
    only(&lines, "ENGINE_FINAL_STATS");
}
#[test]
fn counts_only_before_failure_are_not_enough() {
    let mut lines = good();
    let at = lines
        .iter()
        .position(|line| line.value["role"] == "shell" && line.value["evt"] == "link.stats")
        .unwrap();
    let stats = lines.remove(at);
    lines.insert(0, stats);
    only(&lines, "ENGINE_FINAL_STATS");
}
#[test]
fn refusal_and_its_counts_must_follow_the_fourth_loss() {
    let mut lines = good();
    let failed = lines
        .iter()
        .position(|line| line.value["evt"] == "shell.failed")
        .unwrap();
    let line = lines.remove(failed);
    let last_loss = lines
        .iter()
        .rposition(|line| line.value["evt"] == "shell.rendererGone")
        .unwrap();
    lines.insert(last_loss, line);
    only(&lines, "ENGINE_FINAL_STATS");
}
#[test]
fn refusal_exit_zero_is_a_finding() {
    let mut lines = good();
    lines
        .iter_mut()
        .find(|line| line.value["evt"] == "proc.ended")
        .unwrap()
        .value["f"]["exitCode"] = json!("0x00000000");
    only(&lines, "ENGINE_REFUSAL_EXIT");
}
#[test]
fn three_browser_losses_are_not_the_case() {
    let mut lines = good();
    let at = lines
        .iter()
        .rposition(|line| line.value["evt"] == "shell.rendererGone")
        .unwrap();
    lines.remove(at);
    only(&lines, "ENGINE_LOSS_COUNT");
}
#[test]
fn fourth_recreation_is_a_finding() {
    let mut lines = good();
    lines
        .iter_mut()
        .rfind(|line| line.value["evt"] == "shell.rendererGone")
        .unwrap()
        .value["f"]["action"] = json!("recreate");
    only(&lines, "ENGINE_RESTART_ACTION");
}
#[test]
fn core_must_report_its_end() {
    let mut lines = good();
    lines.retain(|line| !(line.value["role"] == "core" && line.value["evt"] == "link.stats"));
    only(&lines, "ENGINE_CORE_STATS");
}
#[test]
fn all_losses_must_fit_the_restart_window() {
    let mut lines = good();
    lines
        .iter_mut()
        .rfind(|line| line.value["evt"] == "shell.rendererGone")
        .unwrap()
        .value["t"] = json!("2026-01-01T00:05:02.000+00:00");
    only(&lines, "ENGINE_LOSS_WINDOW");
}
#[test]
fn command_line_query_keeps_only_engine_type() {
    assert_eq!(
        engine::command_type("program --type=renderer --other=path"),
        Some("renderer".into())
    );
    assert_eq!(engine::command_type("\"program with spaces\" --flag"), None);
    assert_eq!(
        engine::command_type("program \"--type=gpu-process\""),
        Some("gpu-process".into())
    );
    assert_eq!(
        engine::command_type("program --type=unrecognized"),
        Some("other".into())
    );
}
#[test]
fn an_ordinary_build_must_not_report_a_leak_flag() {
    let mut lines = vec![line("audio", "audio.started", json!({"diag":true}))];
    assert_eq!(
        utai_drill_kit::app_judge::ordinary_audio(&lines).status,
        Status::Pass
    );
    for flag in [json!(true), json!(false)] {
        lines[0].value["f"]["leakSamples"] = flag;
        assert_eq!(
            utai_drill_kit::app_judge::ordinary_audio(&lines).status,
            Status::Finding
        );
    }
}

fn renderer() -> Vec<Line> {
    vec![
        line(
            "shell",
            "shell.rendererGone",
            json!({"windowId":"main","kind":"renderProcessExited","action":"reload"}),
        ),
        line(
            "shell",
            "page.replaced",
            json!({"view":"main:1","stats":{}}),
        ),
        line(
            "shell",
            "window.closed",
            json!({"window":"main","stats":{},"missedNotifications":0}),
        ),
        line("shell", "link.stats", json!({"peerPid":10})),
        line("core", "link.stats", json!({"peerPid":20})),
        line(
            "guardian",
            "proc.ended",
            json!({"pid":20,"exitCode":"0x00000000"}),
        ),
    ]
}
#[test]
fn renderer_reload_has_two_page_ends_and_orderly_counts() {
    assert!(
        engine::judge_renderer(&renderer(), 20, 10)
            .iter()
            .all(|check| check.status == Status::Pass)
    );
}
#[test]
fn renderer_action_and_missing_replaced_page_are_independent_controls() {
    for (case, code) in [
        ("action", "RENDERER_ACTION"),
        ("replacement", "RENDERER_REPLACED"),
    ] {
        let mut lines = renderer();
        if case == "action" {
            lines[0].value["f"]["action"] = json!("recreate");
        } else {
            lines.retain(|line| line.value["evt"] != "page.replaced");
        }
        assert_eq!(
            engine::judge_renderer(&lines, 20, 10)
                .into_iter()
                .filter(|check| check.status != Status::Pass)
                .map(|check| check.code)
                .collect::<Vec<_>>(),
            [code]
        );
    }
}

#[test]
fn renderer_closed_exit_and_counts_have_one_change_controls() {
    for (case, code) in [
        ("closed", "RENDERER_CLOSED"),
        ("exit", "RENDERER_EXIT"),
        ("counts", "RENDERER_COUNTS"),
    ] {
        let mut lines = renderer();
        match case {
            "closed" => lines.retain(|line| line.value["evt"] != "window.closed"),
            "exit" => lines.last_mut().unwrap().value["f"]["exitCode"] = json!("0x00000001"),
            _ => lines.retain(|line| {
                !(line.value["evt"] == "link.stats" && line.value["role"] == "core")
            }),
        }
        assert_eq!(
            engine::judge_renderer(&lines, 20, 10)
                .into_iter()
                .filter(|check| check.status != Status::Pass)
                .map(|check| check.code)
                .collect::<Vec<_>>(),
            [code]
        );
    }
}
