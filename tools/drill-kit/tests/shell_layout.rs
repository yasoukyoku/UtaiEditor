// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};
use utai_drill_kit::{
    leave::Leave,
    shell_layout::{
        self,
        ShellKind::{self, Electron, Tauri},
    },
};
use utai_harness::plan::Stdout;
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn rejected(root: &Path, kind: ShellKind) -> String {
    let error = shell_layout::read(root, VERSION, kind).unwrap_err();
    assert!(!error.contains(root.to_str().unwrap()));
    assert!(!error.contains(&root.to_string_lossy().replace('\\', "/")));
    error
}
/// A leave of today. Nothing is started here.
fn today() -> Leave {
    let mut now = SYSTEMTIME::default();
    // SAFETY: A writable time.
    unsafe { GetLocalTime(&mut now) };
    let day = format!("{:04}-{:02}-{:02}", now.wYear, now.wMonth, now.wDay);
    Leave::given(&day).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn assembled_shell_entries_and_single_change_refusals() {
    let base =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("layout-{}", std::process::id()));
    fs::create_dir(&base).unwrap();
    let folder = format!("app/{VERSION}");
    let child = |role: &str, program: &str| {
        json!({
            "role":role, "instance":role, "exe": format!("{folder}/{program}"), "connects":true
        })
    };
    for kind in [Tauri, Electron] {
        let root = base.join(kind.name());
        let programs = root.join(&folder);
        fs::create_dir_all(&programs).unwrap();
        fs::write(root.join("UtaiEditor.exe"), []).unwrap();
        let (exe, marker) = match kind {
            Tauri => ("utai-ui.exe", "webview2/msedgewebview2.exe"),
            Electron => ("electron/utai-ui.exe", "electron/resources/app.asar"),
        };
        let marker = programs.join(marker);
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(&marker, []).unwrap();
        for name in ["utai-core.exe", "audio.exe", exe] {
            fs::write(programs.join(name), []).unwrap();
        }
        let mut audio = child("audio", "audio.exe");
        audio["restart"] = json!("onFailure");
        let mut shell = child("shell", exe);
        shell["restart"] = json!("onFailure");
        shell["readyTimeoutMs"] = json!(300_000);
        if kind == Electron {
            shell["args"] = json!(["--user-data-dir=webview/electron-45"]);
            shell["stdout"] = json!("jsonLines");
        }
        let plan = json!({"children":[child("core","utai-core.exe"),audio,shell]});
        let file = programs.join("plan.json");
        let write = |plan: &serde_json::Value| fs::write(&file, plan.to_string()).unwrap();
        write(&plan);
        let canonical = fs::canonicalize(&root).unwrap();
        let layout = shell_layout::read(&canonical, VERSION, kind).unwrap();
        assert_eq!(layout.exe, format!("{folder}/{exe}"));
        assert!(layout.exe_path(&canonical).is_file());
        assert_eq!(layout.description.args, layout.args);
        assert_eq!(layout.description.stdout, layout.stdout);
        assert_eq!(layout.description.name, kind.name());
        assert!(!layout.unmuted);

        // A shell that can be heard is taken only by the call that needs the leave, and no other shell by that call.
        let leave = today();
        let unmuted = || shell_layout::read_unmuted(&canonical, VERSION, kind, &leave);
        let refused = unmuted().unwrap_err();
        assert!(refused.contains("the shell mutes its windows"), "{refused}");
        assert!(refused.ends_with(" --unmuted-control"), "{refused}");
        let mark = programs.join("unmuted-control.txt");
        fs::write(&mark, []).unwrap();
        let refused = rejected(&root, kind);
        assert!(refused.contains("does not mute its windows"), "{refused}");
        let same = unmuted().unwrap();
        assert!(same.unmuted);
        assert_eq!((same.exe, same.args), (layout.exe, layout.args.clone()));
        fs::remove_file(mark).unwrap();

        let other = if kind == Tauri { Electron } else { Tauri };
        assert_eq!(
            rejected(&root, other),
            format!(
                "app root holds shell {}; pass --shell {}",
                kind.name(),
                kind.name()
            )
        );
        let refuse = || {
            assert!(
                rejected(&root, kind)
                    .ends_with(&format!("tools/dev/app_root.py --shell {}", kind.name()))
            )
        };
        for children in [json!([]), json!([shell, shell])] {
            write(&json!({"children":children}));
            refuse();
        }
        if kind == Tauri {
            assert!(layout.args.is_empty());
            assert_eq!(layout.stdout, Stdout::Text);
            assert_eq!(layout.user_data, None);
            let mut explicit = plan.clone();
            explicit["children"][2]["args"] = json!([]);
            explicit["children"][2]["stdout"] = json!("text");
            write(&explicit);
            assert!(shell_layout::read(&root, VERSION, Tauri).is_ok());
            for (field, value) in [("args", json!(["extra"])), ("stdout", json!("jsonLines"))] {
                let mut bad = plan.clone();
                bad["children"][2][field] = value;
                write(&bad);
                refuse();
            }
        } else {
            // The shell turns on its accessibility itself: the kit's plan has the data folder alone.
            assert_eq!(layout.args, ["--user-data-dir=webview/electron-45"]);
            assert_eq!(layout.stdout, Stdout::JsonLines);
            assert_eq!(layout.user_data.as_deref(), Some("webview/electron-45"));
            for (field, value) in [
                (
                    "args",
                    json!([
                        "--user-data-dir=webview/electron-45",
                        "--force-renderer-accessibility=complete"
                    ]),
                ),
                ("stdout", json!("text")),
                ("exe", json!(format!("{folder}/utai-ui.exe"))),
                ("args", json!(["--user-data-dir=elsewhere"])),
                ("args", json!(["--user-data-dir=webview/electron-"])),
                ("args", json!(["--user-data-dir=webview/electron-45x"])),
            ] {
                let mut bad = plan.clone();
                bad["children"][2][field] = value;
                write(&bad);
                refuse();
            }
            write(&plan);
            fs::remove_file(marker).unwrap();
            refuse();
        }
    }
    fs::remove_dir_all(base).unwrap();
}
