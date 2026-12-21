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
    let shell = utai_drill_kit::processes::Identity { pid: 4, start: 10 };
    let mut tree = vec![Process {
        pid: 8,
        parent: 4,
        start: Ok(12),
        name: "msedgewebview2.exe".into(),
        image: Ok(format!("{runtime}/msedgewebview2.exe")),
    }];
    assert_eq!(
        app_judge::engine_images(&tree, shell, "msedgewebview2.exe", &runtime, &root).status,
        Status::Pass
    );
    tree[0].image = Ok(format!("{root}/elsewhere/msedgewebview2.exe"));
    assert_eq!(
        app_judge::engine_images(&tree, shell, "msedgewebview2.exe", &runtime, &root).status,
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
fn renderer_window_identity_includes_handle_id_kind_and_parameters() {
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
    for text in ["w2 main {}", "main slice {}", "main main {\"from\":\"w2\"}"] {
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

#[test]
fn engine_images_require_helpers_in_the_bundled_folder() {
    let root = env!("CARGO_TARGET_TMPDIR");
    let runtime = format!("{root}/app/{}/electron", env!("CARGO_PKG_VERSION"));
    let shell = utai_drill_kit::processes::Identity { pid: 4, start: 14 };
    let mut tree: Vec<_> = (4..=8)
        .map(|pid| Process {
            pid,
            parent: if pid == 4 { 1 } else { 4 },
            start: Ok(10 + u64::from(pid)),
            name: "utai-ui.exe".into(),
            image: Ok(format!("{runtime}/utai-ui.exe")),
        })
        .collect();
    let judge = |tree: &[Process], image: &str| {
        app_judge::engine_images(tree, shell, image, &runtime, root)
    };
    let pass = judge(&tree, "utai-ui.exe");
    assert_eq!((pass.code, pass.status), ("ENGINE_IMAGES", Status::Pass));
    assert!(pass.detail.contains('4'));
    for image in ["utai-ui.exe", "msedgewebview2.exe"] {
        let empty = judge(&tree[..1], image);
        assert_eq!(
            (empty.code, empty.status),
            ("ENGINE_IMAGES", Status::Finding)
        );
    }
    tree[1].image = Ok(format!("{root}/elsewhere/utai-ui.exe"));
    let misplaced = judge(&tree, "utai-ui.exe");
    assert_eq!(
        (misplaced.code, misplaced.status),
        ("ENGINE_IMAGES", Status::Finding)
    );
}

#[test]
fn electron_pins_require_matching_engine_versions_and_folders() {
    use utai_drill_kit::application::PinRule;
    let root = env!("CARGO_TARGET_TMPDIR");
    let data = "webview/electron-45";
    let rule = PinRule::DataFolder {
        user_data: data.into(),
    };
    let report = Line {
        file: "shell.0.jsonl".into(),
        number: 1,
        value: json!({"role":"shell","evt":"shell.pinCheck","f":{
            "ok":true,"engine":"electron","loadedVersion":"45.0.1","bundledVersion":"45.0.1",
            "userDataFolder":format!("{root}/{data}"),
            "expectedUserDataFolder":format!("{root}/WEBVIEW/ELECTRON-45").replace('/',"\\"),
            "crashDumpFolder":format!("{root}/{data}/Crashpad"),"policies":[]
        }}),
    };
    let check = |line: &Line, rule: &PinRule, code, expected| {
        let (checks, versions) = app_judge::pins(
            std::slice::from_ref(line),
            root,
            env!("CARGO_PKG_VERSION"),
            rule,
        );
        assert_eq!(versions.len(), 1);
        assert_eq!(
            versions[0]["loadedVersion"],
            line.value["f"]["loadedVersion"]
        );
        assert_eq!(
            checks
                .iter()
                .map(|c| (c.code, c.status))
                .collect::<Vec<_>>(),
            [("SHELL_PIN_OK", Status::Pass), (code, expected)]
        );
    };
    check(&report, &rule, "SHELL_PIN_FOLDERS", Status::Pass);
    check(
        &report,
        &PinRule::ModulePaths,
        "SHELL_PIN_PATHS",
        Status::CouldNotJudge,
    );
    for (field, value) in [
        ("userDataFolder", json!(format!("{root}/elsewhere"))),
        ("expectedUserDataFolder", json!(format!("{root}/elsewhere"))),
        ("engine", json!("webview2")),
        ("loadedVersion", json!("45.0.2")),
        ("crashDumpFolder", json!(format!("{root}/{data}0/Crashpad"))),
        ("crashDumpFolder", json!(format!("{root}/{data}"))),
    ] {
        let mut bad = report.clone();
        bad.value["f"][field] = value;
        check(&bad, &rule, "SHELL_PIN_FOLDERS", Status::Finding);
    }
    let mut bad = report.clone();
    bad.value["f"]
        .as_object_mut()
        .unwrap()
        .remove("expectedUserDataFolder");
    check(&bad, &rule, "SHELL_PIN_FOLDERS", Status::CouldNotJudge);
    let mut bad = report;
    bad.value["f"]["engine"] = json!(42);
    check(&bad, &rule, "SHELL_PIN_FOLDERS", Status::CouldNotJudge);
}

#[test]
fn summaries_identify_the_shell_and_name_no_accessibility_switch() {
    for name in ["tauri", "electron", "rehearsal"] {
        let summary = app_judge::run_summary(&[], name);
        assert_eq!(summary["shell"], name);
        assert_eq!(summary.get("accessibilitySwitch"), None, "{name}");
        let mut result = json!({"checks":[]});
        app_judge::record_shell(&mut result, name);
        assert_eq!(result, json!({"checks":[],"shell":name}));
    }
}

#[test]
fn shell_b_turns_on_the_accessibility_tree_before_its_first_window() {
    let line = |number, event: &str, fields| Line {
        file: "shell.0.jsonl".into(),
        number,
        value: json!({"role":"shell","evt":event,"f":fields}),
    };
    let basic = json!({"features":["nativeAPIs","webContents"]});
    let opened = line(
        6,
        "window.opened",
        json!({"window":"main","kind":"main","engine":1}),
    );
    let judge = |lines: &[Line]| {
        let check = app_judge::accessibility(lines);
        assert_eq!(check.code, "SHELL_ACCESSIBILITY");
        check
    };
    let pass = judge(&[
        line(4, "shell.accessibility", basic.clone()),
        opened.clone(),
    ]);
    assert_eq!(pass.status, Status::Pass);
    assert!(
        pass.detail.contains(r#"["nativeAPIs","webContents"]"#),
        "{}",
        pass.detail
    );
    // The platform may have turned on more.
    let more = json!({"features":["inlineTextBoxes","webContents","nativeAPIs"]});
    assert_eq!(
        judge(&[line(4, "shell.accessibility", more), opened.clone()]).status,
        Status::Pass
    );
    // The line is missing, no window opened after it, it comes after the first window, a feature is missing, the
    // features are not a list, or the only line is another process's.
    let mut core = line(4, "shell.accessibility", basic.clone());
    core.value["role"] = json!("core");
    for lines in [
        vec![opened.clone()],
        vec![],
        vec![line(4, "shell.accessibility", basic.clone())],
        vec![
            opened.clone(),
            line(7, "shell.accessibility", basic.clone()),
        ],
        vec![
            line(4, "shell.accessibility", json!({"features":["nativeAPIs"]})),
            opened.clone(),
        ],
        vec![
            line(
                4,
                "shell.accessibility",
                json!({"features":["webContents"]}),
            ),
            opened.clone(),
        ],
        vec![
            line(
                4,
                "shell.accessibility",
                json!({"features":"nativeAPIs,webContents"}),
            ),
            opened.clone(),
        ],
        vec![line(4, "shell.accessibility", json!({})), opened.clone()],
        vec![core, opened.clone()],
    ] {
        let check = judge(&lines);
        assert_eq!(check.status, Status::Finding, "{}", check.detail);
    }
    // Only the first line counts.
    let late = [
        line(4, "shell.accessibility", json!({"features":["nativeAPIs"]})),
        line(5, "shell.accessibility", basic.clone()),
        opened.clone(),
    ];
    assert_eq!(judge(&late).status, Status::Finding);

    // The checks of the engine add it to the pins of the shell whose pin rule is its data folder, and of no other; the
    // log judgement, the held cases and each stacked round ask through them.
    use utai_drill_kit::application::ShellDescription;
    let (root, version) = (env!("CARGO_TARGET_TMPDIR"), env!("CARGO_PKG_VERSION"));
    let lines = [line(4, "shell.accessibility", basic), opened];
    let codes = |checks: &[utai_drill_kit::Check]| {
        checks
            .iter()
            .map(|check| (check.code, check.status))
            .collect::<Vec<_>>()
    };
    for (description, asked) in [
        (
            ShellDescription::electron("webview/electron-45".into()),
            true,
        ),
        (ShellDescription::tauri(), false),
        (ShellDescription::rehearsal(), false),
    ] {
        let name = description.name;
        if let Some(engine) = &description.engine {
            let (pins, pin_versions) = app_judge::pins(&lines, root, version, &engine.pins);
            let (checks, versions) = app_judge::engine_checks(&lines, root, version, &engine.pins);
            let mut expected = codes(&pins);
            if asked {
                expected.push(("SHELL_ACCESSIBILITY", Status::Pass));
            }
            assert_eq!(codes(&checks), expected, "{name}");
            assert_eq!(versions, pin_versions, "{name}");
        }
        let judged = app_judge::logs(
            &lines,
            &[],
            &[],
            root,
            version,
            i64::MAX,
            description.engine.as_ref(),
        );
        let found: Vec<_> = judged
            .checks
            .iter()
            .filter(|check| check.code == "SHELL_ACCESSIBILITY")
            .map(|check| check.status)
            .collect();
        assert_eq!(
            found,
            if asked { vec![Status::Pass] } else { vec![] },
            "{name}"
        );
    }
}
