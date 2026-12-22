// SPDX-License-Identifier: GPL-3.0-or-later
//! Processes that panic, each with its requests to minidumper's server in this process.
#![deny(clippy::undocumented_unsafe_blocks)]
#[path = "support/children.rs"]
mod children;
mod support;

use children::{
    ACCESS_VIOLATION, Ended, FAST_FAIL, Folder, MARK, MODE, assert_error_mode, child_command, run,
    sockets, thread_id,
};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    hint::black_box,
    panic::catch_unwind,
    path::Path,
    ptr,
    sync::Barrier,
    thread,
    time::{Duration, SystemTime},
};
use support::{Answer, TestServer, socket_path};
use utai_crash::{
    AfterPanic, PanicEvent, SOCKET_VARIABLE, Start, recoverable, report_cleaned_panics,
    report_panics, start,
};
use utai_crash_format::{
    Announcement, PANIC_DUMP_CODE, PANIC_DUMPS_MAX, TICKS_PER_MS, Trigger, filetime, read_dump,
};

/// The text of the core library in the second call of the hook.
const CANNOT_UNWIND: &str = "panic in a function that cannot unwind";

/// The program that the other tests start. It does nothing in a run of the tests.
#[test]
fn child() {
    let Ok(mode) = env::var(MODE) else {
        return;
    };
    start(Start::from_environment());
    assert_error_mode();
    let then = match mode.as_str() {
        "exit" | "exitAfterRegion" => AfterPanic::Exit(7),
        "previousHook" | "previousHookCleaned" | "previousHookCleanedTwice" => {
            std::panic::set_hook(Box::new(|_| println!("{MARK}\"previous\"")));
            AfterPanic::PreviousHook
        }
        _ => AfterPanic::Return,
    };
    match mode.as_str() {
        "cleaned" | "previousHookCleaned" | "previousHookCleanedTwice" => {
            report_cleaned_panics(|_| "clean".to_owned(), log, then);
        }
        _ => report_panics(log, then),
    }
    match mode.as_str() {
        "previousHookCleanedTwice" => {
            caught("one");
            caught("two");
        }
        "exit" => {
            println!("{MARK}{}", thread_id());
            panic!("text {}", 1);
        }
        "exitAfterRegion" => {
            assert!(recoverable(|| panic!("inside")).is_err());
            panic!("outside");
        }
        "previousHook" | "caught" | "previousHookCleaned" => {
            caught("one");
        }
        "again" => {
            for number in 0..=PANIC_DUMPS_MAX {
                caught(&number.to_string());
            }
        }
        "recoverable" => {
            let failed = recoverable(|| {
                assert!(recoverable(|| panic!("inner")).is_err());
                panic!("outer")
            });
            assert_eq!(*failed.unwrap_err().downcast::<&str>().unwrap(), "outer");
            assert_eq!(recoverable(|| 5).unwrap(), 5);
            // A thread that a region starts is not in it.
            let thread = || thread::spawn(|| panic!("thread")).join().is_err();
            assert!(recoverable(thread).unwrap());
            caught("after");
        }
        "together" => {
            let barrier = Barrier::new(2);
            thread::scope(|scope| {
                for name in ["a", "b"] {
                    let barrier = &barrier;
                    scope.spawn(move || {
                        barrier.wait();
                        caught(name);
                    });
                }
            });
        }
        "thenCrash" | "movedThenCrash" => {
            if mode == "movedThenCrash" {
                let socket = env::var(SOCKET_VARIABLE).unwrap();
                fs::rename(&socket, moved(&socket)).unwrap();
            }
            caught("one");
            // SAFETY: The write is the crash that the test wants.
            unsafe { ptr::write_volatile(black_box(8_usize) as *mut u32, 1) };
        }
        "cannotUnwind" | "cleaned" => cannot_unwind(),
        "cannotUnwindInRegion" => {
            let _ = recoverable(|| cannot_unwind());
        }
        "caughtThenCannotUnwindInRegion" => {
            caught("earlier");
            let _ = recoverable(|| cannot_unwind());
        }
        "panicInDrop" => {
            let _bomb = Bomb;
            panic!("first");
        }
        mode => unreachable!("{mode}"),
    }
}

/// Writes the event. The record of a panic takes some time here, which the request must not overtake.
fn log(event: PanicEvent<'_>) {
    println!("{MARK}{}", event.fields());
    if matches!(event, PanicEvent::Panicked { .. }) {
        println!("{MARK}{}", filetime(SystemTime::now()));
        thread::sleep(Duration::from_millis(40));
    }
}

/// Where the file of a socket goes, so that nobody finds the server.
fn moved(socket: &str) -> String {
    format!("{socket}x")
}

