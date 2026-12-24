// SPDX-License-Identifier: GPL-3.0-or-later
//! The program `shell-screen` and its script, where they must refuse. No machine has the name that these tests give:
//! it is longer than any that the guard reads. Every program runs on a hidden desktop, so that also one with a broken
//! guard shows no window to the user and sends no key.
use serde_json::Value;
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    os::windows::{ffi::OsStringExt, io::AsHandle},
    path::{Path, PathBuf},
    time::Duration,
};
use utai_drill_kit::{
    desktop::Desktop,
    launch::{self, Mode, Spec},
};
use utai_harness::{
    Deadline,
    end::ManagedProcess,
    process::{command_line, filtered_environment},
};

fn no_machine() -> String {
    "x".repeat(300)
}

/// The exit code and all that the program writes. A program that does not end by itself is ended, and the test fails.
fn run(program: &Path, arguments: &[OsString]) -> (u32, String) {
    let wait = Deadline::after("shell-screen", "its end", Duration::from_secs(60));
    let id = utai_ipc::RunId::generate().unwrap();
    let mut desktop = Desktop::create(id.as_str()).unwrap();
    let (mut output, end) = io::pipe().unwrap();
    let started = launch::streams(
        &Spec {
            program,
            command_line: &command_line(program.as_os_str(), arguments),
            environment: &filtered_environment(std::env::vars_os(), false),
            current_dir: &kit(),
            job: None,
        },
        [
            File::open("NUL").unwrap().as_handle(),
            end.as_handle(),
            end.as_handle(),
        ],
        Some(&desktop.hidden_name),
        Mode::NoConsole,
        &wait,
    )
    .unwrap();
    // The output ends when nobody can write to it any more.
    drop(end);
    let program = ManagedProcess::watch(started.process, &wait).unwrap();
    let mut text = String::new();
    output.read_to_string(&mut text).unwrap();
    let code = program.process().wait(&wait).unwrap();
    program.check().unwrap();
    desktop.close().unwrap();
    (code, text)
}
fn screen(arguments: &[OsString]) -> (u32, Vec<Value>) {
    let (code, text) = run(env!("CARGO_BIN_EXE_shell-screen").as_ref(), arguments);
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {text}")))
        .collect();
    assert_eq!(lines.last().unwrap()["exitCode"], code, "{text}");
    (code, lines)
}

#[test]
fn compose_refuses_a_machine_that_is_not_the_named_one() {
    let name = no_machine();
    for language in ["ja", "zh"] {
        let arguments = ["compose", "--machine", &name, "--language", language];
        let (code, lines) = screen(&arguments.map(OsString::from));
        assert_eq!(code, 3);
        // The refusal is the first line, so nothing was looked at or shown before it.
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["verdict"], "CouldNotBegin");
        let reason = lines[0]["reason"].as_str().unwrap();
        // The machine of this test can itself be a guest of Hyper-V.
        assert!(
            [
                "this is no virtual machine of Hyper-V",
                "this machine has another name"
            ]
            .contains(&reason),
            "{reason}"
        );
    }
}

#[test]
fn wrong_arguments_are_refused() {
    let name = no_machine();
    let mut rows: Vec<Vec<OsString>> = [
        &[][..],
        &["compose"],
        &["compose", "--language", "ja"],
        &["compose", "--machine", &name],
        &["compose", "--machine", &name, "--language", "en"],
        &["facts", "--pid"],
        &["facts", "--pid", "x"],
        &["facts", "--machine", &name],
    ]
    .iter()
    .map(|row| row.iter().map(OsString::from).collect())
    .collect();
    // Half of a pair of UTF-16, which no string of Rust can hold.
    rows.push(vec!["facts".into(), OsString::from_wide(&[0xD800])]);
    for arguments in rows {
        let (code, lines) = screen(&arguments);
        assert_eq!((code, lines.len()), (3, 1), "{arguments:?}");
        let reason = lines[0]["reason"].as_str().unwrap();
        assert!(reason.starts_with("arguments:"), "{reason}");
    }
}

#[test]
fn facts_reads_every_fact_and_compares_the_named_process() {
    let own = std::process::id().to_string();
    // No program has the id 0, so its level cannot be read.
    for (pid, good) in [(own.as_str(), Value::Bool(true)), ("0", Value::Null)] {
        let (code, mut lines) = screen(&["facts", "--pid", pid].map(OsString::from));
        lines.pop();
        let names: Vec<_> = lines.iter().map(|line| line["fact"].as_str()).collect();
        let expected = [
            "session",
            "lock",
            "desktop",
            "inputMethod",
            "inputMethod",
            "integrity",
        ];
        assert_eq!(names, expected.map(Some));
        assert_eq!(lines[5]["good"], good, "{}", lines[5]);
        // The hidden desktop never gets the input. This fact alone would stop `compose`.
        assert_eq!(lines[2]["good"], false, "{}", lines[2]);
        assert_eq!(code, 1);
    }
}

/// The copy of the script has no program beside it, so that a script that forgot to ask would still change nothing.
#[test]
fn the_script_refuses_a_machine_that_is_not_the_named_one() {
    let folder =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("screen-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let script = folder.join("run.ps1");
    fs::copy(kit().join("screen/run.ps1"), &script).unwrap();
    let wait = Deadline::after("script", "the folder of Windows", Duration::from_secs(5));
    let powershell = utai_drill_kit::driver::powershell(&wait).unwrap();
    let options = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File";
    let mut arguments: Vec<OsString> = options.split(' ').map(OsString::from).collect();
    arguments.push(script.into());
    for name in [no_machine(), String::new()] {
        fs::write(folder.join("machine.txt"), name).unwrap();
        let (code, text) = run(&powershell, &arguments);
        assert_eq!(
            (code, text.trim()),
            (
                3,
                "could not begin: this is not the named machine (VirtualMachineName)"
            )
        );
        assert!(!folder.join("out").exists());
    }
    fs::remove_dir_all(folder).unwrap();
}

/// The scripts count too, because `slice-e2e` holds one of them and runs it. Upper and lower case do not, because they are
/// the same to PowerShell.
#[test]
fn only_one_module_of_the_kit_can_send_input() {
    let mut folders = ["src", "driver", "screen"]
        .map(|name| kit().join(name))
        .to_vec();
    let mut senders = Vec::new();
    let mut read = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            read += 1;
            let text = fs::read_to_string(&path).unwrap().to_lowercase();
            let sends = [
                "sendinput",
                "sendkeys",
                "keybd_event",
                "mouse_event",
                "injecttouchinput",
                "injectsyntheticpointerinput",
            ]
            .iter()
            .any(|name| text.contains(name));
            if sends {
                senders.push(path);
            }
        }
    }
    assert!(read > 10);
    assert_eq!(senders, [kit().join("src").join("screen").join("keys.rs")]);
}

fn kit() -> PathBuf {
    env!("CARGO_MANIFEST_DIR").into()
}
