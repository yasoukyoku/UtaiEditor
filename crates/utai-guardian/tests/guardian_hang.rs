// SPDX-License-Identifier: GPL-3.0-or-later
//! Children that stop sending heartbeats. No test measures a time: that nothing happens to a child is shown beside another one
//! that is silent without an excuse.
mod support;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};
use support::*;
use utai_crash_format::read_dump;
use utai_ipc::RunId;
use windows_sys::Win32::{
    Foundation::{HANDLE, NTSTATUS},
    System::{
        Diagnostics::Debug::{
            DebugActiveProcess, DebugActiveProcessStop, DebugSetProcessKillOnExit,
        },
        Threading::{CREATE_NO_WINDOW, OpenProcess, PROCESS_SUSPEND_RESUME},
    },
};

/// The shortest limit that beats of one second keep with room to spare.
const LIMIT_MS: u64 = 3000;
/// A child that uses the processor now and then is judged after three limits, and the machine can be loaded.
const JUDGED: Duration = Duration::from_secs(45);

/// A plan entry with this limit.
fn limited(mut entry: Value) -> Value {
    entry["heartbeatTimeoutMs"] = LIMIT_MS.into();
    entry
}

/// The fields of the events of this kind about this child.
fn about(lines: &[Value], event: &str, instance: &str) -> Vec<Value> {
    lines
        .iter()
        .filter(|line| line["evt"] == event && line["f"]["instance"] == instance)
        .map(|line| line["f"].clone())
        .collect()
}

/// Waits for the first event of this kind about this child and gives its fields.
fn first(app: &App, test: &Test, event: &str, instance: &str) -> Value {
    let lines = app.until_within(test, JUDGED, |lines| {
        !about(lines, event, instance).is_empty()
    });
    about(&lines, event, instance).remove(0)
}

fn ready(app: &App, test: &Test, instances: &[&str]) {
    app.until(test, |lines| {
        instances
            .iter()
            .all(|instance| !about(lines, "proc.ready", instance).is_empty())
    });
}

#[test]
fn a_child_that_falls_silent_is_reported_and_so_is_its_return() {
    let test = Test::new(120);
    let app = App::start(&test, vec![limited(commanded("child"))], false);
    ready(&app, &test, &["child"]);
    app.command(&test, "child", "silent");
    let hang = first(&app, &test, "proc.hang", "child");
    assert_eq!(hang["action"], "report");
    assert!(hang["silentMs"].as_u64().unwrap() >= LIMIT_MS, "{hang}");
    assert!(hang["cpuMs"].is_u64(), "{hang}");
    app.command(&test, "child", "beat");
    let recovered = first(&app, &test, "proc.recovered", "child");
    // Nothing happened to the process meanwhile.
    let started = app.started(&test, 1).remove(0);
    for field in ["pid", "processStartTime"] {
        assert_eq!(hang[field], started[field]);
        assert_eq!(recovered[field], started[field]);
    }
    app.command(&test, "child", "done");
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let lines = app.logs();
    assert_eq!(about(&lines, "proc.started", "child").len(), 1);
    assert_eq!(about(&lines, "proc.hang", "child").len(), 1);
    let ended = ended_fields(&app, "child");
    assert_eq!(ended["endClass"], "cleanExit");
    let longest = ended["longestSilenceMs"].as_u64().unwrap();
    assert!(longest >= LIMIT_MS, "{ended}");
    app.cleanup();
}

#[test]
fn a_child_that_hangs_is_dumped_from_outside_and_runs_on() {
    let test = Test::new(120);
    let children = [("lock", "holdLock"), ("loop", "busyLoop")]
        .map(|(instance, mode)| limited(entry(instance, &[mode], true)));
    let app = App::start(&test, children.into(), false);
    let folder = app.root.join("logs").join("crash");
    for (instance, mode) in [("lock", "holdLock"), ("loop", "busyLoop")] {
        let written = first(&app, &test, "crash.dumpWritten", instance);
        assert_eq!(written["trigger"], "hangWatchdog");
        let file = written["file"].as_str().unwrap();
        let facts = read_dump(&mut File::open(folder.join(file)).unwrap()).unwrap();
        let started = about(&app.logs(), "proc.started", instance).remove(0);
        assert_eq!(facts.pid, started["pid"].as_u64().map(|pid| pid as u32));
        assert_eq!((facts.thread_id, facts.exception_code), (None, None));
        // The thread that hangs is in it.
        let says = |line: &str| line.starts_with("out trigger ") && line.ends_with(mode);
        let output = app.output_until(&test, instance, |output| output.lines().any(says));
        let line = output.lines().find(|line| says(line)).unwrap();
        let thread: u32 = line.split(' ').nth(2).unwrap().parse().unwrap();
        assert!(
            facts.threads.contains(&thread),
            "{thread} {:?}",
            facts.threads
        );
        // The guardian writes the record after the line of the dump.
        let record = folder.join(file.replace(".dmp", ".json"));
        app.until(&test, |_| record.exists());
        let record: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
        assert_eq!(record["trigger"], "hangWatchdog");
        assert_eq!(record["dumpFile"], file);
        assert_eq!(record["pid"], started["pid"]);
        // It was written while the process ran, and nothing has ended it.
        for field in ["exitCode", "endClass", "noDumpReason"] {
            assert_eq!(record.get(field), None, "{field}");
        }
        assert_eq!(about(&app.logs(), "proc.ended", instance), [json!(null); 0]);
    }
    app.cleanup();
}

