// SPDX-License-Identifier: GPL-3.0-or-later
//! Processes that really crash, each with its request to minidumper's server in this process.
//!
//! The crashing process is this test program, started again. Before anything else it gets the error mode of our programs,
//! from `start` or, without the client, by itself. So no test leaves a report of Windows on a developer's machine.
#![deny(clippy::undocumented_unsafe_blocks)]
mod support;

use serde_json::{Value, json};
use std::{
    arch::asm,
    ffi::OsString,
    fs::{self, File},
    hint::black_box,
    io::Read,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{self, Command, ExitStatus, Stdio},
    ptr,
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant, SystemTime},
};
use support::{Answer, DEADLINE, TestServer, socket_path};
use utai_crash::{Channel, DUMP_WAIT_MS, ERROR_MODE, SOCKET_VARIABLE, Start, start};
use utai_crash_format::{Announcement, TICKS_PER_MS, Trigger, filetime, read_dump};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        Diagnostics::Debug::{GetErrorMode, SEM_NOGPFAULTERRORBOX, SetErrorMode},
        Memory::{GetProcessHeap, HeapAlloc, HeapFree},
        Threading::{GetCurrentThreadId, GetProcessTimes},
    },
};

/// Tells the program what it is to do as a child.
const MODE: &str = "UTAI_CRASH_TEST_CHILD";
/// Starts the line that a child writes for the test.
const MARK: &str = "child: ";
/// Leaves the client out, to see how the process ends without it.
const BARE: &str = "bare ";
/// Names the file whose appearance lets the second thread of a child crash.
const GO: &str = "UTAI_CRASH_TEST_GO";

unsafe extern "C" {
    fn abort() -> !;
    fn _purecall() -> i32;
    fn _invalid_parameter_noinfo_noreturn() -> !;
}

/// The program that the other tests start. It does nothing in a run of the tests.
#[test]
fn child() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    match mode.as_str() {
        "report" => {
            println!("{MARK}{}", start(Start::from_environment()).fields());
        }
        "parentWithAnotherMode" => {
            // 0x10 has no meaning, but Windows keeps it, so it shows whether the child replaces the whole mode.
            // SAFETY: The call has no conditions.
            unsafe { SetErrorMode(SEM_NOGPFAULTERRORBOX | 0x10) };
            let status = child_command("report").status().unwrap();
            assert!(status.success());
        }
        mode => {
            let (trigger, bare) = mode
                .strip_prefix(BARE)
                .map_or((mode, false), |trigger| (trigger, true));
            if bare {
                // SAFETY: The call has no conditions.
                unsafe { SetErrorMode(ERROR_MODE) };
            } else {
                start(Start::from_environment());
            }
            // A child of which Windows would make a report does not crash.
            // SAFETY: The call has no conditions.
            assert_eq!(unsafe { GetErrorMode() }, 0x8003);
            crash(trigger);
            panic!("the process survived {trigger}");
        }
    }
}

/// Says which thread is about to crash.
fn announce_thread() {
    // SAFETY: The call has no conditions.
    println!("{MARK}{}", unsafe { GetCurrentThreadId() });
}

fn crash(trigger: &str) {
    if trigger != "stackOverflow" {
        announce_thread();
    }
    match trigger {
        // SAFETY: The write is the crash that the test wants. The address is aligned and not null, so that no check of
        // a debug build comes before Windows.
        "accessViolation" => unsafe { ptr::write_volatile(black_box(8_usize) as *mut u32, 1) },
        "stackOverflow" => {
            // The threads of the standard library keep some stack back for such a crash.
            let _ = thread::spawn(|| {
                announce_thread();
                black_box(overflow(0))
            })
            .join();
        }
        "heapCorruption" => corrupt_heap(),
        // SAFETY: The end of the process is what the test wants, here and in the next two.
        "abort" => unsafe { abort() },
        "purecall" => {
            // SAFETY: See above.
            unsafe { _purecall() };
        }
        // SAFETY: See above.
        "invalidParameter" => unsafe { _invalid_parameter_noinfo_noreturn() },
        "fastFail" => process::abort(),
        "twoThreads" => {
            let go = PathBuf::from(std::env::var_os(GO).unwrap());
            thread::spawn(move || {
                while !go.exists() {
                    thread::sleep(Duration::from_millis(1));
                }
                // SAFETY: See above. The instruction is always an illegal one.
                unsafe { asm!("ud2") };
            });
            crash("accessViolation");
        }
        other => panic!("unknown trigger {other}"),
    }
}

