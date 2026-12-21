// SPDX-License-Identifier: GPL-3.0-or-later
//! Every trigger, with a dump server that listens: how the process ends and what the server hears of it.
//!
//! test-child itself sets the error mode that keeps Windows from making a report, and refuses to crash without it.
#![deny(clippy::undocumented_unsafe_blocks)]
#[path = "../../../crates/utai-crash/tests/support/children.rs"]
mod children;
#[path = "../../../crates/utai-crash/tests/support/mod.rs"]
mod support;

use children::{ACCESS_VIOLATION, Ended, FAST_FAIL, Folder, sockets};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
};
use support::{Answer, TestServer, socket_path};
use utai_crash::SOCKET_VARIABLE;
use utai_crash_format::{Announcement, PANIC_DUMP_CODE, Trigger, read_dump};

const STACK_OVERFLOW: u32 = 0xC000_00FD;
const CPP_EXCEPTION: u32 = 0xE06D_7363;
const PANIC_TEXT: &str = "test-child panics because a test wants it";

fn run(program: &Path, words: &str, socket: Option<&str>) -> Ended {
    let mut command = Command::new(program);
    command.args(words.split(' ')).env_remove(SOCKET_VARIABLE);
    if let Some(socket) = socket {
        command.env(SOCKET_VARIABLE, socket);
    }
    children::run(command)
}

/// The thread in the first line on stdout, which names the trigger, and the lines after it.
fn thread_and_rest<'a>(ended: &'a Ended, trigger: &str) -> (u32, Vec<&'a str>) {
    let mut lines = ended.output.lines();
    let first = lines.next().unwrap_or_default();
    let (thread, named) = first
        .strip_prefix("trigger ")
        .and_then(|line| line.split_once(' '))
        .unwrap_or_else(|| panic!("no trigger: {:?}, {}", ended.output, ended.errors));
    assert_eq!(named, trigger);
    (thread.parse().unwrap(), lines.collect())
}

/// The fields of an event that the process wrote to stderr.
fn event(ended: &Ended, name: &str) -> Value {
    let fields = ended.errors.lines().find_map(|line| {
        let (event, fields) = line.split_once(' ')?;
        (event == name).then_some(fields)
    });
    let fields = fields.unwrap_or_else(|| panic!("no {name}: {}", ended.errors));
    serde_json::from_str(fields).unwrap()
}

fn test_child() -> PathBuf {
    env!("CARGO_BIN_EXE_test-child").into()
}

/// Lets a process crash with the client and then without it, and gives the end of the first one. Both have to end with
/// the same code, and the server hears of it once, or never when `asks` is `None`. `asks` is the trigger, the exception
/// code and the text of the announcement.
fn crashes(words: &str, exit_code: u32, asks: Option<(Trigger, u32, &str)>) -> Ended {
    let folder = Folder::new();
    let answers = vec![Answer::NoDump; asks.iter().len()];
    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &answers);
    // Windows changes how the heap of a program works that corrupted it three times in an hour, and it tells programs
    // apart by their path. So such a process is one of a copy that never ran.
    let program = |name: &str| match words {
        "heapCorruption" => {
            let copy = folder.0.join(name);
            fs::copy(test_child(), &copy).unwrap();
            copy
        }
        _ => test_child(),
    };

    let crashed = run(&program("client.exe"), words, Some(&server.path));
    assert_eq!(crashed.code(), exit_code, "{}", crashed.errors);
    let (thread_id, rest) = thread_and_rest(&crashed, words);
    assert_eq!(rest, [""; 0]);
    let announced: Vec<_> = {
        let seen = server.seen();
        assert_eq!(seen.requests, answers.len());
        seen.announced.clone()
    };
    let expected = asks.iter().zip(&announced).map(|(asks, seen)| {
        let announcement = Announcement {
            trigger: asks.0,
            pid: crashed.pid,
            thread_id,
            process_start_time: crashed.started,
            request_time: seen.0.request_time,
            exception_code: asks.1,
        };
        (announcement, asks.2.to_owned())
    });
    assert_eq!(announced, expected.collect::<Vec<_>>());
    assert_eq!(announced.len(), answers.len());

    let words = format!("{words} --no-client");
    let bare = run(&program("bare.exe"), &words, Some(&server.path));
    assert_eq!(
        bare.code(),
        exit_code,
        "without the client: {}",
        bare.errors
    );
    let seen = server.seen();
    assert_eq!(
        (seen.requests, seen.announced.len()),
        (answers.len(), answers.len()),
        "without the client"
    );
    crashed
}

fn asks_with(exception_code: u32) -> Option<(Trigger, u32, &'static str)> {
    Some((Trigger::CrashHandler, exception_code, ""))
}

#[test]
fn access_violation() {
    crashes(
        "accessViolation",
        ACCESS_VIOLATION,
        asks_with(ACCESS_VIOLATION),
    );
}

#[test]
fn stack_overflow_of_the_main_thread() {
    let crashed = crashes("stackOverflow", STACK_OVERFLOW, asks_with(STACK_OVERFLOW));
    assert!(overflowed(&crashed).starts_with("thread 'main'"));
}

#[test]
fn stack_overflow_of_a_native_thread() {
    let crashed = crashes(
        "stackOverflow --thread",
        STACK_OVERFLOW,
        asks_with(STACK_OVERFLOW),
    );
    assert!(overflowed(&crashed).starts_with("thread '<unknown>'"));
}

