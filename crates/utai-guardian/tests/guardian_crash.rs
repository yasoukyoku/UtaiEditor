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
    Announcement, DUMP_SUFFIX, DumpFacts, PANIC_DUMP_CODE, RECORD_SUFFIX, SOCKET_PATH_MAX_BYTES,
    TICKS_PER_MS, Trigger, announcement_message, crash_frame, crash_request, filetime, panic_frame,
    parse_stem, read_dump, stem,
};
use utai_ipc::RunId;
use utai_protocol::{runtime::decode, types::DumpMetadata};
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

/// What is there of dumps, also of one that is not whole.
fn dump_files(app: &App) -> BTreeSet<String> {
    let mut files = crash_files(app);
    files.retain(|name| !name.ends_with(RECORD_SUFFIX));
    files
}

/// Reads a record and checks that the contract knows everything in it and that its name is that of its dump.
fn record(app: &App, name: &str) -> Value {
    let bytes = fs::read(app.root.join("logs").join("crash").join(name)).unwrap();
    let (record, unknown) = decode::<DumpMetadata>("DumpMetadata", &bytes).unwrap();
    assert_eq!(unknown, 0);
    let stem = name.strip_suffix(RECORD_SUFFIX).unwrap();
    let named = parse_stem(stem).unwrap();
    assert_eq!(record.instance, Some(named.instance));
    assert_eq!(record.pid, named.pid);
    if let Some(file) = &record.dump_file {
        assert_eq!(file, &format!("{stem}{DUMP_SUFFIX}"));
        let path = app.root.join("logs").join("crash").join(file);
        assert_eq!(record.dump_bytes, Some(fs::metadata(path).unwrap().len()));
    }
    assert!(record.dump_file.is_some() != record.no_dump_reason.is_some());
    serde_json::from_slice(&bytes).unwrap()
}

/// The records of the crashes of this child, the oldest first.
fn records(app: &App, instance: &str) -> Vec<Value> {
    let is_of_it = |name: &&String| {
        let stem = name.strip_suffix(RECORD_SUFFIX);
        stem.is_some_and(|stem| parse_stem(stem).unwrap().instance == instance)
    };
    let files = crash_files(app);
    let names = files.iter().filter(is_of_it);
    names.map(|name| record(app, name)).collect()
}

/// The only record of this child, which has to say the same as its `proc.ended`.
fn only_record(app: &App, instance: &str) -> Value {
    let mut records = records(app, instance);
    assert_eq!(records.len(), 1, "{records:?}");
    let record = records.remove(0);
    let ended = ended_fields(app, instance);
    for field in [
        "role",
        "pid",
        "processStartTime",
        "exitCode",
        "exitCodeName",
        "endClass",
    ] {
        assert_eq!(record.get(field), ended.get(field), "{instance}: {field}");
    }
    // No panic ends a process with 0, so the end says nothing about one that was caught.
    let was_caught = record["trigger"] == "panicHook" && record["exitCode"] == "0x00000000";
    let reason = record.get("noDumpReason").filter(|_| !was_caught);
    assert_eq!(ended.get("noDumpReason"), reason, "{instance}");
    assert_eq!(record["logTail"], ended["lastLogLines"]);
    let dump = record.get("dumpFile").map(|file| {
        let crashes = app.root.join("logs").join("crash");
        json!(crashes.join(file.as_str().unwrap()))
    });
    assert_eq!(ended.get("dumpPath"), dump.as_ref());
    record
}

fn until_ended(app: &App, test: &Test, instance: &str) {
    app.until(test, |lines| {
        events(lines, "proc.ended")
            .iter()
            .any(|fields| fields["instance"] == instance)
    });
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
        // With a job of its own inside that of the guardian.
        ("shell", "accessViolation", Some(0xC000_0005)),
    ];
    // The server writes one dump after the other, and a process waits `DUMP_WAIT_MS` for its own. On a slow machine that is
    // not long enough for many of them at once.
    for group in cases.chunks(4) {
        crash_at_once(group);
    }
}

