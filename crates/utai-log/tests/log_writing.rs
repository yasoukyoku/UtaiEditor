// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::{Value, json};
use std::{
    fs, io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};
use utai_log::{Level, Logger, NAMES_TRIED, TextLog};
const RUN: &str = "0123456789abcdef0123456789abcdef";
static NEXT: AtomicU64 = AtomicU64::new(0);
fn folder() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "log-tests-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    fs::write(path.join("test-owned"), b"utai-log").unwrap();
    path
}
fn cleanup(path: &std::path::Path) {
    assert_eq!(fs::read(path.join("test-owned")).unwrap(), b"utai-log");
    let _ = fs::remove_dir_all(path);
}
#[test]
fn rotation_and_oversized_lines_preserve_every_line() {
    let path = folder();
    let log = TextLog::new(&path, "child", RUN, 8).unwrap();
    for line in ["abc", "def", "ghi", "too long for one file", "end"] {
        log.write_line(line).unwrap();
    }
    assert_eq!(
        fs::read_to_string(path.join("child.01234567.stdio.0.log")).unwrap(),
        "abc\ndef\n"
    );
    assert_eq!(
        fs::read_to_string(path.join("child.01234567.stdio.1.log")).unwrap(),
        "ghi\n"
    );
    assert_eq!(
        fs::read_to_string(path.join("child.01234567.stdio.2.log")).unwrap(),
        "too long for one file\n"
    );
    assert_eq!(
        fs::read_to_string(log.current_path().unwrap()).unwrap(),
        "end\n"
    );
    drop(log);
    cleanup(&path);
}
#[test]
fn a_second_start_writes_its_own_files_after_those_of_the_first() {
    let path = folder();
    for (create, end) in [
        (
            TextLog::new as fn(_, _, _, _) -> io::Result<TextLog>,
            "stdio",
        ),
        (TextLog::events, "jsonl"),
    ] {
        let read = |index: u32| {
            let name = match end {
                "stdio" => format!("child.01234567.stdio.{index}.log"),
                _ => format!("child.01234567.{index}.jsonl"),
            };
            fs::read_to_string(path.join(name)).unwrap()
        };
        let first = create(&path, "child", RUN, 8).unwrap();
        first.write_line("one").unwrap();
        let second = create(&path, "child", RUN, 8).unwrap();
        second.write_line("two").unwrap();
        // The first one still writes, and the next name is taken when its file is full.
        for line in ["one", "one"] {
            first.write_line(line).unwrap();
        }
        assert_eq!(read(0), "one\none\n");
        assert_eq!(read(1), "two\n");
        assert_eq!(read(2), "one\n");
        assert!(
            first
                .current_path()
                .unwrap()
                .to_str()
                .unwrap()
                .contains(".2.")
        );
    }
    cleanup(&path);
}
/// The names of the files in a test folder, without its mark.
fn names(path: &std::path::Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "test-owned")
        .collect();
    names.sort_by_key(|name| {
        let index = name.rsplit('.').nth(1).unwrap();
        index.parse::<u64>().unwrap()
    });
    names
}
#[test]
fn a_chain_keeps_its_first_file_and_its_last_three() {
    let path = folder();
    let log = TextLog::new(&path, "child", RUN, 4).unwrap();
    // Each line fills a file, so ten rotations make the files 0 to 10.
    for line in 0..11 {
        log.write_line(&format!("{line:03}")).unwrap();
    }
    assert_eq!(
        names(&path),
        [0, 8, 9, 10].map(|index| format!("child.01234567.stdio.{index}.log"))
    );
    for index in [0, 8, 9, 10] {
        let file = path.join(format!("child.01234567.stdio.{index}.log"));
        assert_eq!(fs::read_to_string(file).unwrap(), format!("{index:03}\n"));
    }
    drop(log);
    cleanup(&path);
}
#[test]
fn the_first_and_the_current_file_can_be_read_but_not_deleted() {
    let path = folder();
    let log = TextLog::events(&path, "child", RUN, 8).unwrap();
    for line in ["abc", "def", "ghi", "jkl", "mno"] {
        log.write_line(line).unwrap();
    }
    let file = |index: u32| path.join(format!("child.01234567.{index}.jsonl"));
    assert_eq!(log.current_path().unwrap(), file(2));
    for (index, text) in [(0, "abc\ndef\n"), (2, "mno\n")] {
        // A reader that shares everything, as most viewers do, can open it.
        assert_eq!(fs::read_to_string(file(index)).unwrap(), text);
        let error = fs::remove_file(file(index)).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "file {index}");
        let error = fs::rename(file(index), path.join("moved")).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(32), "file {index}");
    }
    // A file in between is closed.
    fs::remove_file(file(1)).unwrap();
    log.write_line("pqr").unwrap();
    drop(log);
    for index in [0, 2] {
        fs::remove_file(file(index)).unwrap();
    }
    cleanup(&path);
}
#[test]
fn two_writers_that_rotate_at_each_line_keep_their_own_chains() {
    const LINES: usize = 200;
    let path = folder();
    let writers = ["a", "b"].map(|name| {
        let log = TextLog::events(&path, "child", RUN, 1).unwrap();
        thread::spawn(move || {
            for line in 0..LINES {
                let text = format!("{name}{line}");
                log.write_line(&text).unwrap();
                // Neither log deletes or takes a file of the other one.
                let current = log.current_path().unwrap();
                assert_eq!(fs::read_to_string(current).unwrap(), format!("{text}\n"));
            }
        })
    });
    for writer in writers {
        writer.join().unwrap();
    }
    let mut seen = std::collections::BTreeSet::new();
    let names = names(&path);
    for name in &names {
        seen.insert(fs::read_to_string(path.join(name)).unwrap());
    }
    let expected = ["a", "b"]
        .iter()
        .flat_map(|name| [0, 197, 198, 199].map(move |line| format!("{name}{line}\n")))
        .collect();
    assert_eq!(seen, expected);
    assert_eq!(names.len(), 2 * (1 + utai_log::LAST_FILES_KEPT));
    cleanup(&path);
}
/// A later start of an instance in the run begins above the highest index of its chain, also where the bound of the chain
/// of an earlier start freed lower numbers, so the order of the indexes is that of time. Other chains do not count.
#[test]
fn a_later_start_writes_above_the_highest_index_of_its_chain() {
    let path = folder();
    let file = |index: u64| path.join(format!("child.01234567.stdio.{index}.log"));
    let first = TextLog::new(&path, "child", RUN, 4).unwrap();
    // Each line fills a file: the files 0 to 5, of which the chain keeps 0 and 3 to 5.
    for line in 0..6 {
        first.write_line(&format!("{line:03}")).unwrap();
    }
    drop(first);
    assert_eq!(
        names(&path),
        [0, 3, 4, 5].map(|index| format!("child.01234567.stdio.{index}.log"))
    );
    // The events of the instance, another run and another instance are other chains.
    for name in ["child.fedcba98.stdio.9.log", "other.01234567.stdio.9.log"] {
        fs::write(path.join(name), "").unwrap();
    }
    let events = TextLog::events(&path, "child", RUN, 4).unwrap();
    assert_eq!(
        events.current_path().unwrap(),
        path.join("child.01234567.0.jsonl")
    );
    let second = TextLog::new(&path, "child", RUN, 4).unwrap();
    assert_eq!(second.current_path().unwrap(), file(6));
    second.write_line("six").unwrap();
    // Windows takes the name in another case of its letters as the same.
    fs::write(path.join("CHILD.01234567.stdio.8.log"), "").unwrap();
    let third = TextLog::new(&path, "child", RUN, 4).unwrap();
    assert_eq!(third.current_path().unwrap(), file(9));
    drop((events, second, third));
    assert_eq!(fs::read_to_string(file(6)).unwrap(), "six\n");
    cleanup(&path);
}
/// A name at the highest index that there is leaves no index above it: a log cannot begin after it, and a log that reaches
/// it cannot roll. Neither overflows.
#[test]
fn no_index_is_left_above_the_highest_one() {
    let path = folder();
    let file = |index: u64| path.join(format!("child.01234567.stdio.{index}.log"));
    fs::write(file(u64::MAX), "").unwrap();
    let error = TextLog::new(&path, "child", RUN, 4).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    fs::remove_file(file(u64::MAX)).unwrap();
    fs::write(file(u64::MAX - 1), "").unwrap();
    let log = TextLog::new(&path, "child", RUN, 4).unwrap();
    assert_eq!(log.current_path().unwrap(), file(u64::MAX));
    log.write_line("abc").unwrap();
    let error = log.write_line("def").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    drop(log);
    assert_eq!(fs::read_to_string(file(u64::MAX)).unwrap(), "abc\n");
    cleanup(&path);
}
/// A log of the same name that wrote at the same time can have taken every name that a roll tries.
#[test]
fn a_log_gives_up_when_every_name_that_it_tries_is_taken() {
    let path = folder();
    let taken = |index: u64| path.join(format!("child.01234567.{index}.jsonl"));
    let log = TextLog::events(&path, "child", RUN, 4).unwrap();
    log.write_line("abc").unwrap();
    for index in 1..=NAMES_TRIED {
        fs::write(taken(index), "taken").unwrap();
    }
    let error = log.write_line("def").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    // One of them is free, and it is the last one that is tried.
    fs::remove_file(taken(NAMES_TRIED)).unwrap();
    log.write_line("ghi").unwrap();
    assert_eq!(log.current_path().unwrap(), taken(NAMES_TRIED));
    for index in 1..NAMES_TRIED {
        assert_eq!(fs::read(taken(index)).unwrap(), b"taken");
    }
    drop(log);
    cleanup(&path);
}
/// Writes a file and marks it for deletion through a handle that stays open: Windows keeps the name until the last handle
/// of the file is closed and refuses to create it until then with OS error 5.
fn being_deleted(path: &std::path::Path) -> fs::File {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileDispositionInfo, SetFileInformationByHandle,
    };
    fs::write(path, "deleted").unwrap();
    let held = fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
        .unwrap();
    let delete = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: The handle is open with DELETE access, and the structure is live and of the size given.
    let set = unsafe {
        SetFileInformationByHandle(
            held.as_raw_handle(),
            FileDispositionInfo,
            (&raw const delete).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    assert_ne!(set, 0, "{}", io::Error::last_os_error());
    let error = fs::File::create_new(path).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(5), "the name is being deleted");
    held
}
/// A log of the same name that writes at the same time can be deleting a name that a roll meets. Such a name counts as
/// taken, as often as a chain has files and once more; then the roll gives up, because a folder that refuses to create any
/// file gives the same error 5.
#[test]
fn a_name_that_is_being_deleted_counts_as_taken_a_few_times() {
    let path = folder();
    let file = |index: u64| path.join(format!("child.01234567.stdio.{index}.log"));
    let passed = utai_log::LAST_FILES_KEPT as u64 + 1;
    let log = TextLog::new(&path, "child", RUN, 4).unwrap();
    log.write_line("abc").unwrap();
    let held: Vec<_> = (1..=passed)
        .map(|index| being_deleted(&file(index)))
        .collect();
    log.write_line("def").unwrap();
    assert_eq!(log.current_path().unwrap(), file(passed + 1));
    let more: Vec<_> = (passed + 2..=2 * passed + 2)
        .map(|index| being_deleted(&file(index)))
        .collect();
    let error = log.write_line("ghi").unwrap_err();
    assert_eq!(error.raw_os_error(), Some(5), "{error}");
    drop((held, more));
    for index in (1..=2 * passed + 2).filter(|index| *index != passed + 1) {
        assert!(!file(index).exists(), "{index}");
    }
    assert_eq!(fs::read_to_string(file(passed + 1)).unwrap(), "def\n");
    drop(log);
    cleanup(&path);
}
#[test]
fn json_fields_utf8_and_concurrent_whole_lines() {
    // About 200 KB of lines roll twice and stay within the files that a chain keeps.
    const LIMIT: u64 = 96 * 1024;
    let path = folder();
    let log = Arc::new(Logger::with_limit(&path, "guardian", "guardian", RUN, LIMIT).unwrap());
    let threads: Vec<_> = (0..8)
        .map(|writer| {
            let log = log.clone();
            thread::spawn(move || {
                for index in 0..100 {
                    let fields = json!({"writer": writer, "index": index, "text": "caf\u{e9}"})
                        .as_object()
                        .unwrap()
                        .clone();
                    log.log(
                        Level::Info,
                        "test.written",
                        "A record was written.",
                        fields,
                        Some("TEST_CODE"),
                    )
                    .unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let mut seen = std::collections::HashSet::new();
    let mut files = 0;
    for entry in fs::read_dir(&path).unwrap() {
        let entry = entry.unwrap();
        if entry
            .path()
            .file_name()
            .is_some_and(|name| name == "test-owned")
        {
            continue;
        }
        files += 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        let index = name
            .strip_prefix("guardian.01234567.")
            .and_then(|name| name.strip_suffix(".jsonl"))
            .expect("JSON filename");
        assert!(index.parse::<u64>().is_ok(), "{name}");
        assert!(fs::metadata(entry.path()).unwrap().len() <= LIMIT);
        let text = fs::read_to_string(entry.path()).unwrap();
        assert!(text.ends_with('\n'));
        assert!(text.contains("caf\u{e9}"));
        let mut previous = String::new();
        for line in text.lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            let mut keys: Vec<_> = v.as_object().unwrap().keys().map(String::as_str).collect();
            keys.sort();
            assert_eq!(
                keys,
                [
                    "code", "evt", "f", "lvl", "msg", "pid", "role", "run", "t", "tid"
                ]
            );
            assert_eq!(v["run"], RUN);
            assert_eq!(v["role"], "guardian");
            assert_eq!(v["pid"], std::process::id());
            assert!(v["tid"].as_u64().unwrap() > 0);
            assert_eq!(v["lvl"], "info");
            assert_eq!(v["evt"], "test.written");
            assert_eq!(v["msg"], "A record was written.");
            check_timestamp(v["t"].as_str().unwrap());
            let timestamp = v["t"].as_str().unwrap();
            assert!(timestamp >= previous.as_str());
            previous = timestamp.into();
            assert!(seen.insert((
                v["f"]["writer"].as_u64().unwrap(),
                v["f"]["index"].as_u64().unwrap()
            )));
        }
    }
    assert_eq!(seen.len(), 800);
    assert!((2..=4).contains(&files), "{files} files");
    drop(log);
    cleanup(&path);
}
#[test]
fn timestamp_format_and_independent_system_offset() {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let text = utai_log::timestamp().unwrap();
    check_timestamp(&text);
    let mut zone = TIME_ZONE_INFORMATION::default();
    // SAFETY: This independent API returns the effective bias.
    let state = unsafe { GetTimeZoneInformation(&mut zone) };
    let bias = match state {
        0 => zone.Bias,
        1 => zone.Bias + zone.StandardBias,
        2 => zone.Bias + zone.DaylightBias,
        other => panic!("GetTimeZoneInformation returned {other}"),
    };
    let minutes: i32 =
        text[24..26].parse::<i32>().unwrap() * 60 + text[27..].parse::<i32>().unwrap();
    assert_eq!(minutes * if &text[23..24] == "+" { 1 } else { -1 }, -bias);
}
fn check_timestamp(text: &str) {
    assert_eq!(text.len(), 29, "{text}");
    for (index, byte) in text.bytes().enumerate() {
        match index {
            4 | 7 => assert_eq!(byte, b'-'),
            10 => assert_eq!(byte, b'T'),
            13 | 16 | 26 => assert_eq!(byte, b':'),
            19 => assert_eq!(byte, b'.'),
            23 => assert!(byte == b'+' || byte == b'-'),
            _ => assert!(byte.is_ascii_digit()),
        }
    }
}
/// The lines of a JSON log file.
fn lines(file: &std::path::Path) -> Vec<(usize, Value)> {
    let text = fs::read_to_string(file).unwrap();
    let line = |line: &str| (line.len(), serde_json::from_str(line).unwrap());
    text.lines().map(line).collect()
}
fn fields(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().unwrap().clone()
}
#[test]
fn a_line_over_the_limit_keeps_its_event_and_code_and_loses_its_long_fields() {
    const LIMIT: usize = utai_log::LOG_LINE_MAX_BYTES as usize;
    let path = folder();
    let log = Logger::new(&path, "core", "core", RUN).unwrap();
    let write = |pad: usize, more: Value| {
        let mut f = fields(json!({"pad": "x".repeat(pad), "small": 1}));
        f.extend(fields(more));
        log.log(
            Level::Warn,
            "test.long",
            "A long line.",
            f,
            Some("TEST_CODE"),
        )
    };
    // The same thread writes every line, so all but the pad have the same length in each.
    write(0, json!({})).unwrap();
    let file = log.current_path().unwrap();
    let rest = lines(&file)[0].0;
    write(LIMIT - rest, json!({})).unwrap();
    write(LIMIT - rest + 1, json!({})).unwrap();
    // Many members of 3 KiB: none is long, so all of them go.
    let many: serde_json::Map<_, _> = (0..100)
        .map(|n| (format!("m{n}"), Value::from("y".repeat(3 * 1024))))
        .collect();
    write(0, Value::Object(many.clone())).unwrap();
    let lines = lines(&file);
    assert_eq!(lines[1].0, LIMIT);
    assert_eq!(lines[1].1["f"]["pad"].as_str().unwrap().len(), LIMIT - rest);
    let (bytes, cut) = &lines[2];
    assert!(*bytes < 1024, "{bytes}");
    assert_eq!(cut["evt"], "test.long");
    assert_eq!(cut["code"], "TEST_CODE");
    assert_eq!(cut["lvl"], "warn");
    let pad = serde_json::to_string(&"x".repeat(LIMIT - rest + 1)).unwrap();
    assert_eq!(
        cut["f"],
        json!({"pad": {"cutBytes": pad.len()}, "small": 1})
    );
    let mut all = fields(json!({"pad": "", "small": 1}));
    all.extend(many);
    let all = serde_json::to_string(&all).unwrap().len();
    assert_eq!(lines[3].1["f"], json!({"cutBytes": all}));
    assert_eq!(lines[3].1["evt"], "test.long");
    assert!(lines.iter().all(|line| line.1.get("lost").is_none()));
    drop(log);
    cleanup(&path);
}
/// The end of a process whose last lines are 8 KiB of bytes that are no UTF-8, as the guardian logs it.
#[test]
fn a_cut_end_of_a_process_keeps_its_exit_code_and_instance() {
    let path = folder();
    let log = Logger::new(&path, "guardian", "guardian", RUN).unwrap();
    // Each byte becomes U+FFFD, three bytes, behind the time of reading and the stream.
    let line = format!(
        "2026-12-21T13:20:09.128+09:00 out {} [invalid utf-8]",
        "\u{fffd}".repeat(8 * 1024)
    );
    let ended = json!({
        "role": "core", "instance": "core", "pid": 4242, "exitCode": "0xC0000005",
        "exitCodeName": "STATUS_ACCESS_VIOLATION", "endClass": "nativeCrash",
        "lastLogLines": vec![line; 20], "stdioLogPath": "logs/core.01234567.stdio.0.log",
    });
    let tail = serde_json::to_string(&ended["lastLogLines"]).unwrap().len();
    assert!(tail as u64 > utai_log::LOG_LINE_MAX_BYTES, "{tail}");
    log.log(
        Level::Info,
        "proc.ended",
        "The child process ended.",
        fields(ended.clone()),
        None,
    )
    .unwrap();
    let [(_, line)] = &lines(&log.current_path().unwrap())[..] else {
        panic!("not one line");
    };
    let mut expected = ended;
    expected["lastLogLines"] = json!({"cutBytes": tail});
    assert_eq!(line["f"], expected);
    drop(log);
    cleanup(&path);
}
#[test]
fn lines_that_could_not_be_written_are_counted_in_the_next_one() {
    let path = folder();
    let log = Logger::with_limit(&path, "guardian", "guardian", RUN, 1).unwrap();
    let write = |event: &str| {
        let f = fields(json!({}));
        log.log_or_report(Level::Info, event, "A line.", f, None);
    };
    write("test.first");
    // The next file cannot be made while every name that the log tries is taken.
    let taken = |index: u64| path.join(format!("guardian.01234567.{index}.jsonl"));
    for index in 1..=NAMES_TRIED {
        fs::write(taken(index), "taken").unwrap();
    }
    write("test.blocked");
    write("test.blocked");
    for index in 1..=NAMES_TRIED {
        fs::remove_file(taken(index)).unwrap();
    }
    write("test.free");
    write("test.after");
    let read = |index: u64| lines(&taken(index));
    assert_eq!(read(0)[0].1["evt"], "test.first");
    let [(_, free)] = &read(1)[..] else {
        panic!("not one line");
    };
    assert_eq!(
        (&free["evt"], &free["lost"]),
        (&json!("test.free"), &json!(2))
    );
    let [(_, after)] = &read(2)[..] else {
        panic!("not one line");
    };
    assert_eq!(after["evt"], "test.after");
    assert!(after.get("lost").is_none(), "{after}");
    // A line that is too long even without its fields is lost as well.
    let long = format!("test.{}", "x".repeat(utai_log::LOG_LINE_MAX_BYTES as usize));
    assert!(
        log.log(Level::Info, &long, "A line.", fields(json!({})), None)
            .is_err()
    );
    write("test.counted");
    assert_eq!(read(3)[0].1["lost"], 1);
    drop(log);
    cleanup(&path);
}
/// Threads that lose lines between those that they write: each lost line is told once, by one line.
#[test]
fn each_lost_line_is_told_once_while_threads_write() {
    const THREADS: u64 = 8;
    const ROUNDS: u64 = 500;
    let path = folder();
    let log = Arc::new(Logger::new(&path, "core", "core", RUN).unwrap());
    let threads: Vec<_> = (0..THREADS)
        .map(|_| {
            let log = log.clone();
            thread::spawn(move || {
                for _ in 0..ROUNDS {
                    // A text that is not ASCII is refused, so the line is lost.
                    let refused = log.log(
                        Level::Info,
                        "test.lost",
                        "caf\u{e9}",
                        fields(json!({})),
                        None,
                    );
                    assert!(refused.is_err());
                    log.log(
                        Level::Info,
                        "test.written",
                        "A line.",
                        fields(json!({})),
                        None,
                    )
                    .unwrap();
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    log.log(
        Level::Info,
        "test.last",
        "The last line.",
        fields(json!({})),
        None,
    )
    .unwrap();
    let lines = lines(&log.current_path().unwrap());
    assert_eq!(lines.len() as u64, THREADS * ROUNDS + 1);
    let told: u64 = lines
        .iter()
        .map(|(_, line)| line.get("lost").map_or(0, |lost| lost.as_u64().unwrap()))
        .sum();
    assert_eq!(told, THREADS * ROUNDS);
    drop(log);
    cleanup(&path);
}
#[test]
fn absent_code_and_nested_values() {
    let path = folder();
    let log = Logger::new(&path, "raw", "test", RUN).unwrap();
    let fields = json!({"nested":{"caf\u{e9}": ["raw"]}})
        .as_object()
        .unwrap()
        .clone();
    log.log(
        Level::Debug,
        "test.raw",
        "Nested data was recorded.",
        fields.clone(),
        None,
    )
    .unwrap();
    let output = path.join("raw.01234567.0.jsonl");
    assert_eq!(log.current_path().unwrap(), output);
    let value: Value = serde_json::from_str(fs::read_to_string(&output).unwrap().trim()).unwrap();
    assert!(value.get("code").is_none());
    assert_eq!(value["f"], Value::Object(fields));
    assert_eq!(value["msg"], "Nested data was recorded.");
    check_timestamp(value["t"].as_str().unwrap());
    let bad = json!({"caf\u{e9}":0}).as_object().unwrap().clone();
    assert!(
        log.log(Level::Info, "test.bad", "A field was refused.", bad, None)
            .is_err()
    );
    drop(log);
    cleanup(&path);
}
