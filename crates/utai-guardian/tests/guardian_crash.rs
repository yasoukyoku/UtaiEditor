// SPDX-License-Identifier: GPL-3.0-or-later
//! The guardian's dump server with real processes. A child that crashes here has the error mode of the guardian and sets
//! it itself as well, so Windows makes no report of it.
mod support;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Barrier, PoisonError},
    thread,
    time::{Duration, Instant, SystemTime},
};
use support::*;
use utai_crash::{Connection, DUMP_WAIT_MS, DumpOutcome};
use utai_crash_format::{
    Announcement, DUMP_SUFFIX, DumpFacts, PANIC_DUMP_CODE, SOCKET_PATH_MAX_BYTES, Trigger,
    announcement_message, crash_frame, crash_request, filetime, panic_frame, parse_stem, read_dump,
};
use utai_ipc::RunId;
use windows_sys::Win32::{Foundation::EXCEPTION_ACCESS_VIOLATION, System::Threading::*};

/// What the path of the socket has after the root of the app: `\data\temp\c-<run>.sock`.
const SOCKET_TAIL_BYTES: usize = 26;
const NO_POINTERS: u64 = 0;

fn events(lines: &[Value], event: &str) -> Vec<Value> {
    lines
        .iter()
        .filter(|line| line["evt"] == event)
        .map(|line| line["f"].clone())
        .collect()
}

fn socket(app: &App, test: &Test) -> PathBuf {
    let lines = app.until(test, |lines| {
        !events(lines, "crash.channelReady").is_empty()
    });
    let ready = &events(&lines, "crash.channelReady")[0];
    let path = ready["path"].as_str().unwrap();
    let temp = app.root.join("data").join("temp");
    let name = format!("c-{}.sock", &app.run.as_str()[..8]);
    assert_eq!(Path::new(path), temp.join(name));
    assert_eq!(ready["bytes"], path.len());
    assert_eq!(ready["limit"], SOCKET_PATH_MAX_BYTES);
    path.into()
}

/// Starts children that idle, and waits until they do: Windows cannot write the dump of a process that it is still
/// starting. The values are the fields of their `proc.started`.
fn idling(test: &Test, names: &[&str]) -> (App, Vec<Value>) {
    let children = names.iter().map(|name| entry(name, &["idle"], false));
    let app = App::start(test, children.collect(), false);
    let children = app.started(test, names.len());
    for name in names {
        app.output_until(test, name, |output| output.contains("idle ready"));
    }
    (app, children)
}

fn send(socket: &Path, frame: &[u8]) -> DumpOutcome {
    Connection::connect(socket.as_os_str())
        .unwrap()
        .request(frame, DUMP_WAIT_MS)
}

/// What a client in the child would announce. `child` has the fields of its `proc.started`.
fn announcement(child: &Value, trigger: Trigger) -> Announcement {
    Announcement {
        trigger,
        pid: child["pid"].as_u64().unwrap().try_into().unwrap(),
        // Without exception pointers the dump names no thread.
        thread_id: 1,
        process_start_time: child["processStartTime"].as_str().unwrap().parse().unwrap(),
        request_time: filetime(SystemTime::now()),
        exception_code: match trigger {
            Trigger::CrashHandler => EXCEPTION_ACCESS_VIOLATION.cast_unsigned(),
            Trigger::PanicHook => PANIC_DUMP_CODE,
        },
    }
}

fn crash_files(app: &App) -> BTreeSet<String> {
    match fs::read_dir(app.root.join("logs").join("crash")) {
        Ok(entries) => entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect(),
        Err(error) => {
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
            BTreeSet::new()
        }
    }
}

/// Reads the dump of a `crash.dumpWritten` and checks what that line says about it.
fn dump(app: &App, written: &Value) -> DumpFacts {
    let name = written["file"].as_str().unwrap();
    let path = app.root.join("logs").join("crash").join(name);
    let facts = read_dump(&mut File::open(path).unwrap()).unwrap();
    assert_eq!(written["dumpBytes"], facts.bytes);
    assert_eq!(written["pid"], json!(facts.pid));
    let named = parse_stem(name.strip_suffix(DUMP_SUFFIX).unwrap()).unwrap();
    assert_eq!(written["instance"], named.instance);
    assert_eq!(facts.pid, Some(named.pid));
    facts
}