#[test]
fn a_child_that_never_connects_has_the_time_of_its_start() {
    let test = Test::new(120);
    let mut mute = entry("mute", &["idle"], true);
    mute["readyTimeoutMs"] = LIMIT_MS.into();
    let app = App::start(&test, vec![mute], false);
    let hang = first(&app, &test, "proc.hang", "mute");
    assert!(hang["silentMs"].as_u64().unwrap() >= LIMIT_MS, "{hang}");
    app.cleanup();
}

/// The report process of the product, in a folder of its own with a library that it needs. Another process holds the file of
/// that library, so the loader of Windows waits for it as for a slow disk. No window comes up, because nobody asks for one.
#[test]
fn a_child_that_windows_still_loads_does_not_hang_and_is_ready_in_the_end() {
    let test = Test::new(120);
    let root = new_root(|run| format!("u{}", &run.as_str()[..4]));
    let [program, library] =
        ["UtaiEditor.exe", "bcrypt.dll"].map(|name| root.join("own").join(name));
    fs::create_dir(root.join("own")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_UtaiEditor"), &program).unwrap();
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    fs::copy(windows.join("System32").join("bcrypt.dll"), &library).unwrap();
    let mut holds = Command::new(test_child());
    holds.arg("holdFile").arg(&library);
    holds.stdin(Stdio::null()).stdout(Stdio::piped());
    let holder = test.spawn(holds.stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW));
    let output = holder.0.lock().unwrap().stdout.take().unwrap();
    let mut said = BufReader::new(output).lines();
    let mut says = || said.next().unwrap().unwrap();
    assert_eq!(says(), "holds");

    let mut loads = entry("loads", &["--report"], true);
    loads["role"] = "report".into();
    loads["exe"] = json!(program);
    let mute = entry("mute", &["idle"], true);
    let children = [loads, mute].map(|mut child| {
        child["readyTimeoutMs"] = LIMIT_MS.into();
        child
    });
    let app = App::start_in(
        root,
        RunId::generate().unwrap(),
        &test,
        children.into(),
        false,
        &[],
    );
    assert_eq!(says(), "wanted");
    // It starts later, and hangs after the same limit.
    first(&app, &test, "proc.hang", "mute");
    assert_eq!(about(&app.logs(), "proc.hang", "loads"), [json!(null); 0]);
    let loading = first(&app, &test, "proc.loading", "loads");
    assert!(
        loading["elapsedMs"].as_u64().unwrap() >= 10_000,
        "{loading}"
    );
    for field in ["cpuMs", "privateBytes"] {
        assert!(loading[field].is_u64(), "{loading}");
    }
    holder.kill();
    ready(&app, &test, &["loads"]);
    let lines = app.logs();
    for (event, times) in [("proc.loading", 1), ("proc.hang", 0), ("proc.ended", 0)] {
        assert_eq!(about(&lines, event, "loads").len(), times, "{event}");
    }
    app.cleanup();
}

/// Holds all threads of a process of the test until it is dropped.
struct Suspended(OwnedHandle);
#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> NTSTATUS;
    fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
}
impl Suspended {
    fn new(pid: u32) -> Self {
        // SAFETY: The pid is that of a running child of the test, and the handle is owned below.
        let raw = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
        assert!(!raw.is_null(), "OpenProcess");
        // SAFETY: A successful open gives a new handle.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: The handle has the right for this call.
        assert_eq!(unsafe { NtSuspendProcess(process.as_raw_handle()) }, 0);
        Self(process)
    }
}
impl Drop for Suspended {
    fn drop(&mut self) {
        // SAFETY: As above. The process may have ended.
        unsafe { NtResumeProcess(self.0.as_raw_handle()) };
    }
}

/// Is the debugger of a process of the test until it is dropped, on the same thread. It takes no event of the process, so the
/// process stands still from the start.
struct Debugged(u32);
impl Debugged {
    fn new(pid: u32) -> Self {
        // SAFETY: The pid is that of a running child of the test, and the two calls have no other conditions.
        unsafe {
            assert_ne!(DebugActiveProcess(pid), 0, "DebugActiveProcess");
            DebugSetProcessKillOnExit(0);
        }
        Self(pid)
    }
}
impl Drop for Debugged {
    fn drop(&mut self) {
        // SAFETY: This thread attached to the process.
        unsafe { DebugActiveProcessStop(self.0) };
    }
}

#[test]
fn only_a_silence_without_an_excuse_is_a_hang() {
    let test = Test::new(120);
    let mut children: Vec<_> = ["held", "debugged", "busy", "control"]
        .map(|instance| limited(commanded(instance)))
        .into();
    children.push(limited(entry("outside", &["idle"], false)));
    let app = App::start(&test, children, false);
    let excused = ["held", "debugged", "busy", "outside"];
    ready(&app, &test, &excused);
    let pid = |instance: &str| {
        let started = about(&app.logs(), "proc.started", instance).remove(0);
        started["pid"].as_u64().unwrap() as u32
    };
    app.command(&test, "busy", "busy 3600000");
    let held = Suspended::new(pid("held"));
    let debugged = Debugged::new(pid("debugged"));
    app.command(&test, "control", "silent");

    first(&app, &test, "proc.hang", "control");
    let lines = app.logs();
    for instance in excused {
        for event in ["proc.hang", "proc.recovered"] {
            assert_eq!(about(&lines, event, instance), [json!(null); 0], "{event}");
        }
    }
    let reason = |instance| -> Vec<_> {
        let told = about(&lines, "proc.unwatched", instance);
        told.iter().map(|fields| fields["reason"].clone()).collect()
    };
    assert_eq!(reason("held"), ["suspended"]);
    assert_eq!(reason("debugged"), ["debugger"]);
    for instance in ["busy", "control", "outside"] {
        assert_eq!(reason(instance), [json!(null); 0], "{instance}");
    }
    drop((held, debugged));
    app.cleanup();
}
