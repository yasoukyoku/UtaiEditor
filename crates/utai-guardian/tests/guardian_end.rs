// SPDX-License-Identifier: GPL-3.0-or-later
//! What a user can do while the program still waits for the web engine of the shell that was closed (docs/dev/guardian.md,
//! "The end of the program").
mod support;
use serde_json::Value;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use support::*;
use utai_ipc::RunId;
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::*,
};

/// A shell that does what the test tells it, core and audio. `run` makes their names, and so those of their files, differ
/// from run to run.
fn program(run: &str) -> Vec<Value> {
    let named = |role: &str| format!("{role}-{run}");
    let mut children = vec![
        commanded(&named("shell")),
        entry(&named("core"), &["connect"], true),
        entry(&named("audio"), &["connect"], true),
    ];
    for (child, role) in children.iter_mut().zip(["shell", "core", "audio"]) {
        child["role"] = role.into();
    }
    children
}

/// How often this run has written this event.
fn count(app: &App, lines: &[Value], event: &str) -> usize {
    let lines = lines.iter().filter(|line| line["run"] == app.run.as_str());
    lines.filter(|line| line["evt"] == event).count()
}

#[test]
fn a_second_start_works_while_the_first_one_waits_for_the_web_engine_of_its_shell() {
    let test = Test::new();
    let first = App::start(&test, program("a"), false);
    first.command(&test, "shell-a", "ready");
    first.command(&test, "shell-a", "start idle");
    let started = first.output_until(&test, "shell-a", |output| output.contains("out started "));
    let (_, pid) = started.rsplit_once("out started ").unwrap();
    // SAFETY: A successful call gives one handle, which is owned from then on. Nobody else can have the pid, because the
    // process ends only through this handle or with the job.
    let engine = unsafe {
        let access = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
        let raw = OpenProcess(access, 0, pid.trim().parse().unwrap());
        assert!(!raw.is_null());
        OwnedHandle::from_raw_handle(raw)
    };
    first.until(&test, |lines| count(&first, lines, "proc.ready") == 3);
    first.command(&test, "shell-a", "done");
    first.until(&test, |lines| count(&first, lines, "proc.ended") == 3);
    // It waits only for a while, so it stands still from here on, however long the second start takes.
    let held = Suspended::new(first.process.pid());
    // The guardian says this right before it ends what the shell left running.
    assert_eq!(count(&first, &first.logs(), "job.leftRunning"), 0);

    let run = RunId::generate().unwrap();
    let second = App::start_in(first.root.clone(), run, &test, program("b"), false, &[]);
    second.command(&test, "shell-b", "ready");
    second.until(&test, |lines| count(&second, lines, "proc.ready") == 3);
    // SAFETY: The handle is held and has the right to wait.
    let waited = unsafe { WaitForSingleObject(engine.as_raw_handle(), 0) };
    assert_eq!(waited, WAIT_TIMEOUT);
    assert!(first.process.alive());

    // SAFETY: The handle is held and has the rights to end the process and to wait.
    let ended = unsafe {
        assert_ne!(TerminateProcess(engine.as_raw_handle(), 0), 0);
        WaitForSingleObject(engine.as_raw_handle(), HANG.as_millis() as u32)
    };
    assert_eq!(ended, WAIT_OBJECT_0);
    // Its time may be over now. It looks for the engine before that.
    drop(held);
    assert!(first.process.wait(&test, HANG).success());
    second.command(&test, "shell-b", "done");
    assert!(second.process.wait(&test, HANG).success());
    let lines = first.logs();
    for app in [&first, &second] {
        let ends = lines.iter().filter(|line| line["run"] == app.run.as_str());
        let ends = ends.filter(|line| line["evt"] == "proc.ended");
        let classes: Vec<_> = ends.map(|line| line["f"]["endClass"].clone()).collect();
        assert_eq!(classes, ["cleanExit"; 3]);
        for (event, times) in [
            ("quit.begun", 1),
            ("guardian.exiting", 1),
            ("proc.overdue", 0),
            ("job.leftRunning", 0),
        ] {
            assert_eq!(count(app, &lines, event), times, "{event}");
        }
    }
    drop(second);
    first.cleanup();
}