fn ends_well(app: &App, test: &Test) -> Vec<Value> {
    assert!(app.process.wait(test, Duration::from_secs(45)).success());
    let lines = app.logs();
    assert_eq!(lines.last().unwrap()["evt"], "guardian.exiting");
    // The server went in order and took its socket along.
    assert_eq!(events(&lines, "crash.channelFailed"), [json!(null); 0]);
    let temp = fs::read_dir(app.root.join("data").join("temp")).unwrap();
    let sockets = temp.filter(|entry| {
        let name = entry.as_ref().unwrap().file_name();
        name.to_str().unwrap().ends_with(".sock")
    });
    assert_eq!(sockets.count(), 0);
    lines
}

#[test]
fn every_crash_that_asks_leaves_a_dump_of_its_thread() {
    let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
    let test = Test::new(60);
    // The trigger of test-child, and the exception that its client sees (docs/dev/crash-capture.md).
    let cases = [
        ("av", "accessViolation", Some(0xC000_0005)),
        ("stack", "stackOverflow", Some(0xC000_00FD)),
        (
            "stack-thread",
            "stackOverflow --thread",
            Some(0xC000_00FD_u32),
        ),
        ("heap", "heapCorruption", Some(0xC000_0374)),
        ("abort", "abort", Some(0x4000_0015)),
        ("purecall", "purecall", Some(0xC000_0025)),
        ("invalid", "invalidParameter", Some(0xC000_000D)),
        ("cpp", "cppException", Some(0xE06D_7363)),
        ("cpp-again", "cppException --rethrow", Some(0xE06D_7363)),
        ("cpp-thread", "cppException --thread", Some(0xE06D_7363)),
        ("panic", "panic", Some(PANIC_DUMP_CODE)),
        ("fast", "fastFail --code 2", None),
        ("rust-abort", "rustAbort", None),
    ];
    let mut children: Vec<_> = cases
        .iter()
        .map(|(instance, trigger, _)| {
            entry(instance, &trigger.split(' ').collect::<Vec<_>>(), false)
        })
        .collect();
    // Windows changes how the heap of a program works that corrupted it three times in an hour, and it tells programs
    // apart by their path. So this process is one of a copy that never ran.
    let copies = new_root(|run| format!("uh-{}", &run.as_str()[..8]));
    let copy = copies.join("test-child.exe");
    fs::copy(test_child(), &copy).unwrap();
    let heap = children
        .iter_mut()
        .find(|child| child["instance"] == "heap");
    heap.unwrap()["exe"] = json!(copy);
    let app = App::start(&test, children, false);
    let lines = ends_well(&app, &test);

    let started = events(&lines, "proc.started");
    let requested = events(&lines, "crash.dumpRequested");
    let written = events(&lines, "crash.dumpWritten");
    let of = |list: &[Value], instance: &str| -> Option<Value> {
        let found: Vec<_> = list
            .iter()
            .filter(|fields| fields["instance"] == instance)
            .collect();
        assert!(found.len() <= 1, "{found:?}");
        found.first().map(|&fields| fields.clone())
    };
    let mut names = BTreeSet::new();
    for (instance, trigger, exception) in cases {
        let child = of(&started, instance).unwrap();
        assert_eq!(child["crashChannel"], true);
        let output = app.output(instance);
        let thread: u32 = output
            .lines()
            .filter_map(|line| line.strip_prefix("out trigger ")?.split_once(' '))
            .find(|(_, named)| *named == trigger)
            .unwrap_or_else(|| panic!("{instance}: {output}"))
            .0
            .parse()
            .unwrap();
        let (request, dumped) = (of(&requested, instance), of(&written, instance));
        let Some(exception) = exception else {
            assert_eq!((request, dumped), (None, None));
            continue;
        };
        let (request, dumped) = (request.unwrap(), dumped.unwrap());
        for fields in [&request, &dumped] {
            assert_eq!(fields["role"], "test");
            assert_eq!(fields["pid"], child["pid"]);
            assert_eq!(fields["thread"], thread);
            assert_eq!(fields["exceptionCode"], format!("0x{exception:08X}"));
            let asked_by = if instance == "panic" {
                "panicHook"
            } else {
                "crashHandler"
            };
            assert_eq!(fields["trigger"], asked_by);
        }
        let text = (instance == "panic").then_some("test-child panics because a test wants it");
        assert_eq!(request.get("message").and_then(Value::as_str), text);
        assert_eq!(dumped["processStartTime"], child["processStartTime"]);
        let facts = dump(&app, &dumped);
        assert_eq!(facts.thread_id, Some(thread), "{instance}");
        assert_eq!(facts.exception_code, Some(exception), "{instance}");
        assert!(facts.threads.contains(&thread));
        names.insert(dumped["file"].as_str().unwrap().to_owned());
    }
    assert_eq!(names.len(), 11);
    // Nothing else is there, such as a part of a dump.
    assert_eq!(crash_files(&app), names);
    app.cleanup();
    remove_folder(&copies);
}

