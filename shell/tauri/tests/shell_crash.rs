// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell with and without a dump server, up to the point where it refuses to start: what it logs about its crash
//! capture. Without the variable that names the web engine it opens no window.
#[path = "../../../crates/utai-crash/tests/support/children.rs"]
mod children;
#[path = "../../../crates/utai-crash/tests/support/mod.rs"]
mod support;

use children::{Ended, Folder, run, sockets};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use support::{TestServer, socket_path};
use utai_crash::SOCKET_VARIABLE;
use utai_protocol::constants::{SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT};

const RUN: &str = "0123456789abcdef0123456789abcdef";

/// Starts the shell so that it refuses. `logs` is the folder of its log file.
fn refused(socket: Option<&str>, logs: Option<&Path>) -> Ended {
    let mut command = Command::new(env!("CARGO_BIN_EXE_utai-ui"));
    for name in [
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
        "UTAI_APP_ROOT",
        "UTAI_LOG_DIR",
        SOCKET_VARIABLE,
    ] {
        command.env_remove(name);
    }
    command
        .env("UTAI_RUN_ID", RUN)
        .env("UTAI_INSTANCE", "shell-a");
    if let Some(socket) = socket {
        command.env(SOCKET_VARIABLE, socket);
    }
    if let Some(logs) = logs {
        command.env("UTAI_LOG_DIR", logs);
    }
    let ended = run(command);
    let refusals = [SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT].map(|code| code as u32);
    assert!(
        refusals.contains(&ended.code()),
        "0x{:X}: {}",
        ended.code(),
        ended.errors
    );
    ended
}

fn parsed(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The lines of the shell between its policies and its refusal.
fn capture_lines(socket: Option<&str>) -> Vec<Value> {
    let folder = Folder::new();
    refused(socket, Some(&folder.0));
    let log = fs::read_to_string(folder.0.join("shell-a.01234567.0.jsonl")).unwrap();
    let mut lines = parsed(&log);
    assert_eq!(lines.remove(0)["evt"], "shell.policies");
    assert_eq!(lines.pop().unwrap()["evt"], "shell.refused");
    assert_eq!(lines[0]["evt"], "crash.capture");
    assert_eq!(lines[0]["f"]["errorMode"], "0x8003");
    assert_eq!(lines[0]["f"]["handler"], json!({"state": "attached"}));
    lines
}

#[test]
fn the_log_says_whether_a_crash_leaves_a_dump() {
    let server = TestServer::start(sockets(), &[]);
    for (socket, state, leaves_dumps) in [
        (Some(server.path.as_str()), "connected", true),
        (None, "notConfigured", false),
    ] {
        let [capture] = &capture_lines(socket)[..] else {
            panic!("{state}: more than one line");
        };
        assert_eq!(capture["lvl"], "info");
        assert_eq!(capture["f"]["channel"], json!({"state": state}));
        assert_eq!(capture["f"]["leavesDumps"], leaves_dumps);
    }
}

#[test]
fn a_dump_server_that_is_not_there_is_one_error_and_the_start_goes_on() {
    let nobody = socket_path(sockets());
    let too_long = "x".repeat(108);
    for (socket, channel, code, params) in [
        (
            &nobody,
            json!({"state": "refused", "osError": 10061}),
            "CRASH_CHANNEL_FAILED",
            json!({"call": "connect", "os_error": 10061}),
        ),
        (
            &too_long,
            json!({"state": "badPath", "bytes": 108, "limit": 107}),
            "CRASH_CHANNEL_PATH_TOO_LONG",
            json!({"path": too_long, "bytes": 108, "limit": 107}),
        ),
    ] {
        let [capture, failed] = &capture_lines(Some(socket))[..] else {
            panic!("{channel}: not two lines");
        };
        assert_eq!(capture["lvl"], "warn");
        assert_eq!(capture["f"]["channel"], channel);
        assert_eq!(capture["f"]["leavesDumps"], false);
        assert_eq!(failed["evt"], "crash.channelFailed");
        assert_eq!(failed["lvl"], "error");
        assert_eq!(failed["code"], code);
        let error = &failed["f"]["error"];
        assert_eq!(error["code"], code);
        assert_eq!(error["params"], params);
    }
}

#[test]
fn without_a_log_file_the_lines_go_to_stderr() {
    let lines = parsed(&refused(Some(&socket_path(sockets())), None).errors);
    let events: Vec<_> = lines.iter().map(|line| &line["evt"]).collect();
    assert_eq!(
        events,
        [
            "shell.logNotOpened",
            "shell.policies",
            "crash.capture",
            "crash.channelFailed",
            "shell.refused"
        ]
    );
}