#[inline(never)]
fn overflow(depth: usize) -> usize {
    let room = black_box([depth; 128]);
    let deeper: fn(usize) -> usize = black_box(overflow);
    black_box(deeper(depth + 1)) + room[depth % 128]
}

fn corrupt_heap() {
    // SAFETY: The heap is that of the process. Writing before the block and freeing it are the crash that the test
    // wants.
    unsafe {
        let heap = GetProcessHeap();
        let block = HeapAlloc(heap, 0, 64);
        assert!(!block.is_null());
        block.cast::<u8>().sub(16).write_bytes(0xAA, 16);
        HeapFree(heap, 0, block);
        HeapFree(heap, 0, block);
    }
}

fn child_command_of(program: &Path, mode: &str) -> Command {
    let mut command = Command::new(program);
    command
        .args(["--exact", "child", "--nocapture"])
        .env(MODE, mode)
        .env_remove(SOCKET_VARIABLE);
    command
}

fn child_command(mode: &str) -> Command {
    child_command_of(&std::env::current_exe().unwrap(), mode)
}

/// How a child ended.
struct Ended {
    pid: u32,
    started: u64,
    status: ExitStatus,
    time: Duration,
    /// What it wrote for the test.
    said: Vec<String>,
}

impl Ended {
    fn code(&self) -> u32 {
        self.status.code().unwrap().cast_unsigned()
    }

    fn thread(&self) -> u32 {
        self.said[0].parse().unwrap()
    }
}

fn run(mut command: Command) -> Ended {
    let begin = Instant::now();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: The handle is open as long as the child, and the four structures are live and writable.
    let known = unsafe {
        GetProcessTimes(
            child.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    assert_ne!(known, 0);
    // A child writes less than a pipe holds.
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if begin.elapsed() > DEADLINE {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the child did not end within {DEADLINE:?}");
        }
        thread::sleep(Duration::from_millis(5));
    };
    let time = begin.elapsed();
    let mut output = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    let said = output
        .lines()
        .filter_map(|line| Some(line.split_once(MARK)?.1.to_owned()))
        .collect();
    Ended {
        pid: child.id(),
        started: u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime),
        status,
        time,
        said,
    }
}

/// A folder for one test, which goes with it.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "crash-client-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    /// The program of a child that corrupts its heap. Windows changes how the heap of a program works that did so three
    /// times in an hour, and it tells programs apart by their path. So each such child is a copy that never ran.
    fn program(&self, trigger: &str) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let program = std::env::current_exe().unwrap();
        if trigger != "heapCorruption" {
            return program;
        }
        let copy = self.0.join(format!(
            "heap-{}-{}.exe",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::copy(program, &copy).unwrap();
        copy
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // A scanner can hold a new file for a moment.
        for _ in 0..100 {
            if fs::remove_dir_all(&self.0).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        eprintln!("{} could not be removed", self.0.display());
    }
}

/// Where the sockets go: their paths have to be short.
fn sockets() -> &'static Path {
    Path::new(env!("CARGO_TARGET_TMPDIR"))
}

fn now() -> u64 {
    filetime(SystemTime::now())
}