#[test]
fn processes_that_ask_at_once_each_get_their_own_dump() {
    let test = Test::new(60);
    let names = ["one", "two", "three", "four"];
    let (app, children) = idling(&test, &names);
    let socket = socket(&app, &test);
    let ready = Barrier::new(names.len());
    let outcomes: Vec<_> = thread::scope(|scope| {
        let clients: Vec<_> = children
            .iter()
            .map(|child| {
                let (ready, socket) = (&ready, &socket);
                scope.spawn(move || {
                    let frame = crash_frame(&announcement(child, Trigger::CrashHandler), 0);
                    let connection = Connection::connect(socket.as_os_str()).unwrap();
                    ready.wait();
                    connection.request(&frame, 20_000)
                })
            })
            .collect();
        clients
            .into_iter()
            .map(|client| client.join().unwrap())
            .collect()
    });
    assert_eq!(outcomes, [DumpOutcome::Acknowledged; 4]);
    let lines = app.until(&test, |lines| {
        events(lines, "crash.dumpWritten").len() == names.len()
    });
    let written = events(&lines, "crash.dumpWritten");
    for child in &children {
        let own: Vec<_> = written
            .iter()
            .filter(|fields| fields["pid"] == child["pid"])
            .collect();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0]["instance"], child["instance"]);
        dump(&app, own[0]);
    }
    assert_eq!(crash_files(&app).len(), names.len());
    app.cleanup();
}

#[test]
fn only_a_process_of_this_guardian_gets_a_dump_and_only_of_itself() {
    let test = Test::new(60);
    // SAFETY: The pseudo-handle is valid for this process and is not owned.
    let own_start = creation_time(unsafe { GetCurrentProcess() });
    let foreign = [
        "--pid",
        &std::process::id().to_string(),
        "--start",
        &own_start,
    ]
    .map(String::from);
    let foreign: Vec<_> = ["requestDump", "--trigger", "crashHandler"]
        .into_iter()
        .chain(foreign.iter().map(String::as_str))
        .collect();
    let app = App::start(
        &test,
        vec![
            entry("idle", &["idle"], false),
            entry("other", &["idle"], false),
            entry("foreign", &foreign, false),
            entry("late", &["requestDump", "--start", "17"], false),
            entry("silent", &["requestDump", "--silent"], false),
        ],
        false,
    );
    let children = app.started(&test, 5);
    let ended = |lines: &[Value]| events(lines, "proc.ended").len() == 3;
    let lines = app.until(&test, ended);
    for idle in ["idle", "other"] {
        app.output_until(&test, idle, |output| output.contains("idle ready"));
    }
    let refusals: BTreeSet<_> = events(&lines, "crash.requestRefused")
        .iter()
        .map(|fields| (fields["pid"].as_u64(), fields["reason"].to_string()))
        .collect();
    let pid = |place: usize| children[place]["pid"].as_u64();
    let own_pid = Some(u64::from(std::process::id()));
    assert_eq!(
        refusals,
        BTreeSet::from([
            (own_pid, "\"notInJob\"".into()),
            (pid(3), "\"unknownProcess\"".into()),
            (None, "\"notAnnounced\"".into()),
        ])
    );
    assert_eq!(events(&lines, "crash.dumpRequested"), [json!(null); 0]);
    // Nothing was written, not even for a moment: the server makes the folder with its first file.
    assert!(!app.root.join("logs").join("crash").exists());
    // Each did ask, and was not held up.
    for instance in ["foreign", "late", "silent"] {
        let output = app.output(instance);
        assert!(output.contains("out dump acknowledged"), "{output}");
    }

    // An announcement that is true, and a request for another process.
    let socket = socket(&app, &test);
    let idle = announcement(&children[0], Trigger::CrashHandler);
    let mut other = announcement(&children[1], Trigger::CrashHandler);
    let request = |of: &Announcement| crash_request(NO_POINTERS, of.pid, of.thread_id, 0);
    let mut frame = announcement_message(&idle, "");
    frame.extend(request(&other));
    assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
    assert_eq!(crash_files(&app), BTreeSet::new());
    // A process that is refused, while the first one still waits.
    other.process_start_time = 17;
    let frame = crash_frame(&other, NO_POINTERS);
    assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
    assert_eq!(crash_files(&app), BTreeSet::new());
    // The one that waits gets its dump.
    assert_eq!(send(&socket, &request(&idle)), DumpOutcome::Acknowledged);
    let lines = app.until(&test, |lines| {
        !events(lines, "crash.dumpWritten").is_empty()
    });
    let written = events(&lines, "crash.dumpWritten");
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["instance"], "idle");
    dump(&app, &written[0]);
    app.cleanup();
}

