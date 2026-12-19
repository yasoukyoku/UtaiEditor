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
    ];
    for args in cases {
        let mut command = Command::new(env!("CARGO_BIN_EXE_slice-e2e"));
        command.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(3));
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("could not begin"));
        assert!(!text.contains(root.to_str().unwrap()));
        assert!(!text.contains(&root.to_string_lossy().replace('\\', "/")));
    }
    fs::remove_dir_all(root).unwrap();
}