fn caught(text: &str) {
    assert!(catch_unwind(|| panic!("{text}")).is_err());
}

extern "system" fn cannot_unwind() {
    panic!("first");
}

struct Bomb;

impl Drop for Bomb {
    fn drop(&mut self) {
        panic!("in drop");
    }
}

/// What a child logged, without the times.
struct Logged {
    ended: Ended,
    /// Text and plan of each panic.
    panics: Vec<(String, String)>,
    events: Vec<Value>,
}

impl Logged {
    fn plans(&self) -> Vec<(&str, &str)> {
        let plans = self.panics.iter();
        plans.map(|(text, plan)| (&**text, &**plan)).collect()
    }

    /// The outcomes of the requests.
    fn outcomes(&self) -> Vec<&str> {
        let events = self.events.iter();
        events
            .filter_map(|event| event["outcome"].as_str())
            .collect()
    }
}

fn logged(mode: &str, socket: Option<&str>) -> Logged {
    let mut command = child_command(mode);
    if let Some(socket) = socket {
        command.env(SOCKET_VARIABLE, socket);
    }
    let ended = run(command);
    let events: Vec<Value> = ended
        .said
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter(|value: &Value| !value.is_number())
        .collect();
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let panics = events
        .iter()
        .filter(|event| event["dump"].is_string())
        .map(|event| (text(&event["message"]), text(&event["dump"])))
        .collect();
    Logged {
        ended,
        panics,
        events,
    }
}

/// Runs the child with a server that acknowledges so many requests without a dump, and gives what reached it: the text
/// of a panic, or the code of a crash.
fn with_server(mode: &str, requests: usize) -> (Logged, Vec<String>) {
    let server = TestServer::start_at(
        socket_path(sockets()),
        sockets(),
        &vec![Answer::NoDump; requests],
    );
    let logged = logged(mode, Some(&server.path));
    let seen = server.seen();
    assert_eq!(seen.requests, requests);
    let (mut asked, mut panics) = (Vec::new(), 0);
    for (announced, text) in &seen.announced {
        if announced.trigger == Trigger::PanicHook {
            panics += 1;
            asked.push(text.clone());
        } else {
            asked.push(format!("crash {:X}", announced.exception_code));
        }
    }
    assert_eq!(logged.outcomes(), vec!["acknowledged"; panics]);
    (logged, asked)
}

#[test]
fn a_panic_leaves_its_record_and_then_a_dump_of_its_thread() {
    let folder = Folder::new();
    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &[Answer::Dump]);
    let logged = logged("exit", Some(&server.path));
    assert_eq!(logged.ended.code(), 7);
    let [record, dump_ended] = &logged.events[..] else {
        panic!("not two events: {:?}", logged.events);
    };
    let location = record["location"].as_str().unwrap();
    assert!(location.contains("panics.rs:"), "{location}");
    assert_eq!(
        *record,
        json!({"message": "text 1", "location": location, "thread": "child", "dump": "asked"})
    );
    let ms = dump_ended["ms"].as_u64().unwrap();
    assert_eq!(*dump_ended, json!({"outcome": "acknowledged", "ms": ms}));

    let number = |line: usize| logged.ended.said[line].parse::<u64>().unwrap();
    let thread_id = u32::try_from(number(0)).unwrap();
    let seen = server.seen();
    assert_eq!(seen.failed, [""; 0]);
    let [(announced, text)] = &seen.announced[..] else {
        panic!("not one announcement: {:?}", seen.announced);
    };
    assert_eq!(text, "text 1");
    assert_eq!(
        *announced,
        Announcement {
            trigger: Trigger::PanicHook,
            pid: logged.ended.pid,
            thread_id,
            process_start_time: logged.ended.started,
            request_time: announced.request_time,
            exception_code: PANIC_DUMP_CODE,
        }
    );
    // The log took 40 ms. The clock moves in steps of 16 ms.
    let logged_at = number(2);
    assert!(announced.request_time >= logged_at + 20 * TICKS_PER_MS);

    let [dump] = &seen.dumps[..] else {
        panic!("not one dump: {:?}", seen.dumps);
    };
    let facts = read_dump(&mut File::open(dump).unwrap()).unwrap();
    assert_eq!(facts.pid, Some(logged.ended.pid));
    assert_eq!(facts.thread_id, Some(thread_id));
    assert_eq!(facts.exception_code, Some(PANIC_DUMP_CODE));
    assert!(facts.threads.contains(&thread_id));
    // Without the registers of the thread nobody could read its stack.
    let (exception, registers) = instructions(dump);
    assert_ne!(exception, 0);
    assert_eq!(registers, exception);
}