#[test]
fn a_process_gets_four_dumps_for_panics_and_still_one_for_its_crash() {
    let test = Test::new(60);
    let (app, children) = idling(&test, &["idle"]);
    let child = &children[0];
    let socket = socket(&app, &test);
    for number in 1..=5 {
        let frame = panic_frame(
            &announcement(child, Trigger::PanicHook),
            &format!("panic {number}"),
            NO_POINTERS,
        );
        assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
    }
    let crash = crash_frame(&announcement(child, Trigger::CrashHandler), NO_POINTERS);
    assert_eq!(send(&socket, &crash), DumpOutcome::Acknowledged);
    let lines = app.until(&test, |lines| events(lines, "crash.dumpWritten").len() == 5);
    let written = events(&lines, "crash.dumpWritten");
    let triggers: Vec<_> = written.iter().map(|fields| &fields["trigger"]).collect();
    let panics = ["panicHook"; 4];
    assert_eq!(triggers, [&panics[..], &["crashHandler"]].concat());
    for fields in &written {
        dump(&app, fields);
    }
    let requested = events(&lines, "crash.dumpRequested");
    assert_eq!(requested[3]["message"], "panic 4");
    assert_eq!(requested.len(), 5);
    // One line for the request, not a second one because it came without an accepted announcement.
    assert_eq!(
        events(&lines, "crash.requestRefused"),
        [json!({"pid": child["pid"], "reason": "panicLimit", "repeats": 1})]
    );
    assert_eq!(crash_files(&app).len(), 5);
    app.cleanup();
}

/// An app whose socket has a path of this many bytes, with a child that asks for a dump and one that says what it got.
fn app_with_a_socket_path_of(bytes: usize, test: &Test) -> App {
    let parent = std::env::temp_dir().join("x").as_os_str().len() - 1;
    let name = (bytes - SOCKET_TAIL_BYTES).checked_sub(parent);
    let name = name.filter(|&name| name >= 5).unwrap_or_else(|| {
        panic!("the folder for temporary files has a path of {parent} bytes, which is too long")
    });
    let root = new_root(|run| format!("u{}{}", run.as_str(), "a".repeat(name))[..name].into());
    let children = vec![
        entry("env", &["printEnv"], false),
        entry("panic", &["panic"], false),
    ];
    let run = RunId::generate().unwrap();
    App::start_in(root, run, test, children, false, &[])
}

fn socket_variable(app: &App) -> Option<String> {
    let output = app.output("env");
    let value = output
        .lines()
        .find_map(|line| line.strip_prefix("out UTAI_CRASH_SOCKET="));
    value.map(Into::into)
}

