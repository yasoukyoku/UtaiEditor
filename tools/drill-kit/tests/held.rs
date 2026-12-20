// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::json;
use utai_drill_kit::{Status, held};
use utai_harness::logs::Line;
fn line(event: &str, fields: serde_json::Value) -> Line {
    Line {
        file: "shell.0.jsonl".into(),
        number: 1,
        value: json!({"role":"shell","evt":event,"f":fields}),
    }
}
fn good(reload: bool) -> Vec<Line> {
    let mut lines = vec![
        line("page.heldDropped", json!({"view":"w2:1","count":1})),
        line(
            "link.stats",
            json!({"peer":"core","peerPid":20,"generation":2,"stats":{"sinceQpc":1,"byMethod":{"transport.command":{"msgsOut":1,"bytesOut":84,"msgsIn":1,"bytesIn":80,"maxBytes":84}}}}),
        ),
    ];
    if reload {
        lines.push(line(
            "shell.rendererGone",
            json!({"windowId":"w2","kind":"renderProcessExited","action":"reload"}),
        ));
        lines.push(line(
            "page.replaced",
            json!({"view":"w2:1","stats":{"byMethod":{"transport.command":{"msgsIn":1}}}}),
        ));
    } else {
        lines.push(line(
            "window.closed",
            json!({"window":"w2","stats":{"byMethod":{"transport.command":{"msgsIn":1}}},"missedNotifications":0}),
        ));
    }
    lines
}
fn only(lines: &[Line], reload: bool, code: &str) {
    let checks = held::judge(lines, reload, Some(1_000_000_000));
    assert_eq!(
        checks
            .iter()
            .filter(|check| check.status != Status::Pass)
            .map(|check| check.code)
            .collect::<Vec<_>>(),
        [code]
    );
}
#[test]
fn held_close_and_reload_drop_one_request_and_new_connection_has_only_main() {
    for reload in [false, true] {
        assert!(
            held::judge(&good(reload), reload, Some(1_000_000_000))
                .iter()
                .all(|check| check.status == Status::Pass)
        );
    }
}
#[test]
fn held_page_count_two_and_missing_drop_are_findings() {
    for reload in [false, true] {
        let mut lines = good(reload);
        lines[0].value["f"]["count"] = json!(2);
        only(&lines, reload, "HELD_DROPPED");
        let mut lines = good(reload);
        lines.remove(0);
        only(&lines, reload, "HELD_DROPPED");
    }
}
#[test]
fn changed_reload_action_and_missing_replaced_page_are_findings() {
    let mut lines = good(true);
    lines[2].value["f"]["action"] = json!("none");
    only(&lines, true, "HELD_RELOAD_ACTION");
    let mut lines = good(true);
    lines.pop();
    only(&lines, true, "HELD_REPLACED");
}
#[test]
fn two_commands_on_new_core_connection_are_a_finding() {
    let mut lines = good(false);
    lines[1].value["f"]["stats"]["byMethod"]["transport.command"]["msgsOut"] = json!(2);
    only(&lines, false, "HELD_NEW_COMMAND");
}
#[test]
fn missing_close_and_wrong_new_generation_are_findings() {
    let mut lines = good(false);
    lines.pop();
    only(&lines, false, "HELD_CLOSED");
    let mut lines = good(false);
    lines[1].value["f"]["generation"] = json!(1);
    only(&lines, false, "HELD_NEW_COMMAND");
}
#[test]
fn four_seconds_passes_and_more_or_missing_time_cannot_be_judged() {
    assert!(
        held::judge(&good(true), true, Some(4_000_000_000))
            .iter()
            .all(|check| check.status == Status::Pass)
    );
    for elapsed in [None, Some(4_000_000_001)] {
        let checks = held::judge(&good(true), true, elapsed);
        assert_eq!(checks.len(), 1);
        assert_eq!(
            (checks[0].code, checks[0].status),
            ("HELD_TIME", Status::CouldNotJudge)
        );
    }
}
#[test]
fn failure_within_four_seconds_is_an_answer_and_later_cannot_be_judged() {
    assert!(held::answered("none", 1_000_000_000).is_none());
    let early = held::answered("IPC_PEER_GONE refused", 300_000_000).unwrap();
    assert_eq!(
        (early.code, early.status),
        ("HELD_ANSWERED", Status::Finding)
    );
    let edge = held::answered("IPC_PEER_GONE refused", 4_000_000_000).unwrap();
    assert_eq!((edge.code, edge.status), ("HELD_ANSWERED", Status::Finding));
    for late in [4_000_000_001, 5_200_000_000, -1] {
        let check = held::answered(
            "IPC_PEER_GONE not sent: core was not reachable for 5000 ms",
            late,
        )
        .unwrap();
        assert_eq!(
            (check.code, check.status),
            ("HELD_REQUEST_SENT", Status::CouldNotJudge)
        );
    }
}
#[test]
fn request_absent_from_the_old_page_end_cannot_be_judged() {
    for reload in [false, true] {
        for counts in [json!({}), json!({"transport.command":{"msgsIn":0}})] {
            let mut lines = good(reload);
            let end = lines.last_mut().unwrap();
            end.value["f"]["stats"]["byMethod"] = counts;
            lines.remove(0);
            let checks = held::judge(&lines, reload, Some(1_000_000_000));
            assert_eq!(checks.len(), 1);
            assert_eq!(
                (checks[0].code, checks[0].status),
                ("HELD_REQUEST_SENT", Status::CouldNotJudge)
            );
        }
    }
}

#[test]
fn electron_held_pages_drop_the_old_request() {
    for reload in [false, true] {
        let mut lines = good(reload);
        if reload {
            lines[2].value["f"]["reason"] = json!("terminated");
            lines[2].value["f"]["exitCode"] = json!("0x00000001");
        }
        lines.insert(0, line("window.opened", json!({"window":"w2","engine":1})));
        assert!(
            held::judge(&lines, reload, Some(1_000_000_000))
                .iter()
                .all(|check| check.status == Status::Pass)
        );
    }
}