/// Where the thread of the exception ran, as the exception says and as the registers in its dump say.
fn instructions(dump: &Path) -> (u64, u64) {
    const EXCEPTION_STREAM: usize = 6;
    let bytes = fs::read(dump).unwrap();
    let place = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    let address = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    // The header holds the number of streams and the place of their list. An entry is type, size and place.
    let mut entries = (0..place(8)).map(|index| place(12) + 12 * index);
    let entry = entries.find(|entry| place(*entry) == EXCEPTION_STREAM);
    // MINIDUMP_EXCEPTION_STREAM, with the place of a CONTEXT in it, whose Rip is at 0xF8.
    let stream = place(entry.unwrap() + 8);
    let context = place(stream + 164);
    (address(stream + 24), address(context + 0xF8))
}

#[test]
fn a_thread_that_goes_on_asks_again_until_the_limit() {
    let (logged, texts) = with_server("again", PANIC_DUMPS_MAX as usize);
    assert!(logged.ended.status.success());
    assert_eq!(
        logged.plans(),
        [
            ("0", "asked"),
            ("1", "asked"),
            ("2", "asked"),
            ("3", "asked"),
            ("4", "limitReached")
        ]
    );
    assert_eq!(texts, ["0", "1", "2", "3"]);
}

#[test]
fn a_recoverable_region_asks_for_nothing() {
    let (logged, texts) = with_server("recoverable", 2);
    assert!(logged.ended.status.success());
    assert_eq!(
        logged.plans(),
        [
            ("inner", "recoverable"),
            ("outer", "recoverable"),
            ("thread", "asked"),
            ("after", "asked")
        ]
    );
    assert_eq!(texts, ["thread", "after"]);
}

#[test]
fn two_threads_each_get_their_answer() {
    let (logged, mut texts) = with_server("together", 2);
    assert!(logged.ended.status.success());
    texts.sort();
    assert_eq!(texts, ["a", "b"]);
}

/// A panic that ends the process calls the hook twice.
#[test]
fn a_panic_that_cannot_unwind_asks_once() {
    let (logged, texts) = with_server("cannotUnwind", 1);
    assert_eq!(logged.ended.code(), FAST_FAIL);
    assert_eq!(
        logged.plans(),
        [("first", "asked"), (CANNOT_UNWIND, "alreadyAsked")]
    );
    assert_eq!(texts, ["first"]);
}

/// The second call of the hook is still known by the text that the core library gave it.
#[test]
fn a_cleaned_text_is_the_one_in_the_log_and_at_the_server() {
    let (logged, texts) = with_server("cleaned", 1);
    assert_eq!(logged.ended.code(), FAST_FAIL);
    assert_eq!(
        logged.plans(),
        [("clean", "asked"), ("clean", "alreadyAsked")]
    );
    assert_eq!(texts, ["clean"]);
}

/// Nobody gets an error from such a region, because the process ends.
#[test]
fn a_panic_that_cannot_unwind_asks_in_a_recoverable_region_too() {
    let (logged, texts) = with_server("cannotUnwindInRegion", 1);
    assert_eq!(logged.ended.code(), FAST_FAIL);
    assert_eq!(
        logged.plans(),
        [("first", "recoverable"), (CANNOT_UNWIND, "asked")]
    );
    assert_eq!(texts, [CANNOT_UNWIND]);
}

/// The panic that the thread survived must not count for the one that ends the process.
#[test]
fn a_panic_that_cannot_unwind_asks_in_a_recoverable_region_after_a_caught_one() {
    let (logged, texts) = with_server("caughtThenCannotUnwindInRegion", 2);
    assert_eq!(logged.ended.code(), FAST_FAIL);
    assert_eq!(
        logged.plans(),
        [
            ("earlier", "asked"),
            ("first", "recoverable"),
            (CANNOT_UNWIND, "asked")
        ]
    );
    assert_eq!(texts, ["earlier", CANNOT_UNWIND]);
}

#[test]
fn a_process_that_ends_with_a_panic_goes_on_after_a_recoverable_one() {
    let (logged, texts) = with_server("exitAfterRegion", 1);
    assert_eq!(logged.ended.code(), 7);
    assert_eq!(
        logged.plans(),
        [("inside", "recoverable"), ("outside", "asked")]
    );
    assert_eq!(texts, ["outside"]);
}

#[test]
fn a_panic_while_the_stack_unwinds_asks_too() {
    // The C runtime ends such a process with its abort, which is a crash with a dump of its own.
    let (logged, texts) = with_server("panicInDrop", 3);
    assert_eq!(logged.ended.code(), FAST_FAIL);
    assert_eq!(logged.plans(), [("first", "asked"), ("in drop", "asked")]);
    assert_eq!(texts, ["first", "in drop", "crash 40000015"]);
}

