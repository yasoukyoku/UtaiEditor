// SPDX-License-Identifier: GPL-3.0-or-later
//! Core with and without a dump server: what it logs about its crash capture, and what a panic leaves.
#[path = "../../utai-crash/tests/support/children.rs"]
mod children;
#[path = "support/mod.rs"]
mod fixture;
#[path = "../../utai-crash/tests/support/mod.rs"]
mod support;

use children::{MODE, assert_error_mode, child_command, sockets};
use fixture::{
    Fixture, IN_TIME, core_command, is_done, log_lines, log_path, send_shutdown, wait_until,
};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    process::{self, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};
use support::{Answer, TestServer, socket_path};
use utai_core::config::Config;
use utai_crash::{SOCKET_VARIABLE, Start, shutdown::ShutdownLevel};
use utai_crash_format::Trigger;
use utai_ipc::RunId;

const PANIC_TEXT: &str = "core panics because a test wants it";
/// What the log and the dump server get of the panic: the error of Windows with its number, without its text.
const LOGGED_TEXT: &str =
    "core panics because a test wants it: Os { code: 5, kind: PermissionDenied }";

/// An error of Windows. Its `Debug` form, which a panic takes, has the text of the system in the language of the user.
fn denied() -> io::Result<()> {
    Err(io::Error::from_raw_os_error(5))
}

/// The program that a test starts as core. It does nothing in a run of the tests.
#[test]
fn child() {
    if env::var_os(MODE).is_none() {
        return;
    }
    let capture = utai_crash::start(Start::from_environment());
    assert_error_mode();
    let config = Config::read().unwrap();
    let log = log_path(&config.run, config.log_dir.parent().unwrap());
    let event = env::var(MODE).unwrap();
    let panics = move || {
        while !fs::read_to_string(&log).is_ok_and(|log| log.contains(&event)) {
            thread::sleep(Duration::from_millis(5));
        }
        denied().expect(PANIC_TEXT);
    };
    thread::Builder::new()
        .name("test-worker".into())
        .spawn(panics)
        .unwrap();
    // As if Windows had refused the level.
    let level = ShutdownLevel {
        os_error: Some(5),
        ..ShutdownLevel::now()
    };
    process::exit(utai_core::run(config, &capture, level));
}

/// The program of this test in the place of core: `child` with the environment of the command. It panics after this event.
fn panicking(core: &Command, event: &str) -> Command {
    let mut command = child_command(event);
    command.stdout(Stdio::null()).stderr(Stdio::null());
    for (name, value) in core.get_envs() {
        if let Some(value) = value {
            command.env(name, value);
        }
    }
    command
}

/// What a core with this dump server logs about its crash capture, in a run that is like any other.
fn capture_lines(socket: Option<&str>) -> Vec<Value> {
    let test = Fixture::with_command(false, None, |command, _| {
        if let Some(socket) = socket {
            command.env(SOCKET_VARIABLE, socket);
        }
    });
    test.shutdown();
    let mut lines = log_lines(&test.run, &test.folder.0);
    assert_eq!(lines[0]["evt"], "core.started");
    assert_eq!(lines[1]["evt"], "crash.capture");
    assert_eq!(lines[1]["f"]["errorMode"], "0x8003");
    assert_eq!(lines[1]["f"]["handler"], json!({"state": "attached"}));
    lines.retain(|line| line["evt"].as_str().unwrap().starts_with("crash."));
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
fn a_dump_server_that_is_not_there_is_one_error_and_core_runs() {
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
fn a_panic_is_logged_then_dumped_and_ends_core() {
    // The child's panic has a text of Windows, which the log and the dump server must not get.
    let error = format!("{:?}", denied());
    assert!(error.contains("message: \""), "{error}");
    let folder = children::Folder::new();
    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &[Answer::Dump]);
    let run = RunId::generate().unwrap();
    // It has no guardian and looks for one for some seconds.
    let mut command = panicking(&core_command(&run, &folder.0, false), "shutdown.level");
    command.env(SOCKET_VARIABLE, &server.path);
    let ended = children::run(command);
    assert_eq!(ended.code(), 101, "{}", ended.errors);

    let lines = log_lines(&run, &folder.0);
    let events: Vec<_> = lines.iter().map(|line| &line["evt"]).collect();
    assert_eq!(
        events,
        [
            "core.started",
            "crash.capture",
            "shutdown.level",
            "core.panic",
            "crash.panicDump"
        ]
    );
    let panicked = &lines[3];
    assert_eq!(panicked["lvl"], "error");
    assert_eq!(panicked["f"]["message"], LOGGED_TEXT);
    let location = panicked["f"]["location"].as_str().unwrap();
    assert!(location.contains("core_crash.rs"), "{location}");
    assert_eq!(panicked["f"]["thread"], "test-worker");
    assert_eq!(panicked["f"]["dump"], "asked");
    assert_eq!(lines[4]["lvl"], "info");
    assert_eq!(lines[4]["f"]["outcome"], "acknowledged");

    let seen = server.seen();
    let [(announcement, text)] = &seen.announced[..] else {
        panic!("not one announcement");
    };
    assert_eq!(announcement.trigger, Trigger::PanicHook);
    assert_eq!(announcement.pid, ended.pid);
    assert_eq!(text, LOGGED_TEXT);
    assert_eq!(seen.dumps.len(), 1, "{:?}", seen.failed);
}

/// The other threads of core run on while a panic waits for its dump. If their work ends meanwhile, the dump must not be
/// lost and core must not look like one that ended in order.
#[test]
fn a_shutdown_during_the_dump_of_a_panic_does_not_hide_it() {
    static ANSWERS: AtomicBool = AtomicBool::new(false);
    let server = TestServer::start(sockets(), &[Answer::NoDumpOnce(&ANSWERS)]);
    let test = Fixture::with_command(false, None, |command, _| {
        *command = panicking(command, "core.guardianReady");
        command.env(SOCKET_VARIABLE, &server.path);
    });
    wait_until(|| server.seen().requests == 1);
    send_shutdown(&test.guardian, IN_TIME);
    assert!(is_done(&test.guardian_events));
    // A core that does not wait for the dump has time to end now.
    thread::sleep(Duration::from_millis(500));
    ANSWERS.store(true, Ordering::Release);
    assert_eq!(test.core.wait().code(), Some(101));

    let mut lines = log_lines(&test.run, &test.folder.0);
    // A level that Windows refuses is a warning, and core goes on.
    assert_eq!(lines[2]["evt"], "shutdown.level");
    assert_eq!(lines[2]["lvl"], "warn");
    assert_eq!(lines[2]["f"]["osError"], 5);
    let end = [
        "core.panic",
        "core.shutdown",
        "crash.panicDump",
        "core.exiting",
    ];
    lines.retain(|line| end.contains(&line["evt"].as_str().unwrap()));
    let events: Vec<_> = lines.iter().map(|line| &line["evt"]).collect();
    assert_eq!(events, end[..3]);
    assert_eq!(lines[2]["f"]["outcome"], "acknowledged");
}
