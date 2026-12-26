// SPDX-License-Identifier: GPL-3.0-or-later
//! Audio with and without a dump server: what it logs about its crash capture, and which panics leave a dump.
#[path = "../../utai-crash/tests/support/children.rs"]
mod children;
#[path = "support/mod.rs"]
mod fixture;
#[path = "../../utai-crash/tests/support/mod.rs"]
mod support;

use children::{MODE, assert_error_mode, child_command, sockets};
use fixture::{Fixture, HANG, audio_command, log_lines, log_path, wait_until};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    process::{self, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use support::{Answer, TestServer, socket_path};
use utai_audio_engine::{
    config::{Config, OutputKind},
    unwind,
};
use utai_crash::{SOCKET_VARIABLE, Start, shutdown::ShutdownLevel};
use utai_crash_format::Trigger;
use utai_ipc::RunId;

const PANIC_TEXT: &str = "audio panics because a test wants it";
/// What the log and the dump server get of the panic: the error of Windows with its number, without its text.
const LOGGED_TEXT: &str =
    "audio panics because a test wants it: Os { code: 5, kind: PermissionDenied }";

/// An error of Windows. Its `Debug` form, which a panic takes, has the text of the system in the language of the user.
fn denied() -> io::Result<()> {
    Err(io::Error::from_raw_os_error(5))
}

/// The program that a test starts as audio. It does nothing in a run of the tests.
#[test]
fn child() {
    if env::var_os(MODE).is_none() {
        return;
    }
    let capture = utai_crash::start(Start::from_environment());
    assert_error_mode();
    let config = Config::from_values(|name| env::var(name).ok()).unwrap();
    let config = Config {
        output: OutputKind::Null,
        ..config
    };
    let log = log_path(&config.run, config.log_dir.parent().unwrap());
    let mode = env::var(MODE).unwrap();
    let panics = move || {
        let (place, event) = mode.split_once(' ').unwrap();
        while !fs::read_to_string(&log).is_ok_and(|log| log.contains(event)) {
            thread::sleep(Duration::from_millis(5));
        }
        let work = || {
            assert!(unwind::caught(|| panic!("caught")).is_err());
            denied().expect(PANIC_TEXT);
        };
        match place {
            "outer" => unwind::outer(work),
            _ => work(),
        }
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
    process::exit(utai_audio_engine::run(config, &capture, level));
}

/// The program of this test in the place of audio: `child` with the environment of the command. It panics after this
/// event, which must come after the panic hook is there: inside `unwind::outer`, as every thread of audio does, or like
/// a thread of a connection, without it.
fn panicking(audio: &Command, place: &str, event: &str) -> Command {
    let mut command = child_command(&format!("{place} {event}"));
    command.stdout(Stdio::null()).stderr(Stdio::null());
    for (name, value) in audio.get_envs() {
        if let Some(value) = value {
            command.env(name, value);
        }
    }
    command
}

/// What a run logs about itself and its panics, without the lines of the output and the links.
fn own_lines(mut lines: Vec<Value>) -> Vec<Value> {
    lines.retain(|line| {
        let event = line["evt"].as_str().unwrap();
        event.starts_with("audio.") || event.starts_with("crash.")
    });
    lines
}

fn events(lines: &[Value]) -> Vec<&str> {
    lines
        .iter()
        .map(|line| line["evt"].as_str().unwrap())
        .collect()
}

/// What an audio process with this dump server logs about its crash capture, in a run that is like any other.
fn capture_lines(socket: Option<&str>) -> Vec<Value> {
    let test = Fixture::with_command(|command| {
        if let Some(socket) = socket {
            command.env(SOCKET_VARIABLE, socket);
        }
    });
    test.shutdown();
    let mut lines = test.log_lines();
    assert_eq!(lines[0]["evt"], "audio.started");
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
fn a_dump_server_that_is_not_there_is_one_error_and_audio_runs() {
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
fn only_the_panic_that_ends_audio_is_dumped() {
    // The child's panic has a text of Windows, which the log and the dump server must not get.
    let error = format!("{:?}", denied());
    assert!(error.contains("message: \""), "{error}");
    let folder = children::Folder::new();
    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &[Answer::Dump]);
    let run = RunId::generate().unwrap();
    // It has no guardian and looks for one for some seconds.
    let mut command = panicking(
        &audio_command(&run, &folder.0, false),
        "outer",
        "stream.open",
    );
    command.env(SOCKET_VARIABLE, &server.path);
    let ended = children::run(command);
    assert_eq!(ended.code(), 101, "{}", ended.errors);

    let lines = own_lines(log_lines(&run, &folder.0));
    assert_eq!(
        events(&lines),
        [
            "audio.started",
            "crash.capture",
            "audio.panic",
            "audio.panic",
            "crash.panicDump",
            "audio.exiting"
        ]
    );
    for (line, message, dump) in [
        (&lines[2], "caught", "recoverable"),
        (&lines[3], LOGGED_TEXT, "asked"),
    ] {
        assert_eq!(line["lvl"], "error");
        assert_eq!(line["f"]["message"], message);
        assert_eq!(line["f"]["dump"], dump);
        assert_eq!(line["f"]["thread"], "test-worker");
        let location = line["f"]["location"].as_str().unwrap();
        assert!(location.contains("audio_crash.rs"), "{location}");
    }
    assert_eq!(lines[4]["lvl"], "info");
    assert_eq!(lines[4]["f"]["outcome"], "acknowledged");
    assert_eq!(lines[5]["f"]["exitCode"], 101);

    let seen = server.seen();
    let [(announcement, text)] = &seen.announced[..] else {
        panic!("not one announcement");
    };
    assert_eq!(announcement.trigger, Trigger::PanicHook);
    assert_eq!(announcement.pid, ended.pid);
    assert_eq!(text, LOGGED_TEXT);
    assert_eq!(seen.dumps.len(), 1, "{:?}", seen.failed);
}

/// The other threads of audio run on while a panic waits for its dump. If their work ends meanwhile, the dump must not be
/// lost, and audio must not look like one that ended in order if the panic is one that ends it.
#[test]
fn a_shutdown_waits_for_the_dump_of_a_panic() {
    static OUTER: AtomicBool = AtomicBool::new(false);
    static THREAD: AtomicBool = AtomicBool::new(false);
    for (place, code, answers) in [("outer", 101, &OUTER), ("thread", 0, &THREAD)] {
        let server = TestServer::start(sockets(), &[Answer::NoDumpOnce(answers)]);
        let test = Fixture::with_command(|command| {
            *command = panicking(command, place, "audio.sessionAccepted");
            command.env(SOCKET_VARIABLE, &server.path);
        });
        let _core = test.client();
        wait_until(|| server.seen().requests == 1);
        test.until_done(3000, Instant::now() + HANG);
        // An audio that does not wait for the dump has time to end now.
        thread::sleep(Duration::from_millis(500));
        answers.store(true, Ordering::Release);
        assert_eq!(test.audio.wait().code(), Some(code));

        let lines = test.log_lines();
        // A level that Windows refuses is a warning, and audio goes on.
        assert_eq!(lines[2]["evt"], "shutdown.level");
        assert_eq!(lines[2]["lvl"], "warn");
        assert_eq!(lines[2]["f"]["osError"], 5);
        let lines = own_lines(lines);
        let end = [
            "audio.panic",
            "audio.panic",
            "audio.shutdown",
            "crash.panicDump",
            "audio.exiting",
        ];
        let mut events = events(&lines);
        events.retain(|event| end.contains(event));
        assert_eq!(events, end, "{place}");
        let last = lines.last().unwrap();
        assert_eq!(last["evt"], "audio.exiting", "{place}");
        assert_eq!(last["f"]["exitCode"], code, "{place}");
    }
}