/// The line in which the standard library names the thread whose stack overflowed.
fn overflowed(ended: &Ended) -> &str {
    let mut lines = ended.errors.lines();
    lines
        .find(|line| line.ends_with("has overflowed its stack"))
        .unwrap_or_else(|| panic!("no overflow: {}", ended.errors))
}

#[test]
fn heap_corruption() {
    crashes("heapCorruption", 0xC000_0374, asks_with(0xC000_0374));
}

#[test]
fn abort_of_the_c_runtime() {
    crashes("abort", FAST_FAIL, asks_with(0x4000_0015));
}

#[test]
fn pure_virtual_call() {
    crashes("purecall", FAST_FAIL, asks_with(0xC000_0025));
}

#[test]
fn invalid_parameter() {
    crashes("invalidParameter", FAST_FAIL, asks_with(0xC000_000D));
}

#[test]
fn an_exception_with_the_code_of_cpp() {
    crashes("cppException", CPP_EXCEPTION, asks_with(CPP_EXCEPTION));
}

/// The C runtime answers both with `abort`, after the callback saw the exception.
#[test]
fn cpp_exceptions_that_nothing_catches() {
    for words in ["cppException --rethrow", "cppException --thread"] {
        crashes(words, FAST_FAIL, asks_with(CPP_EXCEPTION));
    }
}

#[test]
fn a_fast_fail_asks_for_nothing() {
    crashes("fastFail --code 7", FAST_FAIL, None);
}

#[test]
fn the_abort_of_the_standard_library_asks_for_nothing() {
    crashes("rustAbort", FAST_FAIL, None);
}

#[test]
fn a_panic_asks_with_its_text() {
    let asks = Some((Trigger::PanicHook, PANIC_DUMP_CODE, PANIC_TEXT));
    let panicked = crashes("panic", 101, asks);
    let record = event(&panicked, "test.panic");
    assert_eq!(record["message"], PANIC_TEXT);
    assert_eq!(record["dump"], "asked");
    assert_eq!(
        event(&panicked, "crash.panicDump")["outcome"],
        "acknowledged"
    );
}

#[test]
fn a_client_whose_server_is_not_there_says_so() {
    let path = socket_path(sockets());
    let alone = run(&test_child(), "exitCode 0", Some(&path));
    assert_eq!(alone.code(), 0);
    assert_eq!(
        event(&alone, "crash.capture")["channel"],
        json!({"state": "refused", "osError": 10061})
    );
    // A process without a server lacks nothing that it was given.
    assert_eq!(run(&test_child(), "exitCode 0", None).errors, "");
}

#[test]
fn a_request_without_a_crash_gets_a_dump_of_the_living_process() {
    let folder = Folder::new();
    let server = TestServer::start_at(
        socket_path(sockets()),
        &folder.0,
        &[Answer::Dump, Answer::Dump],
    );
    let ended = run(
        &test_child(),
        "requestDump --count 2 --exit 7",
        Some(&server.path),
    );
    assert_eq!(ended.code(), 7, "{}", ended.errors);
    let (thread, rest) = thread_and_rest(&ended, "requestDump");
    assert_eq!(rest, ["dump acknowledged"; 2]);
    let seen = server.seen();
    assert_eq!(seen.failed, [""; 0]);
    assert_eq!((seen.announced.len(), seen.dumps.len()), (2, 2));
    for ((announced, text), dump) in seen.announced.iter().zip(&seen.dumps) {
        assert_eq!(announced.trigger, Trigger::PanicHook);
        assert_eq!((announced.pid, announced.thread_id), (ended.pid, thread));
        assert_eq!(announced.process_start_time, ended.started);
        assert_eq!(announced.exception_code, PANIC_DUMP_CODE);
        assert_eq!(text, "requestDump");
        let facts = read_dump(&mut File::open(dump).unwrap()).unwrap();
        assert_eq!(facts.pid, Some(ended.pid));
        assert!(facts.threads.contains(&thread));
    }
}

#[test]
fn a_request_can_say_something_untrue_or_nothing() {
    let folder = Folder::new();
    let server = TestServer::start_at(
        socket_path(sockets()),
        &folder.0,
        &[Answer::NoDump, Answer::NoDump],
    );
    let untrue = "requestDump --trigger crashHandler --pid 4242 --start 17 --exit 0xC0000005";
    let ended = run(&test_child(), untrue, Some(&server.path));
    assert_eq!(ended.code(), ACCESS_VIOLATION, "{}", ended.errors);
    let silent = run(&test_child(), "requestDump --silent", Some(&server.path));
    assert_eq!(silent.code(), 0, "{}", silent.errors);
    let (_, rest) = thread_and_rest(&silent, "requestDump");
    assert_eq!(rest, ["dump acknowledged"]);
    let seen = server.seen();
    assert_eq!(seen.requests, 2);
    let [(announced, _)] = &seen.announced[..] else {
        panic!("not one announcement: {:?}", seen.announced);
    };
    assert_eq!(announced.trigger, Trigger::CrashHandler);
    assert_eq!((announced.pid, announced.process_start_time), (4242, 17));
    assert_eq!(announced.exception_code, ACCESS_VIOLATION);
}

#[test]
fn a_request_needs_a_server() {
    let ended = run(&test_child(), "requestDump", None);
    assert_eq!(ended.code(), 1);
    assert_eq!(ended.errors.trim(), "UTAI_CRASH_SOCKET is not set");
}
