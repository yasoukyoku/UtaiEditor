// SPDX-License-Identifier: GPL-3.0-or-later
//! Child processes for the tests: the test program, started again with a mode that its test `child` carries out.
//!
//! Before anything else a child that ends in a crash gets the error mode of our programs, from `start` or, without the
//! client, by itself. So no test leaves a report of Windows on a developer's machine.
#![allow(dead_code)] // Every test program uses a part of it.
use crate::support::DEADLINE;
use std::{
    env, fs, io,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{self, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};
use utai_crash::SOCKET_VARIABLE;
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        Diagnostics::Debug::GetErrorMode,
        Threading::{GetCurrentThreadId, GetProcessTimes},
    },
};

/// Tells the program what it is to do as a child.
pub const MODE: &str = "UTAI_CRASH_TEST_CHILD";
/// Starts the line that a child writes for the test.
pub const MARK: &str = "child: ";

pub const ACCESS_VIOLATION: u32 = 0xC000_0005;
/// STATUS_STACK_BUFFER_OVERRUN, how a fast-fail ends a process and with it the abort of the C runtime.
pub const FAST_FAIL: u32 = 0xC000_0409;

/// Ends a child that is about to crash, but of which Windows would make a report.
pub fn assert_error_mode() {
    // SAFETY: The call has no conditions.
    assert_eq!(unsafe { GetErrorMode() }, 0x8003);
}

pub fn thread_id() -> u32 {
    // SAFETY: The call has no conditions.
    unsafe { GetCurrentThreadId() }
}

pub fn child_command_of(program: &Path, mode: &str) -> Command {
    let mut command = Command::new(program);
    command
        .args(["--exact", "child", "--nocapture"])
        .env(MODE, mode)
        .env_remove(SOCKET_VARIABLE);
    command
}

pub fn child_command(mode: &str) -> Command {
    child_command_of(&env::current_exe().unwrap(), mode)
}

/// How a child ended.
pub struct Ended {
    pub pid: u32,
    /// The start of the process as a FILETIME.
    pub started: u64,
    pub status: ExitStatus,
    pub time: Duration,
    /// What it wrote for the test, after `MARK`.
    pub said: Vec<String>,
    /// All of stdout.
    pub output: String,
    /// All of stderr.
    pub errors: String,
}

impl Ended {
    pub fn code(&self) -> u32 {
        self.status.code().unwrap().cast_unsigned()
    }
}

pub fn run(mut command: Command) -> Ended {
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
    let output = io::read_to_string(child.stdout.take().unwrap()).unwrap();
    let errors = io::read_to_string(child.stderr.take().unwrap()).unwrap();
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
        output,
        errors,
    }
}

/// A folder for one test, which goes with it.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "crash-{}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        fs::create_dir(&folder).unwrap();
        Self(folder)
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
pub fn sockets() -> &'static Path {
    Path::new(env!("CARGO_TARGET_TMPDIR"))
}