#[test]
fn the_longest_path_that_a_socket_can_have_works() {
    let test = Test::new(60);
    let app = app_with_a_socket_path_of(SOCKET_PATH_MAX_BYTES, &test);
    let lines = ends_well(&app, &test);
    let ready = &events(&lines, "crash.channelReady")[0];
    assert_eq!(ready["bytes"], 107);
    assert_eq!(socket_variable(&app).as_deref(), ready["path"].as_str());
    let written = events(&lines, "crash.dumpWritten");
    assert_eq!(written.len(), 1);
    dump(&app, &written[0]);
    app.cleanup();
}

#[test]
fn an_app_whose_path_is_too_long_runs_without_dumps() {
    let test = Test::new(60);
    let app = app_with_a_socket_path_of(SOCKET_PATH_MAX_BYTES + 1, &test);
    let error = runs_without_dumps(&app, &test);
    assert_eq!(error["code"], "CRASH_CHANNEL_PATH_TOO_LONG");
    let name = format!("c-{}.sock", &app.run.as_str()[..8]);
    let path = app.root.join("data").join("temp").join(name);
    assert_eq!(
        error["params"],
        json!({"path": path, "bytes": 108, "limit": 107})
    );
    app.cleanup();
}

/// Checks the run of [`app_with_a_socket_path_of`] and gives the error of its dump server.
fn runs_without_dumps(app: &App, test: &Test) -> Value {
    // The app itself ends as always. The panic is that of a child.
    assert!(app.process.wait(test, Duration::from_secs(45)).success());
    let lines = app.logs();
    let failed: Vec<_> = lines
        .iter()
        .filter(|line| line["evt"] == "crash.channelFailed")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["lvl"], "error");
    let error = failed[0]["f"]["error"].clone();
    assert_eq!(failed[0]["code"], error["code"]);
    let started = events(&lines, "proc.started");
    assert_eq!(started.len(), 2);
    for child in started {
        assert_eq!(child["crashChannel"], false);
    }
    assert_eq!(socket_variable(app), None);
    assert_eq!(events(&lines, "proc.ended").len(), 2);
    assert_eq!(crash_files(app), BTreeSet::new());
    error
}

#[test]
fn a_folder_at_the_place_of_the_socket_is_left_alone() {
    let test = Test::new(60);
    let root = new_root(|run| format!("u{}", &run.as_str()[..4]));
    let run = RunId::generate().unwrap();
    let place = root
        .join("data")
        .join("temp")
        .join(format!("c-{}.sock", &run.as_str()[..8]));
    fs::create_dir_all(&place).unwrap();
    let children = vec![
        entry("env", &["printEnv"], false),
        entry("panic", &["panic"], false),
    ];
    let app = App::start_in(root, run, &test, children, false, &[]);
    let error = runs_without_dumps(&app, &test);
    assert_eq!(error["code"], "CRASH_CHANNEL_FAILED");
    assert_eq!(error["params"]["call"], "bind");
    assert_ne!(error["params"]["os_error"], 0);
    assert!(place.is_dir());
    app.cleanup();
}

#[test]
fn a_path_that_is_not_ascii_works() {
    let test = Test::new(60);
    // U+6B4C, "song": three bytes in the path of the socket.
    let root = new_root(|run| format!("\u{6B4C}{}", &run.as_str()[..2]));
    let run = RunId::generate().unwrap();
    let children = vec![entry("panic", &["panic"], false)];
    let app = App::start_in(root, run, &test, children, false, &[]);
    let lines = ends_well(&app, &test);
    let written = events(&lines, "crash.dumpWritten");
    assert_eq!(written.len(), 1);
    dump(&app, &written[0]);
    app.cleanup();
}