/// Nobody can connect any more after the start, so the panic loses its dump. The connection of the start is still there
/// for the crash.
#[test]
fn a_panic_leaves_the_waiting_connection_to_a_crash() {
    let folder = Folder::new();
    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &[Answer::Dump]);
    let logged = logged("movedThenCrash", Some(&server.path));
    fs::remove_file(moved(&server.path)).unwrap();
    assert_eq!(logged.ended.code(), ACCESS_VIOLATION);
    assert_eq!(logged.outcomes(), ["connectionLost"]);
    let seen = server.seen();
    assert_eq!((seen.requests, seen.dumps.len()), (1, 1));
    assert_eq!(seen.announced[0].0.trigger, Trigger::CrashHandler);
}

#[test]
fn a_crash_after_a_panic_gets_its_own_dump() {
    let folder = Folder::new();
    let server = TestServer::start_at(socket_path(sockets()), &folder.0, &[Answer::Dump; 2]);
    let logged = logged("thenCrash", Some(&server.path));
    assert_eq!(logged.ended.code(), ACCESS_VIOLATION);
    let seen = server.seen();
    let asked = seen.announced.iter().map(|(a, _)| a.trigger);
    assert!(asked.eq([Trigger::PanicHook, Trigger::CrashHandler]));
    let codes = seen.dumps.iter().map(|dump| {
        let facts = read_dump(&mut File::open(dump).unwrap()).unwrap();
        facts.exception_code.unwrap()
    });
    assert!(codes.eq([PANIC_DUMP_CODE, ACCESS_VIOLATION]));
}

#[test]
fn a_process_without_a_server_goes_on_at_once() {
    let logged = logged("caught", None);
    assert!(logged.ended.status.success());
    assert_eq!(logged.plans(), [("one", "noChannel")]);
    assert_eq!(logged.outcomes(), [""; 0]);
}

#[test]
fn a_server_that_is_gone_costs_a_short_time() {
    let logged = logged("caught", Some(&socket_path(sockets())));
    assert!(logged.ended.status.success());
    assert_eq!(logged.plans(), [("one", "asked")]);
    assert_eq!(logged.outcomes(), ["connectionLost"]);
    // Much less than the wait for an answer. The tests of the channel hold the exact limit.
    let ms = logged.events[1]["ms"].as_u64().unwrap();
    assert!((200..1250).contains(&ms), "{ms}");
}

#[test]
fn the_hook_that_was_there_before_comes_last() {
    let (logged, _) = with_server("previousHook", 1);
    assert!(logged.ended.status.success());
    assert_eq!(logged.events.len(), 3);
    assert_eq!(logged.events[2], json!("previous"));
}

/// The hook before would print the text as it is, so a text that was cleaned goes to stderr in the standard form instead.
#[test]
fn a_cleaned_text_is_reported_in_place_of_the_hook_that_was_there_before() {
    let logged = logged("previousHookCleaned", None);
    assert!(logged.ended.status.success());
    assert_eq!(logged.plans(), [("clean", "noChannel")]);
    // No "previous".
    assert_eq!(logged.events.len(), 1, "{:?}", logged.events);
    let errors = &logged.ended.errors;
    assert!(errors.contains("thread 'child' ("), "{errors}");
    assert!(errors.contains("panicked at "), "{errors}");
    assert!(errors.contains(":\nclean\n"), "{errors}");
    assert!(!errors.contains(":\none\n"), "{errors}");
}

/// As the standard hook, the report in its place asks `RUST_BACKTRACE` alone for a backtrace, and without one it writes
/// the note on how to get one once.
#[test]
fn the_report_in_place_of_the_hook_before_takes_a_backtrace_as_the_standard_hook_does() {
    const NOTE: &str =
        "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n";
    const STACK: &str = "stack backtrace:\n";
    const OMITTED: &str = "note: Some details are omitted";
    // `RUST_BACKTRACE`, `RUST_LIB_BACKTRACE`, how many backtraces, notes and notes of details are on stderr.
    for (asked, library, expected) in [
        (None, None, (0, 1, 0)),
        (Some("0"), Some("1"), (0, 1, 0)),
        (Some("1"), Some("0"), (2, 0, 2)),
        (Some("full"), None, (2, 0, 0)),
    ] {
        let mut command = child_command("previousHookCleanedTwice");
        for (name, value) in [("RUST_BACKTRACE", asked), ("RUST_LIB_BACKTRACE", library)] {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let ended = run(command);
        assert!(ended.status.success());
        let errors = &ended.errors;
        assert_eq!(errors.matches(":\nclean\n").count(), 2, "{errors}");
        let found = (
            errors.matches(STACK).count(),
            errors.matches(NOTE).count(),
            errors.matches(OMITTED).count(),
        );
        assert_eq!(found, expected, "{asked:?} {library:?}: {errors}");
    }
}