fn crash_at_once(cases: &[(&str, &str, Option<u32>)]) {
    let test = Test::new(60);
    let role_of = |instance| match instance {
        "shell" => "shell",
        _ => "test",
    };
    let mut children: Vec<_> = cases
        .iter()
        .map(|(instance, trigger, _)| {
            let mut entry = entry(instance, &trigger.split(' ').collect::<Vec<_>>(), false);
            entry["role"] = role_of(instance).into();
            entry
        })
        .collect();
    // Windows changes how the heap of a program works that corrupted it three times in an hour, and it tells programs
    // apart by their path. So this process is one of a copy that never ran.
    let copies = new_root(|run| format!("uh-{}", &run.as_str()[..8]));
    let copy = copies.join("test-child.exe");
    fs::copy(test_child(), &copy).unwrap();
    if let Some(heap) = children
        .iter_mut()
        .find(|child| child["instance"] == "heap")
    {
        heap["exe"] = json!(copy);
    }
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
    for &(instance, trigger, exception) in cases {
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
        let record = only_record(&app, instance);
        let Some(exception) = exception else {
            assert_eq!((request, dumped), (None, None));
            assert_eq!(record["noDumpReason"], "notRequested");
            assert_eq!(record.get("trigger"), None);
            continue;
        };
        let (Some(request), Some(dumped)) = (request, dumped) else {
            panic!("{instance} has no dump: {lines:?}");
        };
        for fields in [&request, &dumped] {
            assert_eq!(fields["role"], role_of(instance));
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
        assert_eq!(record.get("panicMessage").and_then(Value::as_str), text);
        assert_eq!(record["trigger"], dumped["trigger"]);
        assert_eq!(record["exceptionCode"], dumped["exceptionCode"]);
        assert_eq!(record["dumpFile"], dumped["file"]);
        // A program that panics ends with the code of a panic, which is a crash as well.
        assert_eq!(record["endClass"], "nativeCrash", "{instance}");
        assert_eq!(dumped["processStartTime"], child["processStartTime"]);
        let facts = dump(&app, &dumped);
        assert_eq!(facts.thread_id, Some(thread), "{instance}");
        assert_eq!(facts.exception_code, Some(exception), "{instance}");
        assert!(facts.threads.contains(&thread));
        names.insert(dumped["file"].as_str().unwrap().to_owned());
    }
    let asked = cases.iter().filter(|(.., exception)| exception.is_some());
    assert_eq!(names.len(), asked.count());
    // Nothing else is there, such as a part of a dump.
    assert_eq!(dump_files(&app), names);
    assert_eq!(crash_files(&app).len(), names.len() + cases.len());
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
    // The only file is the record of the child whose own request was refused.
    assert_eq!(crash_files(&app).len(), 1);
    let late = only_record(&app, "late");
    assert_eq!(late["noDumpReason"], "refused");
    assert_eq!(late["noDumpDetail"], "unknownProcess");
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
    assert_eq!(dump_files(&app), BTreeSet::new());
    // A process that is refused, while the first one still waits.
    other.process_start_time = 17;
    let frame = crash_frame(&other, NO_POINTERS);
    assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
    assert_eq!(dump_files(&app), BTreeSet::new());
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
    assert_eq!(dump_files(&app).len(), 5);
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
    // No dump: the panic, which ended its process, has only a record that says why.
    assert_eq!(crash_files(app).len(), 1);
    let record = only_record(app, "panic");
    assert_eq!(record["noDumpReason"], "noChannel");
    assert_eq!(record["endClass"], "nativeCrash");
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
    // The records cannot be written either, and the end is in the log all the same.
    end(child, 0xC000_0005);
    until_ended(&app, &test, "idle");
    let ended = ended_fields(&app, "idle");
    assert_eq!(ended["noDumpReason"], "writeFailed");
    let not_written: Vec<_> = app
        .logs()
        .into_iter()
        .filter(|line| line["evt"] == "crash.recordFailed")
        .collect();
    assert_eq!(not_written.len(), 2);
    for line in not_written {
        assert_eq!(line["lvl"], "error");
        assert_eq!(line["code"], "STORAGE_CANNOT_WRITE");
        assert_eq!(line["f"]["pid"], child["pid"]);
        assert_eq!(line["f"]["error"]["params"]["path"], json!(folder));
    }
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
fn a_child_that_ends_before_its_dump_is_finished_has_crashed_and_its_record_says_so() {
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
    ends_well(&app, &test);
    let record = only_record(&app, "short");
    assert_eq!(record["noDumpReason"], "interrupted");
    assert_eq!(record["trigger"], "crashHandler");
    assert_eq!(record["exitCode"], "0x00000000");
    assert_eq!(record["endClass"], "nativeCrash");
    app.cleanup();
}

/// For each reason that a program can give by itself one that does, and next to it one that does nearly the same.
#[test]
fn each_reason_comes_from_a_real_end_and_a_close_one_gives_another_answer() {
    let test = Test::new(60);
    let refused = Some(("refused", Some("unknownProcess")));
    let cases = [
        // The same crash with the client and without it.
        (
            "quiet",
            "accessViolation --no-client",
            Some(("notRequested", None)),
        ),
        ("loud", "accessViolation", None),
        // The same request with a start time that is not that of the process, and with its own.
        (
            "wrong",
            "requestDump --trigger crashHandler --exit 0xC0000005 --start 17",
            refused,
        ),
        (
            "right",
            "requestDump --trigger crashHandler --exit 0xC0000005",
            None,
        ),
        // The same code from the loader and from a program that ran.
        ("loader", "", Some(("notStarted", None))),
        (
            "ran",
            "requestDump --trigger crashHandler --exit 0xC0000135 --start 17",
            refused,
        ),
    ];
    let mut children: Vec<_> = cases
        .iter()
        .map(|(instance, args, _)| {
            entry(
                instance,
                &args.split_whitespace().collect::<Vec<_>>(),
                false,
            )
        })
        .collect();
    children[4]["exe"] = json!(test_program("test-missing-dll.exe"));
    // Four panics are allowed, and a fifth one is not.
    let panics = ["requestDump", "--count", "5", "--exit", "101"];
    children.push(entry("panics", &panics, false));
    // Its panic was refused, and then it ended in order.
    children.push(entry("caught", &["requestDump", "--start", "17"], false));
    // An end that is no crash, and so has no record.
    children.push(entry("seven", &["exitCode", "7"], false));
    children.push(entry("zero", &["exitCode", "0"], false));
    let app = App::start(&test, children, false);
    ends_well(&app, &test);
    for (instance, _, absence) in cases {
        let record = only_record(&app, instance);
        let found = record.get("noDumpReason").map(|reason| {
            let detail = record.get("noDumpDetail").and_then(Value::as_str);
            (reason.as_str().unwrap(), detail)
        });
        assert_eq!(found, absence, "{instance}");
        assert_eq!(record["endClass"], "nativeCrash", "{instance}");
    }
    // The panics have their records, and the end that the last of them caused has none of its own.
    let panics = records(&app, "panics");
    assert_eq!(panics.len(), 5);
    for (number, record) in panics.iter().enumerate() {
        assert_eq!(record.get("dumpFile").is_some(), number < 4);
        assert_eq!(record["exitCode"], "0x00000065");
        assert_eq!(record["exitCodeName"], "RUST_PANIC_EXIT");
        assert_eq!(record["endClass"], "nativeCrash");
    }
    assert_eq!(panics[4]["noDumpReason"], "refused");
    assert_eq!(panics[4]["noDumpDetail"], "panicLimit");
    let last = Path::new("logs")
        .join("crash")
        .join(panics[3]["dumpFile"].as_str().unwrap());
    let ended = ended_fields(&app, "panics");
    assert_eq!(ended["dumpPath"], json!(app.root.join(last)));
    let caught = only_record(&app, "caught");
    assert_eq!(caught["noDumpReason"], "refused");
    assert_eq!(caught["exitCode"], "0x00000000");
    for instance in ["panics", "caught", "seven", "zero"] {
        assert_eq!(ended_fields(&app, instance).get("noDumpReason"), None);
    }
    for instance in ["seven", "zero"] {
        assert_eq!(records(&app, instance), [json!(null); 0]);
        assert_eq!(ended_fields(&app, instance).get("dumpPath"), None);
    }
    app.cleanup();
}

#[test]
fn a_crash_in_a_run_without_a_server_has_a_record() {
    let test = Test::new(60);
    let root = new_root(|run| format!("u{}", &run.as_str()[..4]));
    let run = RunId::generate().unwrap();
    let place = root
        .join("data")
        .join("temp")
        .join(format!("c-{}.sock", &run.as_str()[..8]));
    fs::create_dir_all(&place).unwrap();
    let mut loader = entry("loader", &[], false);
    loader["exe"] = json!(test_program("test-missing-dll.exe"));
    let children = vec![
        entry("av", &["accessViolation"], false),
        entry("fast", &["fastFail"], false),
        loader,
        entry("panic", &["panic"], false),
    ];
    let app = App::start_in(root, run, &test, children, false, &[]);
    assert!(app.process.wait(&test, Duration::from_secs(45)).success());
    for (instance, reason) in [
        ("av", "noChannel"),
        ("fast", "noChannel"),
        ("loader", "notStarted"),
        // Nobody heard the request of the panic that ended it.
        ("panic", "noChannel"),
    ] {
        let record = only_record(&app, instance);
        assert_eq!(record["noDumpReason"], reason, "{instance}");
        assert_eq!(record["endClass"], "nativeCrash", "{instance}");
    }
    app.cleanup();
}

#[test]
fn a_crash_while_the_server_is_down_says_so() {
    let test = Test::new(60);
    let (app, children) = idling(&test, &["before", "during"]);
    let socket = socket(&app, &test);
    end(&children[0], 0xC000_0005);
    until_ended(&app, &test, "before");
    assert_eq!(only_record(&app, "before")["noDumpReason"], "notRequested");
    // The server ends, and no other one can listen at its place.
    let connection = Connection::connect(socket.as_os_str()).unwrap();
    fs::remove_file(&socket).unwrap();
    fs::create_dir(&socket).unwrap();
    let broken = [0, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4];
    let outcome = connection.request(&broken, DUMP_WAIT_MS);
    assert_eq!(outcome, DumpOutcome::ConnectionLost);
    app.until(&test, |lines| {
        !events(lines, "crash.channelStopped").is_empty()
    });
    end(&children[1], 0xC000_0005);
    until_ended(&app, &test, "during");
    assert_eq!(only_record(&app, "during")["noDumpReason"], "noChannel");
    app.cleanup();
}

#[test]
fn a_dump_that_fails_and_a_process_that_ends_meanwhile_are_told_apart() {
    let test = Test::new(60);
    let names = ["failed", "whole", "cut", "unheard"];
    let (app, children) = idling(&test, &names);
    let [failed, whole, cut, unheard] = children.try_into().unwrap();
    let socket = socket(&app, &test);
    let crash = |child: &Value, pointers| {
        let frame = crash_frame(&announcement(child, Trigger::CrashHandler), pointers);
        assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
    };
    // Windows cannot read the exception at this address of the process, which is there all the time.
    crash(&failed, 16);
    crash(&whole, NO_POINTERS);
    // The process ends between the announcement and the request, or the request never comes.
    for (child, comes) in [(&cut, true), (&unheard, false)] {
        let asked = announcement(child, Trigger::CrashHandler);
        let connection = Connection::connect(socket.as_os_str()).unwrap();
        let message = announcement_message(&asked, "");
        assert_eq!(connection.request(&message, 10), DumpOutcome::TimedOut);
        app.until(&test, |lines| {
            events(lines, "crash.dumpRequested")
                .iter()
                .any(|fields| fields["pid"] == child["pid"])
        });
        end(child, 0xC000_0005);
        if comes {
            let request = crash_request(NO_POINTERS, asked.pid, asked.thread_id, 0);
            assert_eq!(send(&socket, &request), DumpOutcome::Acknowledged);
        }
    }
    for child in [&failed, &whole] {
        end(child, 0xC000_0005);
    }
    ends_well(&app, &test);
    let detail = |record: &Value| {
        let detail = record["noDumpDetail"].as_str().unwrap().to_owned();
        assert!(detail.starts_with("MiniDumpWriteDump failed: "), "{detail}");
    };
    let record = only_record(&app, "failed");
    assert_eq!(record["noDumpReason"], "writeFailed");
    detail(&record);
    assert!(only_record(&app, "whole").get("dumpFile").is_some());
    let record = only_record(&app, "cut");
    assert_eq!(record["noDumpReason"], "interrupted");
    detail(&record);
    let record = only_record(&app, "unheard");
    assert_eq!(record["noDumpReason"], "interrupted");
    assert_eq!(record.get("noDumpDetail"), None);
    assert_eq!(dump_files(&app).len(), 1);
    app.cleanup();
}

#[test]
fn a_panic_in_a_process_that_lives_on_has_its_record_before_the_end() {
    let test = Test::new(60);
    let (app, children) = idling(&test, &["idle"]);
    let child = &children[0];
    let socket = socket(&app, &test);
    let frame = panic_frame(
        &announcement(child, Trigger::PanicHook),
        "caught",
        NO_POINTERS,
    );
    assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
    let deadline = Instant::now() + Duration::from_secs(30);
    while records(&app, "idle").is_empty() {
        assert!(Instant::now() < deadline, "no record of the panic");
        test.check();
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(events(&app.logs(), "proc.ended"), [json!(null); 0]);
    let record = records(&app, "idle").remove(0);
    let written = &events(&app.logs(), "crash.dumpWritten")[0];
    assert_eq!(
        record,
        json!({
            "role": "test", "instance": "idle", "pid": child["pid"], "processStartTime": child["processStartTime"],
            "exceptionCode": "0x20550020", "trigger": "panicHook", "panicMessage": "caught",
            "logTail": record["logTail"], "dumpFile": written["file"], "dumpBytes": written["dumpBytes"],
        })
    );
    let tail = untimed_lines(&record["logTail"]);
    assert!(tail.iter().any(|line| line == "err idle ready"), "{tail:?}");
    // The end that comes later is no part of it, and is no crash either.
    end(child, 7);
    ends_well(&app, &test);
    assert_eq!(records(&app, "idle"), [record]);
    let ended = ended_fields(&app, "idle");
    assert_eq!(ended.get("noDumpReason"), None);
    let path = ended["dumpPath"].as_str().unwrap();
    assert!(path.ends_with(written["file"].as_str().unwrap()), "{path}");
    app.cleanup();
}

#[test]
fn a_process_that_the_guardian_did_not_start_has_a_record_without_an_end() {
    let test = Test::new(60);
    let app = App::start(
        &test,
        vec![
            entry("parent", &["spawnGrandchild"], false),
            entry("other", &["idle"], false),
        ],
        false,
    );
    let output = app.output_until(&test, "parent", |output| {
        output.contains("out grandchild ") && output.contains("idle ready")
    });
    let line = output
        .lines()
        .find_map(|line| line.strip_prefix("out grandchild "))
        .unwrap();
    let (pid, start) = line.split_once(' ').unwrap();
    let grandchild = json!({"pid": pid.parse::<u32>().unwrap(), "processStartTime": start});
    let socket = socket(&app, &test);
    let mut asked = announcement(&grandchild, Trigger::CrashHandler);
    for pointers in [NO_POINTERS, 16] {
        let frame = crash_frame(&asked, pointers);
        assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
        asked.request_time += 10_000;
    }
    // Four panics are allowed, and a fifth one is not.
    asked.trigger = Trigger::PanicHook;
    asked.exception_code = PANIC_DUMP_CODE;
    for _ in 0..5 {
        let frame = panic_frame(&asked, "caught", NO_POINTERS);
        assert_eq!(send(&socket, &frame), DumpOutcome::Acknowledged);
        asked.request_time += 10_000;
    }
    let records = records(&app, "unknown");
    assert_eq!(records.len(), 7);
    for record in &records {
        assert_eq!(record["role"], "unknown");
        assert_eq!(record["pid"], grandchild["pid"]);
        assert_eq!(record["processStartTime"], grandchild["processStartTime"]);
        assert_eq!(record.get("exitCode"), None);
        assert_eq!(record["logTail"], json!([]));
    }
    let reasons: Vec<_> = records
        .iter()
        .map(|record| record.get("noDumpReason").and_then(Value::as_str))
        .collect();
    let (failed, refused) = (Some("writeFailed"), Some("refused"));
    assert_eq!(reasons, [None, failed, None, None, None, None, refused]);
    assert_eq!(records[6]["noDumpDetail"], "panicLimit");
    assert_eq!(records[6]["panicMessage"], "caught");
    app.cleanup();
}

/// The lines of this start, without those of another one with the same folder.
fn own_lines(app: &App) -> Vec<Value> {
    let mut lines = app.logs();
    lines.retain(|line| line["run"] == app.run.as_str());
    lines
}

/// A name of a crash so many days ago.
fn days_ago(days: u64, instance: &str) -> String {
    let day = 24 * 60 * 60 * 1000 * TICKS_PER_MS;
    stem(instance, filetime(SystemTime::now()) - days * day, 7)
}

#[test]
fn the_next_start_finishes_what_the_last_guardian_left() {
    let test = Test::new(60);
    let children = vec![
        entry("av", &["accessViolation"], false),
        entry("panic", &["panic"], false),
    ];
    let app = App::start(&test, children, false);
    ends_well(&app, &test);
    let crashes = app.root.join("logs").join("crash");
    let [av, panic] = ["av", "panic"].map(|instance| {
        let record = only_record(&app, instance);
        let dump = record["dumpFile"].as_str().unwrap().to_owned();
        let stem = dump.strip_suffix(DUMP_SUFFIX).unwrap().to_owned();
        // As if the guardian had ended before it wrote the record.
        fs::remove_file(crashes.join(format!("{stem}.json"))).unwrap();
        stem
    });
    let whole = fs::read(crashes.join(format!("{av}.dmp"))).unwrap();
    // And before the dump had its name.
    fs::rename(
        crashes.join(format!("{av}.dmp")),
        crashes.join(format!("{av}.dmp.part")),
    )
    .unwrap();
    let cut = crashes.join(days_ago(0, "cut") + ".dmp.part");
    fs::write(cut, &whole[..whole.len() / 2]).unwrap();
    fs::write(crashes.join(days_ago(31, "old") + ".json"), b"{}").unwrap();
    let young = days_ago(29, "young") + ".json";
    fs::write(crashes.join(&young), b"{}").unwrap();

    let children = vec![entry("seven", &["exitCode", "7"], false)];
    let run = RunId::generate().unwrap();
    let app = App::start_in(app.root, run, &test, children, false, &[]);
    ends_well(&app, &test);
    let mut expected = BTreeSet::from([young]);
    for stem in [&av, &panic] {
        expected.extend([format!("{stem}.dmp"), format!("{stem}.json")]);
    }
    assert_eq!(crash_files(&app), expected);
    assert_eq!(fs::read(crashes.join(format!("{av}.dmp"))).unwrap(), whole);
    let lines = own_lines(&app);
    let previous = events(&lines, "crash.previousDump");
    assert_eq!(previous.len(), 2);
    for (stem, code, trigger) in [
        (&av, "0xC0000005", None),
        (&panic, "0x20550020", Some("panicHook")),
    ] {
        let record = record(&app, &format!("{stem}.json"));
        assert_eq!(record["role"], "unknown");
        assert_eq!(record["exceptionCode"], code);
        assert_eq!(record.get("trigger").and_then(Value::as_str), trigger);
        assert!(previous.contains(&json!({
            "file": record["dumpFile"], "instance": record["instance"], "pid": record["pid"],
            "dumpBytes": record["dumpBytes"], "exceptionCode": code,
        })));
    }
    let trimmed = events(&lines, "crash.folderTrimmed");
    assert_eq!(trimmed.len(), 1);
    assert_eq!(trimmed[0]["files"], 2);
    // All of it comes before the first child, whose own crash could be among it otherwise.
    let place = |event: &str| lines.iter().position(|line| line["evt"] == event).unwrap();
    assert!(place("crash.folderTrimmed") < place("proc.started"));
    app.cleanup();
}

#[test]
fn a_second_guardian_removes_nothing_from_the_folder_of_the_first() {
    let test = Test::new(60);
    let (first, _) = idling(&test, &["idle"]);
    socket(&first, &test);
    let crashes = first.root.join("logs").join("crash");
    fs::create_dir_all(&crashes).unwrap();
    let left = [
        days_ago(100, "old") + ".json",
        days_ago(0, "part") + ".dmp.part",
        days_ago(0, "part") + ".json.part",
    ];
    for name in &left {
        fs::write(crashes.join(name), b"{}").unwrap();
    }
    let start = || {
        let children = vec![entry("quiet", &["exitCode", "0xC0000005"], false)];
        let run = RunId::generate().unwrap();
        App::start_in(first.root.clone(), run, &test, children, false, &[])
    };
    let second = start();
    assert!(
        second
            .process
            .wait(&test, Duration::from_secs(45))
            .success()
    );
    let lines = own_lines(&second);
    assert_eq!(events(&lines, "crash.liveSocket").len(), 1);
    assert_eq!(events(&lines, "crash.folderTrimmed"), [json!(null); 0]);
    let files = crash_files(&second);
    assert!(left.iter().all(|name| files.contains(name)), "{files:?}");
    // It still writes its own.
    assert_eq!(records(&second, "quiet").len(), 1);

    first.stop();
    let third = start();
    assert!(third.process.wait(&test, Duration::from_secs(45)).success());
    let lines = own_lines(&third);
    assert_eq!(events(&lines, "crash.liveSocket"), [json!(null); 0]);
    assert_eq!(events(&lines, "crash.folderTrimmed")[0]["files"], 3);
    let files = crash_files(&third);
    assert!(!left.iter().any(|name| files.contains(name)), "{files:?}");
    assert_eq!(records(&third, "quiet").len(), 2);
    third.cleanup();
}

#[test]
fn a_start_goes_on_when_the_crash_folder_cannot_be_there() {
    let test = Test::new(60);
    let root = new_root(|run| format!("u{}", &run.as_str()[..4]));
    fs::create_dir(root.join("logs")).unwrap();
    fs::write(root.join("logs").join("crash"), b"in the way").unwrap();
    let children = vec![entry("av", &["accessViolation"], false)];
    let run = RunId::generate().unwrap();
    let app = App::start_in(root, run, &test, children, false, &[]);
    let lines = ends_well(&app, &test);
    let ended = ended_fields(&app, "av");
    assert_eq!(ended["endClass"], "nativeCrash");
    assert_eq!(ended["noDumpReason"], "writeFailed");
    assert_eq!(events(&lines, "crash.recordFailed").len(), 1);
    assert_eq!(events(&lines, "crash.folderTrimmed"), [json!(null); 0]);
    app.cleanup();
}