/// Lets a process crash in three ways: without the client, with a client whose server is not there, and with a server.
/// The process must end with the same code each time. Without a server nothing is waited for longer than a moment; with
/// one there is exactly one dump, and it shows the crash.
fn crashes(trigger: &str, exit_code: u32, exception_code: u32) {
    let folder = Folder::new();
    let command = |mode: &str| child_command_of(&folder.program(trigger), mode);

    let bare = run(command(&format!("{BARE}{trigger}")));
    assert_eq!(bare.code(), exit_code, "without the client");

    let mut nobody_listens = command(trigger);
    nobody_listens.env(SOCKET_VARIABLE, socket_path(sockets()));
    let alone = run(nobody_listens);
    assert_eq!(alone.code(), exit_code, "without a server");
    assert!(alone.time < Duration::from_millis(DUMP_WAIT_MS.into()));

    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &[Answer::Dump]);
    let mut with_server = command(trigger);
    with_server.env(SOCKET_VARIABLE, &server.path);
    let before = now();
    let crashed = run(with_server);
    let after = now();
    assert_eq!(crashed.code(), exit_code, "with a server");
    let seen = server.seen();
    assert_eq!(seen.failed, [""; 0]);
    assert_eq!(seen.requests, 1);
    let [(announced, text)] = &seen.announced[..] else {
        panic!("not one announcement: {:?}", seen.announced);
    };
    assert_eq!(text, "");
    assert_eq!(
        *announced,
        Announcement {
            trigger: Trigger::CrashHandler,
            pid: crashed.pid,
            thread_id: crashed.thread(),
            process_start_time: crashed.started,
            request_time: announced.request_time,
            exception_code,
        }
    );
    // The two clocks differ by a step of 16 ms at most.
    let step = 16 * TICKS_PER_MS;
    assert!((before - step..=after).contains(&announced.request_time));

    let [dump] = &seen.dumps[..] else {
        panic!("not one dump: {:?}", seen.dumps);
    };
    let facts = read_dump(&mut File::open(dump).unwrap()).unwrap();
    assert_eq!(facts.pid, Some(crashed.pid));
    assert_eq!(facts.thread_id, Some(crashed.thread()));
    assert_eq!(facts.exception_code, Some(exception_code));
    assert!(facts.threads.contains(&crashed.thread()));
}

const ACCESS_VIOLATION: u32 = 0xC000_0005;
/// STATUS_STACK_BUFFER_OVERRUN, how a fast-fail ends a process and with it the abort of the C runtime.
const FAST_FAIL: u32 = 0xC000_0409;

#[test]
fn access_violation() {
    crashes("accessViolation", ACCESS_VIOLATION, ACCESS_VIOLATION);
}

#[test]
fn stack_overflow() {
    crashes("stackOverflow", 0xC000_00FD, 0xC000_00FD);
}

#[test]
fn heap_corruption() {
    crashes("heapCorruption", 0xC000_0374, 0xC000_0374);
}

#[test]
fn abort_of_the_c_runtime() {
    crashes("abort", FAST_FAIL, 0x4000_0015);
}

#[test]
fn pure_virtual_call() {
    crashes("purecall", FAST_FAIL, 0xC000_0025);
}

#[test]
fn invalid_parameter() {
    crashes("invalidParameter", FAST_FAIL, 0xC000_000D);
}

/// A fast-fail runs nothing in the process, so it leaves no dump.
#[test]
fn a_fast_fail_asks_for_nothing() {
    let folder = Folder::new();
    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &[]);
    let mut command = child_command("fastFail");
    command.env(SOCKET_VARIABLE, &server.path);
    assert_eq!(run(command).code(), FAST_FAIL);
    let seen = server.seen();
    assert_eq!((seen.requests, seen.announced.len()), (0, 0));
}

#[test]
fn a_crash_gets_its_dump_from_a_server_that_restarted() {
    let folder = Folder::new();
    let server = TestServer::start_at(
        socket_path(sockets()),
        &folder.0,
        &[Answer::Restart, Answer::Dump],
    );
    let mut command = child_command("accessViolation");
    command.env(SOCKET_VARIABLE, &server.path);
    let crashed = run(command);
    assert_eq!(crashed.code(), ACCESS_VIOLATION);
    let seen = server.seen();
    assert_eq!((seen.requests, seen.dumps.len()), (2, 1));
    // The same request both times, also its time, after which the dump is named.
    assert_eq!(seen.announced[0], seen.announced[1]);
}

/// The server acknowledges a request whose dump failed as well.
#[test]
fn a_crash_without_a_dump_ends_in_the_same_way() {
    let server = TestServer::start_at(socket_path(sockets()), sockets(), &[Answer::NoDump]);
    let mut command = child_command("accessViolation");
    command.env(SOCKET_VARIABLE, &server.path);
    assert_eq!(run(command).code(), ACCESS_VIOLATION);
    let seen = server.seen();
    assert_eq!((seen.requests, seen.dumps.len()), (1, 0));
}

