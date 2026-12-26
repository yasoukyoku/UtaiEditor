// SPDX-License-Identifier: GPL-3.0-or-later
use std::{fs, path::PathBuf, process::Command};
#[test]
fn bad_arguments_and_missing_programs_exit_three_without_paths() {
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let absent = root.join("absent");
    let missing = root.join("missing-programs");
    fs::create_dir(&missing).unwrap();
    let tauri = root.join("tauri");
    let electron = root.join("electron");
    for (folder, shell) in [(&tauri, "utai-ui.exe"), (&electron, "electron/utai-ui.exe")] {
        let programs = folder.join("app").join(env!("CARGO_PKG_VERSION"));
        fs::create_dir_all(programs.join(shell).parent().unwrap()).unwrap();
        fs::write(folder.join("UtaiEditor.exe"), []).unwrap();
        for file in ["utai-core.exe", "audio.exe", shell] {
            fs::write(programs.join(file), []).unwrap();
        }
    }
    let cases = vec![
        vec![],
        vec![
            "run".to_string(),
            "--app-root".into(),
            absent.to_string_lossy().into(),
            "--leak-audio".into(),
            "absent-audio.exe".into(),
        ],
        vec![
            "run".into(),
            "--app-root".into(),
            missing.to_string_lossy().into(),
            "--leak-audio".into(),
            "absent-audio.exe".into(),
        ],
        vec![
            "run".into(),
            "--shell".into(),
            "nonsense".into(),
            "--app-root".into(),
            tauri.to_string_lossy().into(),
            "--leak-audio".into(),
            "absent-audio.exe".into(),
        ],
        vec![
            "run".into(),
            "--app-root".into(),
            electron.to_string_lossy().into(),
            "--leak-audio".into(),
            "absent-audio.exe".into(),
        ],
        vec![
            "engine".into(),
            "--case".into(),
            "browser".into(),
            "--shell".into(),
            "electron".into(),
            "--app-root".into(),
            tauri.to_string_lossy().into(),
        ],
        vec![
            "engine".into(),
            "--case".into(),
            "stacked-reload".into(),
            "--app-root".into(),
            electron.to_string_lossy().into(),
        ],
        vec![
            "engine".into(),
            "--shell".into(),
            "electron".into(),
            "--shell".into(),
            "electron".into(),
        ],
        vec![
            "run".into(),
            "--shell".into(),
            "tauri".into(),
            "--shell".into(),
            "tauri".into(),
        ],
        vec!["crash".into()],
        vec![
            "crash".into(),
            "--programs".into(),
            missing.to_string_lossy().into(),
            "--out".into(),
            missing.to_string_lossy().into(),
            "--cells".into(),
            "nonsense".into(),
        ],
        vec![
            "crash".into(),
            "--programs".into(),
            missing.to_string_lossy().into(),
            "--out".into(),
            missing.to_string_lossy().into(),
        ],
        vec![
            "crash".into(),
            "--programs".into(),
            absent.to_string_lossy().into(),
            "--out".into(),
            missing.to_string_lossy().into(),
        ],
    ];
    for args in cases {
        let mut command = Command::new(env!("CARGO_BIN_EXE_slice-e2e"));
        command.args(&args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(3));
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("could not begin"));
        if args.iter().any(|arg| arg == &electron.to_string_lossy()) {
            assert!(text.contains("--shell electron"));
        } else if args.iter().any(|arg| arg == "browser") {
            assert!(text.contains("app root holds shell tauri; pass --shell tauri"));
            assert!(!text.contains("arguments:"));
        } else if args.iter().any(|arg| arg == "--shell") {
            assert!(text.contains("--shell tauri|electron"));
        }
        assert!(!text.contains(root.to_str().unwrap()));
        assert!(!text.contains(&root.to_string_lossy().replace('\\', "/")));
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn an_unknown_or_missing_case_is_refused_before_the_root_and_names_the_cases() {
    let absent = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cli-case-{}", std::process::id()))
        .join("absent");
    let absent_text = absent.to_string_lossy().into_owned();
    for args in [
        vec!["engine", "--case", "stacked", "--app-root", &absent_text],
        vec!["engine", "--app-root", &absent_text, "--shell", "electron"],
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_slice-e2e"));
        command.args(&args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(3));
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("could not begin"), "{text}");
        assert!(text.contains("stacked-reload"), "{text}");
        assert!(text.contains("renderer-crash"), "{text}");
        assert!(text.contains("silence"), "{text}");
        assert!(text.contains("clock-stress or clock"), "{text}");
        assert!(!text.contains("app root"), "{text}");
        assert!(!text.contains(&absent_text));
        assert!(!text.contains(&absent_text.replace('\\', "/")));
    }
}

