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
#[test]
fn two_writers_that_rotate_at_each_line_lose_none() {
    const LINES: usize = 200;
    let path = folder();
    let writers = ["a", "b"].map(|name| {
        let log = TextLog::events(&path, "child", RUN, 1).unwrap();
        thread::spawn(move || {
            for line in 0..LINES {
                log.write_line(&format!("{name}{line}")).unwrap();
            }
        })
    });
    for writer in writers {
        writer.join().unwrap();
    }
    let mut files = 0;
    let mut seen = std::collections::BTreeSet::new();
    for entry in fs::read_dir(&path).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.starts_with("child.") {
            files += 1;
            seen.insert(fs::read_to_string(path.join(name)).unwrap());
        }
    }
    let expected = ["a", "b"]
        .iter()
        .flat_map(|name| (0..LINES).map(move |line| format!("{name}{line}\n")))
        .collect();
    assert_eq!(seen, expected);
    assert_eq!(files, 2 * LINES);
    cleanup(&path);
}
#[test]
fn a_log_gives_up_when_every_name_that_it_tries_is_taken() {
    let path = folder();
    let taken = |index: u64| path.join(format!("child.01234567.{index}.jsonl"));
    for index in 0..NAMES_TRIED {
        fs::write(taken(index), "taken").unwrap();
    }
    let error = TextLog::events(&path, "child", RUN, 8).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    // One of them is free, and it is the last one that is tried.
    fs::remove_file(taken(NAMES_TRIED - 1)).unwrap();
    let log = TextLog::events(&path, "child", RUN, 8).unwrap();
    assert_eq!(log.current_path().unwrap(), taken(NAMES_TRIED - 1));
    log.write_line("line").unwrap();
    for index in 0..NAMES_TRIED - 1 {
        assert_eq!(fs::read(taken(index)).unwrap(), b"taken");
    }
    drop(log);
    cleanup(&path);
}
#[test]
fn json_fields_utf8_and_concurrent_whole_lines() {
    let path = folder();
    let log = Arc::new(Logger::with_limit(&path, "guardian", "guardian", RUN, 2048).unwrap());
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
    for entry in fs::read_dir(&path).unwrap() {
        let entry = entry.unwrap();
        if entry
            .path()
            .file_name()
            .is_some_and(|name| name == "test-owned")
        {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let index = name
            .strip_prefix("guardian.01234567.")
            .and_then(|name| name.strip_suffix(".jsonl"))
            .expect("JSON filename");
        assert!(index.parse::<u64>().is_ok(), "{name}");
        assert!(entry.metadata().unwrap().len() <= 2048);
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