/// A limit of crash-handler, which takes its handlers away while the callback runs: the second crash goes straight to
/// Windows, and the first one loses its answer.
#[test]
fn a_second_crash_ends_a_process_whose_first_one_waits() {
    const ILLEGAL_INSTRUCTION: u32 = 0xC000_001D;
    let hold = Duration::from_secs(3);
    let folder = Folder::new();
    let server = TestServer::start_at(
        socket_path(sockets()),
        &folder.0,
        &[Answer::NoDumpAfter(hold)],
    );
    let go = folder.0.join("go");
    let mut command = child_command("twoThreads");
    command.env(SOCKET_VARIABLE, &server.path).env(GO, &go);
    let child = thread::spawn(move || run(command));
    let begin = Instant::now();
    while server.seen().requests == 0 {
        assert!(begin.elapsed() < DEADLINE, "no request came");
        thread::sleep(Duration::from_millis(1));
    }
    // The server works on the first request now.
    let begin = Instant::now();
    fs::write(&go, "").unwrap();
    let crashed = child.join().unwrap();
    assert!(begin.elapsed() < hold / 2, "{:?}", begin.elapsed());
    assert_eq!(crashed.code(), ILLEGAL_INSTRUCTION);
    let seen = server.seen();
    let codes = seen.announced.iter().map(|(a, _)| a.exception_code);
    assert!(codes.eq([ACCESS_VIOLATION]));
    assert_eq!(seen.requests, 1);
}

/// A server that never answers holds a crashed process for the limit and no longer, and the crash keeps its code.
#[test]
fn a_silent_server_lets_a_crashed_process_go() {
    let path = socket_path(sockets());
    // It listens and never accepts.
    let _silent = minidumper::Server::with_name(minidumper::SocketName::path(&path)).unwrap();
    let mut command = child_command("accessViolation");
    command.env(SOCKET_VARIABLE, &path);
    let crashed = run(command);
    assert_eq!(crashed.code(), ACCESS_VIOLATION);
    let wait = Duration::from_millis(DUMP_WAIT_MS.into());
    let limits = wait - Duration::from_millis(20)..wait + Duration::from_secs(3);
    assert!(limits.contains(&crashed.time), "{:?}", crashed.time);
}

fn report(mode: &str, socket: Option<OsString>) -> Value {
    let mut command = child_command(mode);
    if let Some(socket) = socket {
        command.env(SOCKET_VARIABLE, socket);
    }
    let ended = run(command);
    assert!(ended.status.success(), "{:?}", ended.status);
    serde_json::from_str(&ended.said[0]).unwrap()
}

#[test]
fn the_mode_of_the_parent_does_not_count() {
    let report = report("parentWithAnotherMode", None);
    assert_eq!(report["inheritedErrorMode"], "0x12");
    assert_eq!(report["errorMode"], "0x8003");
}

#[test]
fn the_report_says_what_the_start_did() {
    let server = TestServer::start_at(socket_path(sockets()), sockets(), &[]);
    let connected = report("report", Some(server.path.clone().into()));
    assert_eq!(connected["errorMode"], "0x8003");
    assert_eq!(connected["handler"], json!({"state": "attached"}));
    assert_eq!(connected["channel"], json!({"state": "connected"}));
    assert_eq!(connected["leavesDumps"], true);

    let alone = report("report", None);
    assert_eq!(alone["channel"], json!({"state": "notConfigured"}));
    assert_eq!(alone["leavesDumps"], false);

    let nobody_listens = report("report", Some(socket_path(sockets()).into()));
    assert_eq!(
        nobody_listens["channel"],
        json!({"state": "refused", "osError": 10061})
    );
    let too_long = report("report", Some("x".repeat(108).into()));
    assert_eq!(
        too_long["channel"],
        json!({"state": "badPath", "bytes": 108, "limit": 107})
    );
}

#[test]
fn a_second_start_changes_nothing() {
    // Attaching the callback in the test program itself is harmless: nothing crashes here.
    let first = start(Start { socket: None });
    assert!(first.complete());
    assert_eq!(first.channel, Channel::NotConfigured);
    let second = start(Start { socket: None });
    assert!(second.handler.is_err() && !second.complete());
}