/// The kit gets a folder of its own here, because the folder of cargo can hold the other programs. The programs of the
/// root are empty files, so none of them could start.
#[test]
fn a_case_without_the_program_that_it_needs_beside_the_kit_names_it_before_anything_starts() {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cli-beside-{}", std::process::id()));
    let root = folder.join("root");
    let app = format!("app/{}", env!("CARGO_PKG_VERSION"));
    let programs = root.join(&app);
    fs::create_dir_all(programs.join("webview2")).unwrap();
    fs::write(root.join("UtaiEditor.exe"), []).unwrap();
    for name in [
        "utai-core.exe",
        "audio.exe",
        "utai-ui.exe",
        "webview2/msedgewebview2.exe",
    ] {
        fs::write(programs.join(name), []).unwrap();
    }
    let shell = serde_json::json!({"role": "shell", "exe": format!("{app}/utai-ui.exe")});
    let plan = serde_json::json!({ "children": [shell] });
    fs::write(programs.join("plan.json"), plan.to_string()).unwrap();
    let kit = folder.join("slice-e2e.exe");
    fs::copy(env!("CARGO_BIN_EXE_slice-e2e"), &kit).unwrap();
    for (case, program) in [
        ("shell-playing", "test-child"),
        ("shell-exporting", "test-child"),
        ("clock-stress", "test-child"),
        ("clock", "test-child"),
        ("held-reload", "stand-in-core"),
        ("held-close", "stand-in-core"),
        ("stacked-reload", "stand-in-core"),
    ] {
        let mut command = Command::new(&kit);
        command.args(["engine", "--case", case, "--app-root"]);
        command.arg(&root);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let output = command.output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(3), "{case}: {text}");
        assert_eq!(
            text,
            format!(
                "could not begin: {program}.exe missing beside slice-e2e; build it into the same folder with cargo build --locked -p utai-{program}\n"
            ),
            "{case}"
        );
        // A case makes a folder in the root before it starts something.
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2, "{case}");
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_options_of_the_clock_case_are_refused_where_they_mean_nothing() {
    let absent = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cli-clock-{}", std::process::id()))
        .join("absent");
    let run = |args: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_slice-e2e"));
        command.arg("engine").args(args.split(' '));
        command.arg("--app-root").arg(&absent);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(3), "{args}");
        String::from_utf8(output.stdout).unwrap()
    };
    for args in [
        "--case clock --minutes 1",
        "--case clock --minutes 61",
        "--case clock --minutes ten",
        "--case clock --minutes 2 --minutes 2",
        "--case clock --channel --channel",
        "--case clock --channel --no-diag",
        "--case clock --shell electron --channel",
        "--case clock --shell electron --no-diag",
        "--case clock-stress --minutes 2",
        "--case clock-stress --channel",
        "--case silence --no-diag",
        "--case audio-off --minutes 2",
        "--case shell-off --minutes 2",
    ] {
        let text = run(args);
        assert!(text.contains("arguments: engine --case"), "{args}: {text}");
    }
    // These are good, so the next thing that is wrong is the root.
    for args in [
        "--case clock",
        "--case clock --channel --minutes 2",
        "--no-diag --case clock --minutes 60",
        "--case clock --shell electron --minutes 2",
        "--case clock-stress --shell electron",
        "--case audio-playing",
        "--case audio-exporting --shell electron",
        "--case audio-off",
        "--case audio-loads --shell electron",
        "--case shell-playing",
        "--case shell-exporting --shell electron",
        "--case shell-off",
        "--case core-off --shell electron",
        "--case close-playing --shell electron",
        "--case close-exporting",
    ] {
        let text = run(args);
        assert!(!text.contains("arguments:"), "{args}: {text}");
    }
}

/// No case here has a day that is good now, so none can go on to a tone that a person hears.
#[test]
fn the_control_without_a_mute_needs_a_leave_and_the_silence_case() {
    let usage = "silence also takes --unmuted --i-was-told-to YYYY-MM-DD";
    let old = ["--i-was-told-to", "2020-02-29"];
    let cases: [(&[&str], &str); 8] = [
        (&["silence", "--unmuted"], usage),
        (&["silence", old[0], old[1]], usage),
        (
            &["silence", "--unmuted", "--unmuted", old[0], old[1]],
            usage,
        ),
        (
            &["silence", "--unmuted", old[0], old[1], old[0], old[1]],
            usage,
        ),
        (&["silence", "--unmuted", old[0]], usage),
        (&["browser", "--unmuted", old[0], old[1]], usage),
        (
            &["silence", "--unmuted", old[0], old[1]],
            "older than a week",
        ),
        (&["silence", "--unmuted", old[0], "today"], "is required"),
    ];
    for (rest, reason) in cases {
        let mut command = Command::new(env!("CARGO_BIN_EXE_slice-e2e"));
        command.args(["engine", "--app-root", "absent", "--case"]);
        command.args(rest);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let output = command.output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert_eq!(output.status.code(), Some(3), "{rest:?}: {text}");
        assert!(text.contains(reason), "{rest:?}: {text}");
        // The root is not looked at before the leave.
        assert!(!text.contains("app root:"), "{rest:?}: {text}");
    }
}