#[test]
fn a_server_that_ended_comes_back_and_writes_dumps() {
    let test = Test::new(60);
    let (app, children) = idling(&test, &["idle"]);
    let child = &children[0];
    let socket = socket(&app, &test);
    // A crash request of four bytes instead of twenty, which minidumper cannot read.
    let broken = [0, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4];
    assert_eq!(send(&socket, &broken), DumpOutcome::ConnectionLost);
    let lines = app.until(&test, |lines| {
        !events(lines, "crash.channelRestarted").is_empty()
    });
    assert_eq!(events(&lines, "crash.channelStopped").len(), 1);
    let crash = crash_frame(&announcement(child, Trigger::CrashHandler), NO_POINTERS);
    assert_eq!(send(&socket, &crash), DumpOutcome::Acknowledged);
    let lines = app.until(&test, |lines| {
        !events(lines, "crash.dumpWritten").is_empty()
    });
    dump(&app, &events(&lines, "crash.dumpWritten")[0]);
    app.cleanup();
}

#[test]
fn a_dump_that_fails_is_an_error_with_a_code_and_leaves_no_file() {
    let test = Test::new(60);
    let (app, children) = idling(&test, &["idle"]);
    let child = &children[0];
    let socket = socket(&app, &test);
    // Windows cannot read the exception at this address of the process.
    let nowhere = 16;
    let crash = crash_frame(&announcement(child, Trigger::CrashHandler), nowhere);
    assert_eq!(send(&socket, &crash), DumpOutcome::Acknowledged);
    // Now nobody can make a file.
    let folder = app.root.join("logs").join("crash");
    assert_eq!(crash_files(&app), BTreeSet::new());
    fs::remove_dir(&folder).unwrap();
    fs::write(&folder, b"in the way").unwrap();
    let crash = crash_frame(&announcement(child, Trigger::CrashHandler), NO_POINTERS);
    assert_eq!(send(&socket, &crash), DumpOutcome::Acknowledged);
    let failed = |lines: &[Value]| -> Vec<Value> {
        let failed = lines
            .iter()
            .filter(|line| line["evt"] == "crash.dumpFailed");
        failed.cloned().collect()
    };
    let lines = app.until(&test, |lines| failed(lines).len() == 2);
    for (line, call) in failed(&lines)
        .iter()
        .zip(["MiniDumpWriteDump", "CreateDirectoryW"])
    {
        assert_eq!(line["lvl"], "error");
        assert_eq!(line["code"], "CRASH_DUMP_FAILED");
        assert_eq!(line["f"]["pid"], child["pid"]);
        let params = &line["f"]["error"]["params"];
        assert_eq!(params["role"], "test");
        assert_eq!(params["call"], call);
        assert_ne!(params["os_error"], 0);
    }
    assert_eq!(events(&lines, "crash.dumpWritten"), [json!(null); 0]);
    app.cleanup();
}

#[test]
fn a_silent_client_does_not_hold_up_the_end_of_the_guardian() {
    let test = Test::new(60);
    let app = App::start(
        &test,
        vec![entry(
            "short",
            &["connect", "--exit-after-ms", "1500"],
            true,
        )],
        false,
    );
    let socket = socket(&app, &test);
    let silent = Connection::connect(socket.as_os_str()).unwrap();
    app.until(&test, |lines| !events(lines, "proc.ended").is_empty());
    let begun = Instant::now();
    let lines = ends_well(&app, &test);
    // Less than the server's thread gets to end.
    assert!(
        begun.elapsed() < Duration::from_secs(2),
        "{:?}",
        begun.elapsed()
    );
    assert_eq!(events(&lines, "crash.channelStopped"), [json!(null); 0]);
    drop(silent);
    app.cleanup();
}

#[test]
fn a_child_that_ends_before_its_dump_is_finished_is_noted() {
    let test = Test::new(60);
    let app = App::start(
        &test,
        vec![entry(
            "short",
            &["connect", "--exit-after-ms", "1500"],
            true,
        )],
        false,
    );
    let child = &app.started(&test, 1)[0];
    let socket = socket(&app, &test);
    // The announcement comes, and its request never does.
    let message = announcement_message(&announcement(child, Trigger::CrashHandler), "");
    let connection = Connection::connect(socket.as_os_str()).unwrap();
    assert_eq!(connection.request(&message, 10), DumpOutcome::TimedOut);
    let lines = ends_well(&app, &test);
    let interrupted = events(&lines, "crash.dumpInterrupted");
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0]["instance"], "short");
    assert_eq!(interrupted[0]["trigger"], "crashHandler");
    app.cleanup();
}
