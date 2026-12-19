// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::json;
use utai_drill_kit::{Status, app_judge, desktop::Window, processes::Process};
use utai_harness::{logs::Line, wav::Wav};

#[test]
fn page_readings_have_one_change_controls_for_each_expected_state() {
    let total = utai_harness::smoke::DEFAULT_FRAMES;
    for (code, good, bad) in [
        ("PAGE_PLAYING", "playing at frame 12".to_string(), "unknown"),
        (
            "ENGINE_PAGE_PLAYING",
            "playing at frame 12".into(),
            "stopped at frame 0",
        ),
        (
            "PAGE_STOPPED",
            "stopped at frame 0".into(),
            "stopped at frame 1",
        ),
        (
            "PAGE_EXPORT",
            format!("export completed {total}/{total}"),
            "export running 0/1",
        ),
        ("PAGE_FAILURE", "none".into(), "IPC_PEER_GONE: gone"),
    ] {
        assert_eq!(app_judge::page_reading(code, &good).status, Status::Pass);
        let check = app_judge::page_reading(code, bad);
        assert_eq!((check.code, check.status), (code, Status::Finding));
    }
}

#[test]
fn page_window_ids_and_engine_image_location_have_isolated_controls() {
    let mut ids = std::collections::BTreeSet::from(["main".into(), "w2".into(), "w3".into()]);
    assert_eq!(app_judge::page_windows(&ids).status, Status::Pass);
    ids.remove("w3");
    assert_eq!(app_judge::page_windows(&ids).status, Status::Finding);
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).to_string_lossy();
    let runtime = format!("{root}/app/runtime");
    let mut tree = vec![Process {
        pid: 8,
        parent: 4,
        start: Ok(12),
        name: "msedgewebview2.exe".into(),
        image: Ok(format!("{runtime}/msedgewebview2.exe")),
    }];
    assert_eq!(
        app_judge::engine_images(&tree, &runtime, &root).status,
        Status::Pass
    );
    tree[0].image = Ok(format!("{root}/elsewhere/msedgewebview2.exe"));
    assert_eq!(
        app_judge::engine_images(&tree, &runtime, &root).status,
        Status::Finding
    );
}

#[test]
fn tap_export_comparison_and_ended_windows_have_isolated_controls() {
    let tap = Wav {
        rate: 48000,
        bits: vec![1, 2, 3, 4],
    };
    let mut export = Wav {
        rate: 48000,
        bits: vec![1, 2, 3, 4, 5, 6],
    };
    assert_eq!(app_judge::tap_export(&tap, &export).status, Status::Pass);
    export.bits[1] = 99;
    assert_eq!(app_judge::tap_export(&tap, &export).status, Status::Finding);
    assert_eq!(app_judge::windows_ended(&[], 4).status, Status::Pass);
    let window = Window {
        desktop: "hidden".into(),
        pid: 4,
        class: "shell".into(),
        title: "UtaiEditor".into(),
        visible: false,
    };
    assert_eq!(
        app_judge::windows_ended(&[window], 4).status,
        Status::Finding
    );
}

#[test]
fn renderer_window_identity_includes_handle_id_and_kind() {
    let handles = vec!["123".into()];
    let old = utai_drill_kit::readings::window("main main {}").unwrap();
    assert_eq!(
        app_judge::window_handle(&handles, &handles, &old, &old).status,
        Status::Pass
    );
    assert_eq!(
        app_judge::window_handle(&handles, &["124".into()], &old, &old).status,
        Status::Finding
    );
    for text in ["w2 main {}", "main slice {}"] {
        let new = utai_drill_kit::readings::window(text).unwrap();
        let check = app_judge::window_handle(&handles, &handles, &old, &new);
        assert_eq!(
            (check.code, check.status),
            ("ENGINE_WINDOW_HANDLE", Status::Finding)
        );
    }
}

#[test]
fn shell_loss_events_are_findings_only_before_the_ending() {
    for (event, kind) in [
        ("core.lost", ""),
        ("core.notSent", ""),
        ("page.batchesLost", ""),
        ("page.messageDropped", ""),
        ("page.notReached", ""),
        ("shell.rendererGone", "browserProcessExited"),
        ("shell.rendererGone", "renderProcessExited"),
    ] {
        let mut line = Line {
            file: "shell.jsonl".into(),
            number: 1,
            value: json!({"t":"2026-01-01T00:00:01.000+00:00","evt":event,"lvl":"info","role":"shell","f":{"kind":kind}}),
        };
        let ending = utai_harness::verdict::timestamp_ms("2026-01-01T00:00:02.000+00:00").unwrap()
            - 62_135_596_800_000;
        let findings = app_judge::events(&[line.clone()], ending);
        assert_eq!(
            findings
                .iter()
                .map(|finding| finding.code.as_str())
                .collect::<Vec<_>>(),
            ["SHELL_LINK_LOSS"]
        );
        line.value["t"] = json!("2026-01-01T00:00:03.000+00:00");
        assert!(app_judge::events(&[line], ending).is_empty());
    }
}
