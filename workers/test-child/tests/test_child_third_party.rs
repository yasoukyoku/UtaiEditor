// SPDX-License-Identifier: GPL-3.0-or-later
//! The third program of the package. Its trees are started only by the tests of the guardian, whose job ends them.
#[path = "support/debug_privilege.rs"]
mod debug_privilege;
mod support;
use std::{
    fs,
    io::{self, BufRead, BufReader},
    process::{Command, Stdio},
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
};

fn exit_code(args: &[&str]) -> Option<i32> {
    let child = support::Guard::spawn(
        Command::new(env!("CARGO_BIN_EXE_test-third-party"))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    child.wait().code()
}

#[test]
fn it_ends_as_it_is_told() {
    assert_eq!(exit_code(&["exit", "7"]), Some(7));
    assert_eq!(exit_code(&["exit", "4294967295"]), Some(-1));
    for args in [
        &[][..],
        &["exit"],
        &["exit", "x"],
        &["idle", "exit"],
        &["clearMode", "8001"],
        &["refuse", "x"],
        &["tree"],
    ] {
        assert_eq!(exit_code(args), Some(2), "{args:?}");
    }
}

#[test]
fn it_can_refuse_everybody_who_opens_it() {
    debug_privilege::give_up();
    let child = support::Guard::spawn(
        Command::new(env!("CARGO_BIN_EXE_test-third-party"))
            .arg("refuse")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    );
    let stdout = child.child.lock().unwrap().stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    let pid = line.trim_end().strip_prefix("refuse ").unwrap();
    let pid: u32 = pid.parse().unwrap();
    assert_eq!(pid, child.child.lock().unwrap().id());
    // SAFETY: The call has no conditions; a handle that it gives would be closed below.
    let opened = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    let error = io::Error::last_os_error();
    if !opened.is_null() {
        // SAFETY: The handle was just opened and is not used again.
        unsafe { CloseHandle(opened) };
    }
    assert!(opened.is_null());
    assert_eq!(error.raw_os_error(), Some(5));
    // The handle of its start keeps its rights, so the guard ends it.
    drop(child);
}

#[test]
fn it_has_neither_a_crash_client_nor_a_link_to_the_guardian() {
    let names = |program: &str| {
        let bytes = fs::read(program).unwrap();
        // The variables with the socket of the dump server and with the pipe of the guardian.
        ["UTAI_CRASH_SOCKET", "UTAI_PIPE_GUARDIAN"].map(|name| {
            bytes
                .windows(name.len())
                .any(|part| part == name.as_bytes())
        })
    };
    assert_eq!(names(env!("CARGO_BIN_EXE_test-child")), [true, true]);
    assert_eq!(
        names(env!("CARGO_BIN_EXE_test-third-party")),
        [false, false]
    );
}
