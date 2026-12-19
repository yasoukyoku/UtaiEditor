// SPDX-License-Identifier: GPL-3.0-or-later
use utai_drill_kit::{
    Status,
    desktop::{self, Window},
};
fn good() -> Vec<Window> {
    (0..3)
        .map(|_| Window {
            desktop: "hidden".into(),
            class: "shell-class".into(),
            title: "UtaiEditor".into(),
            pid: 4,
            visible: true,
        })
        .collect()
}
fn bad(windows: &[Window], members: &[(u32, String)], code: &str) {
    let checks = desktop::judge(windows, members, 4, 3, "hidden", "own");
    let bad: Vec<_> = checks
        .iter()
        .filter(|check| check.status != Status::Pass)
        .map(|check| check.code)
        .collect();
    assert_eq!(bad, [code]);
}
#[test]
fn hidden_shell_windows_pass() {
    assert!(
        desktop::judge(&good(), &[(4, "utai-ui.exe".into())], 4, 3, "hidden", "own")
            .iter()
            .all(|check| check.status == Status::Pass)
    );
}
#[test]
fn every_console_class_is_a_finding_on_either_desktop() {
    for class in [
        "ConsoleWindowClass",
        "PseudoConsoleWindow",
        "CASCADIA_HOSTING_WINDOW_CLASS",
    ] {
        for desktop in ["hidden", "own"] {
            let mut windows = good();
            windows.push(Window {
                desktop: desktop.into(),
                class: class.into(),
                title: String::new(),
                pid: 5,
                visible: false,
            });
            bad(
                &windows,
                &[(4, "utai-ui.exe".into()), (5, "test-child.exe".into())],
                "WINDOW_CONSOLE",
            );
        }
    }
}
#[test]
fn open_console_member_is_a_finding_even_without_a_window() {
    bad(
        &good(),
        &[(4, "utai-ui.exe".into()), (5, "OpenConsole.exe".into())],
        "WINDOW_CONSOLE",
    );
}
#[test]
fn visible_member_window_on_own_desktop_is_a_finding() {
    let mut windows = good();
    windows.push(Window {
        desktop: "own".into(),
        class: "other".into(),
        title: String::new(),
        pid: 5,
        visible: true,
    });
    bad(
        &windows,
        &[(4, "utai-ui.exe".into()), (5, "helper.exe".into())],
        "WINDOW_VISIBLE_DESKTOP",
    );
}
#[test]
fn shell_window_count_is_exact_and_empty_is_no_pass() {
    let mut windows = good();
    windows.pop();
    bad(&windows, &[(4, "utai-ui.exe".into())], "WINDOW_SHELL_COUNT");
    bad(&[], &[(4, "utai-ui.exe".into())], "WINDOW_SHELL_COUNT");
    let mut windows = good();
    windows.push(windows[0].clone());
    bad(&windows, &[(4, "utai-ui.exe".into())], "WINDOW_SHELL_COUNT");
}
#[test]
fn windows_outside_job_are_not_judged() {
    let mut windows = good();
    windows.push(Window {
        desktop: "own".into(),
        class: "PseudoConsoleWindow".into(),
        title: String::new(),
        pid: 99,
        visible: true,
    });
    assert!(
        desktop::judge(
            &windows,
            &[(4, "utai-ui.exe".into())],
            4,
            3,
            "hidden",
            "own"
        )
        .iter()
        .all(|check| check.status == Status::Pass)
    );
}

#[test]
fn persisted_window_evidence_omits_outsiders_and_unrelated_titles() {
    let mut windows = good();
    windows.push(Window {
        desktop: "own".into(),
        class: "other".into(),
        title: "unrelated title".into(),
        pid: 99,
        visible: true,
    });
    windows.push(Window {
        desktop: "hidden".into(),
        class: "ConsoleWindowClass".into(),
        title: "command title".into(),
        pid: 5,
        visible: true,
    });
    let records = desktop::records(
        &windows,
        &[(4, "utai-ui.exe".into()), (5, "test-child.exe".into())],
    );
    assert_eq!(records.len(), 4);
    assert_eq!(records[0]["title"], "UtaiEditor");
    assert_eq!(records[3]["title"], "<other-title>");
    let text = serde_json::to_string(&records).unwrap();
    assert!(!text.contains("unrelated title") && !text.contains("command title"));
}
#[test]
fn vanished_window_is_skipped_only_for_the_stale_handle_error() {
    use utai_drill_kit::desktop::stale_window;
    assert!(stale_window(Some(1400), true));
    assert!(!stale_window(Some(1400), false));
    assert!(!stale_window(Some(5), true));
    assert!(!stale_window(None, true));
}

#[test]
fn hidden_shell_visibility_title_and_desktop_have_isolated_count_controls() {
    for case in ["invisible", "title", "own"] {
        let mut windows = good();
        match case {
            "invisible" => windows[0].visible = false,
            "title" => windows[0].title = "Other title".into(),
            _ => {
                windows[0].visible = false;
                windows[0].desktop = "own".into();
            }
        }
        bad(&windows, &[(4, "utai-ui.exe".into())], "WINDOW_SHELL_COUNT");
    }
    for (expected, hidden, own) in [(0, "hidden", "own"), (3, "hidden", "hidden")] {
        let checks = desktop::judge(
            &good(),
            &[(4, "utai-ui.exe".into())],
            4,
            expected,
            hidden,
            own,
        );
        assert_eq!(
            checks
                .iter()
                .filter(|check| check.status != Status::Pass)
                .map(|check| check.code)
                .collect::<Vec<_>>(),
            ["WINDOW_SHELL_COUNT"]
        );
    }
}
