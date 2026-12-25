// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    collections::BTreeSet,
    fs::{self, FileTimes},
    os::windows::{fs::FileTimesExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};
use utai_log::{
    LOG_LINE_MAX_BYTES, Level, Logger,
    files::{Limits, LogFile, ReadError, Swept, last_events, read, sources, sweep},
};
use utai_protocol::{
    constants::{LOG_READ_MAX_BYTES, MAX_MESSAGE_BYTES},
    types::{LogKind, LogRead, LogReadResult},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "log-files-{name}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    path
}

/// A closed file with these times and this many bytes.
fn file(folder: &Path, name: &str, created: SystemTime, written: SystemTime, bytes: u64) {
    let file = fs::File::create(folder.join(name)).unwrap();
    file.set_len(bytes).unwrap();
    let times = FileTimes::new().set_modified(written).set_created(created);
    file.set_times(times).unwrap();
}

fn names(folder: &Path) -> BTreeSet<String> {
    fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn set<const N: usize>(names: [&str; N]) -> BTreeSet<String> {
    names.into_iter().map(Into::into).collect()
}

#[test]
fn only_the_whole_name_of_a_log_is_one() {
    for (name, instance, text, index) in [
        ("guardian.01234567.0.jsonl", "guardian", false, 0),
        ("core.89abcdef.12.jsonl", "core", false, 12),
        ("shell_a-2.01234567.stdio.0.log", "shell_a-2", true, 0),
        (
            "Core.01234567.stdio.18446744073709551615.log",
            "Core",
            true,
            u64::MAX,
        ),
    ] {
        let file = LogFile::parse(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(file.instance, instance);
        assert_eq!(file.run8, &name[instance.len() + 1..instance.len() + 9]);
        assert_eq!((file.text, file.index), (text, index), "{name}");
        assert_eq!(file.name(), name);
    }
    for name in [
        "kept.jsonl",
        "core.0123456.0.jsonl",
        "core.012345678.0.jsonl",
        "core.0123456G.0.jsonl",
        "core.0123456A.0.jsonl",
        "core.01234567.00.jsonl",
        "core.01234567.01.jsonl",
        "core.01234567.+1.jsonl",
        "core.01234567.-1.jsonl",
        "core.01234567.18446744073709551616.jsonl",
        "core.01234567..jsonl",
        "core.01234567.0.JSONL",
        "core.01234567.0.json",
        "core.01234567.0.log",
        "core.01234567.stdio.0.jsonl",
        "core.01234567.stdio.0.LOG",
        "core.01234567.text.0.log",
        "core.01234567.0.jsonl.log",
        "core.01234567.0.jsonl ",
        "core.01234567.0.jsonl.",
        "core.01234567.0.jsonl:stream",
        "a.b.01234567.0.jsonl",
        ".01234567.0.jsonl",
        "c\u{e9}.01234567.0.jsonl",
        "crash-core-20261221T132009128-1234.dmp",
        // Names that Windows may read as a device: an extension does not help (ADR-0014 item 14).
        "NUL.01234567.0.jsonl",
        "nul.01234567.stdio.0.log",
        "CON.01234567.0.jsonl",
        "aux.01234567.0.jsonl",
        "PRN.01234567.0.jsonl",
        "COM1.01234567.0.jsonl",
        "lpt9.01234567.stdio.3.log",
    ] {
        assert_eq!(LogFile::parse(name), None, "{name}");
    }
}

/// From the newest run to the oldest. The limits here are 30 days and 100 bytes.
#[test]
fn runs_go_by_age_and_size_but_the_newest_that_has_ended_stays() {
    let path = folder("rules");
    let now = SystemTime::now();
    let ago = |days: u32| now - DAY * days;
    // The newest, and larger than the limit: it stays and does not count.
    let hour = Duration::from_secs(60 * 60);
    file(&path, "core.f0000000.0.jsonl", ago(1), now - hour, 500);
    // 20 + 60 bytes fit, also over several files and kinds of one run.
    file(&path, "core.a0000000.0.jsonl", ago(2), ago(2), 20);
    file(&path, "core.b0000000.0.jsonl", ago(3), ago(3), 40);
    file(&path, "core.b0000000.stdio.0.log", ago(5), ago(5), 20);
    // 50 more would not fit: it goes, and the walk goes on.
    file(&path, "guardian.c0000000.0.jsonl", ago(4), ago(4), 50);
    // 15 more fit.
    file(&path, "guardian.d0000000.0.jsonl", ago(6), ago(6), 15);
    // Written 40 days ago and created now, as a copy of the app root leaves it: the time of the last write counts, so it is
    // too old.
    file(&path, "audio.e0000000.0.jsonl", now, ago(40), 5);
    // Too old, although it would fit.
    file(&path, "audio.10000000.0.jsonl", ago(31), ago(31), 1);
    file(&path, "audio.10000000.stdio.0.log", ago(32), ago(32), 1);
    let limits = Limits {
        age: 30 * DAY,
        bytes: 100,
    };
    let swept = sweep(&path, &limits, now).unwrap();
    assert_eq!(
        names(&path),
        set([
            "core.f0000000.0.jsonl",
            "core.a0000000.0.jsonl",
            "core.b0000000.0.jsonl",
            "core.b0000000.stdio.0.log",
            "guardian.d0000000.0.jsonl",
        ])
    );
    assert_eq!(
        swept,
        Swept {
            deleted_runs: 3,
            deleted_files: 4,
            deleted_bytes: 57,
            kept_runs: 4,
            kept_bytes: 595,
            in_use: 0,
            skipped: vec![],
            folder_is_link: false,
        }
    );
    fs::remove_dir_all(path).unwrap();
}

/// A run that ended at a time ahead of the clock, as on a machine whose clock was wrong, counts as no age. The newest run
/// that has ended stays, and so does the newest at or before now, which a user would report: else that run could go by
/// the limits for as long as the other one lies ahead. If every run that has ended lies ahead, the newest of them stays.
#[test]
fn a_run_ahead_of_the_clock_does_not_take_the_place_of_the_newest_at_or_before_now() {
    let path = folder("ahead");
    let now = SystemTime::now();
    let hour = Duration::from_secs(60 * 60);
    file(&path, "core.a0000000.0.jsonl", now, now + 365 * DAY, 10);
    file(&path, "core.b0000000.0.jsonl", now, now + DAY, 200);
    // The last run, flooded; it stays and does not count.
    file(&path, "core.c0000000.0.jsonl", now - hour, now - hour, 500);
    file(&path, "core.d0000000.0.jsonl", now - DAY, now - DAY, 50);
    let limits = Limits {
        age: 30 * DAY,
        bytes: 100,
    };
    let swept = sweep(&path, &limits, now).unwrap();
    assert_eq!(
        names(&path),
        set([
            "core.a0000000.0.jsonl",
            "core.c0000000.0.jsonl",
            "core.d0000000.0.jsonl",
        ]),
        "{swept:?}"
    );
    assert_eq!((swept.kept_runs, swept.deleted_bytes), (3, 200));
    // Only a run ahead of the clock, larger than the limit.
    for run in ["a", "c", "d"] {
        fs::remove_file(path.join(format!("core.{run}0000000.0.jsonl"))).unwrap();
    }
    file(&path, "core.e0000000.0.jsonl", now, now + 2 * DAY, 500);
    let swept = sweep(&path, &limits, now).unwrap();
    assert_eq!(names(&path), set(["core.e0000000.0.jsonl"]), "{swept:?}");
    fs::remove_dir_all(path).unwrap();
}

/// The last run, a few seconds ahead of the clock as after a step of it, and over the limit, stays beside the newest run
/// at or before now, also over the limit: neither counts.
#[test]
fn a_last_run_a_little_ahead_of_the_clock_stays() {
    let path = folder("skew");
    let now = SystemTime::now();
    let ahead = now + Duration::from_secs(10);
    file(&path, "core.c0000000.0.jsonl", ahead, ahead, 500);
    file(&path, "core.d0000000.0.jsonl", now - DAY, now - DAY, 150);
    let limits = Limits {
        age: 30 * DAY,
        bytes: 100,
    };
    let swept = sweep(&path, &limits, now).unwrap();
    assert_eq!(
        names(&path),
        set(["core.c0000000.0.jsonl", "core.d0000000.0.jsonl"]),
        "{swept:?}"
    );
    assert_eq!((swept.kept_runs, swept.deleted_runs), (2, 0), "{swept:?}");
    fs::remove_dir_all(path).unwrap();
}

/// The runs ahead of the clock come after those at or before now, the nearest first, so that runs which lie far ahead do
/// not take the size from those of the last days.
#[test]
fn runs_ahead_of_the_clock_are_walked_last_and_the_nearest_first() {
    let path = folder("later");
    let now = SystemTime::now();
    let run = |name: &str, time: SystemTime, bytes: u64| {
        file(&path, &format!("core.{name}.0.jsonl"), time, time, bytes);
    };
    // The newest by its time, which stays.
    run("a0000000", now + 365 * DAY, 10);
    run("b0000000", now + 30 * DAY, 40);
    run("c0000000", now + DAY, 40);
    // The last run, which stays, and one of the day before.
    run("d0000000", now - Duration::from_secs(60 * 60), 10);
    run("e0000000", now - DAY, 60);
    let limits = Limits {
        age: 30 * DAY,
        bytes: 100,
    };
    // e counts 60, c 40 more; b does not fit.
    let swept = sweep(&path, &limits, now).unwrap();
    assert_eq!(
        names(&path),
        set([
            "core.a0000000.0.jsonl",
            "core.c0000000.0.jsonl",
            "core.d0000000.0.jsonl",
            "core.e0000000.0.jsonl",
        ]),
        "{swept:?}"
    );
    fs::remove_dir_all(path).unwrap();
}

/// A log folder that is a link or a junction is left alone, as the crash folder is: nothing in it is looked at or deleted.
#[test]
fn a_folder_that_is_a_link_is_left_alone() {
    let path = folder("target");
    let old = SystemTime::now() - 60 * DAY;
    file(&path, "core.11111111.0.jsonl", old, old, 1);
    file(&path, "core.22222222.0.jsonl", old + DAY, old + DAY, 1);
    let link = path.with_extension("link");
    junction(&link, &path);
    let swept = sweep(&link, &Limits::RUNS, SystemTime::now()).unwrap();
    let left_alone = Swept {
        folder_is_link: true,
        ..Swept::default()
    };
    assert_eq!(swept, left_alone);
    assert_eq!(names(&path).len(), 2);
    // The folder itself.
    let swept = sweep(&path, &Limits::RUNS, SystemTime::now()).unwrap();
    assert_eq!(swept.deleted_runs, 1, "{swept:?}");
    fs::remove_dir(link).unwrap();
    fs::remove_dir_all(path).unwrap();
}

/// A reparse point that does not stand for another name, as the placeholder of a file that a cloud service syncs has
/// one, leaves a file of a log a file: it is looked at without what its tag asks for and goes with its run.
#[test]
fn a_file_with_a_reparse_point_that_is_no_link_is_a_file() {
    let path = folder("placeholder");
    let now = SystemTime::now();
    let old = now - 60 * DAY;
    file(&path, "core.22222222.0.jsonl", now, now, 1);
    file(&path, "core.11111111.0.jsonl", old, old, 1);
    tag(&path.join("core.11111111.0.jsonl"), old);
    let swept = sweep(&path, &Limits::RUNS, now).unwrap();
    assert_eq!(names(&path), set(["core.22222222.0.jsonl"]), "{swept:?}");
    assert_eq!((swept.deleted_runs, swept.kept_runs), (1, 1), "{swept:?}");
    fs::remove_dir_all(path).unwrap();
}

/// A junction, made without rights of an administrator, at `from` that leads to `to`.
fn junction(from: &Path, to: &Path) {
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([from, to])
        // With a console of its own, so that a Ctrl+C in that of the tests cannot end it.
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

/// Gives a closed file a reparse point whose tag is that of a third party and does not stand for another name, then
/// these times. The tags of a cloud service belong to Microsoft, and only the driver of that service may set them.
fn tag(path: &Path, time: SystemTime) {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
        System::{IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT},
    };
    /// Neither Microsoft's bit 31 nor the name surrogate's bit 29.
    const TAG: u32 = 0x0000_7e57;
    let file = fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .unwrap();
    // REPARSE_GUID_DATA_BUFFER: the tag, the length of the data, two reserved bytes, the GUID of the third party, the data.
    let data = [7u8; 8];
    let mut buffer = Vec::new();
    buffer.extend_from_slice(&TAG.to_le_bytes());
    buffer.extend_from_slice(&(data.len() as u16).to_le_bytes());
    buffer.extend_from_slice(&[0; 2]);
    buffer.extend_from_slice(&[0x5a; 16]);
    buffer.extend_from_slice(&data);
    let mut returned = 0;
    // SAFETY: The handle is open for writing, the input is the buffer with its length, and there is neither an output
    // nor an overlapped call.
    let set = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            buffer.as_ptr().cast(),
            buffer.len() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(set, 0, "{}", std::io::Error::last_os_error());
    let times = FileTimes::new().set_modified(time).set_created(time);
    file.set_times(times).unwrap();
}

/// A run exactly as old as the limit stays, and so does one that fills the limit of the size exactly.
#[test]
fn the_limits_hold_up_to_their_last_unit() {
    let path = folder("exact");
    let now = SystemTime::now();
    let limits = Limits {
        age: 30 * DAY,
        bytes: 100,
    };
    let recent = now - Duration::from_secs(60);
    file(&path, "core.a0000000.0.jsonl", recent, recent, 1);
    file(&path, "core.b0000000.0.jsonl", now - DAY, now - DAY, 60);
    let limit = now - limits.age;
    file(&path, "core.c0000000.0.jsonl", limit, limit, 40);
    let over = limit - Duration::from_millis(1);
    file(&path, "core.d0000000.0.jsonl", over, over, 0);
    let swept = sweep(&path, &limits, now).unwrap();
    assert_eq!(
        names(&path),
        set([
            "core.a0000000.0.jsonl",
            "core.b0000000.0.jsonl",
            "core.c0000000.0.jsonl",
        ]),
        "{swept:?}"
    );
    fs::remove_dir_all(path).unwrap();
}

#[test]
fn the_only_run_that_has_ended_stays_however_old_and_large_it_is() {
    let path = folder("newest");
    let old = SystemTime::now() - 400 * DAY;
    file(&path, "core.01234567.0.jsonl", old, old, 1000);
    let nothing = Limits {
        age: Duration::ZERO,
        bytes: 0,
    };
    let swept = sweep(&path, &nothing, SystemTime::now()).unwrap();
    assert_eq!(names(&path), set(["core.01234567.0.jsonl"]));
    assert_eq!((swept.kept_runs, swept.deleted_runs), (1, 0));
    fs::remove_dir_all(path).unwrap();
}

/// A log that has rolled twice, so that it holds its first and its third file, and a closed file of another instance of
/// the same run. Each would go by the limits if the run had ended.
#[test]
fn a_run_that_is_still_going_loses_nothing() {
    let path = folder("running");
    let run = "fedcba9876543210fedcba9876543210";
    let log = Logger::with_limit(&path, "guardian", "guardian", run, 1).unwrap();
    for _ in 0..3 {
        log.log(
            Level::Info,
            "test.line",
            "A line.",
            Default::default(),
            None,
        )
        .unwrap();
    }
    let now = SystemTime::now();
    let old = now - 60 * DAY;
    file(&path, "core.fedcba98.0.jsonl", old, old, 10);
    // The newest run that has ended, which always stays.
    let recent = now - Duration::from_secs(60);
    file(&path, "other.01234567.0.jsonl", recent, recent, 10);
    let nothing = Limits {
        age: Duration::ZERO,
        bytes: 0,
    };
    let before = names(&path);
    let swept = sweep(&path, &nothing, now).unwrap();
    assert_eq!(names(&path), before);
    assert_eq!(swept.in_use, 1, "{swept:?}");
    assert_eq!(swept.kept_runs, 2, "{swept:?}");
    assert!(swept.skipped.is_empty(), "{swept:?}");
    // It goes on writing.
    log.log(
        Level::Info,
        "test.line",
        "A line.",
        Default::default(),
        None,
    )
    .unwrap();
    drop(log);
    fs::remove_dir_all(path).unwrap();
}

/// Only regular files in the folder itself with the whole name of a log are deleted. A folder or a junction with such a
/// name is neither entered nor deleted.
#[test]
fn every_other_entry_stays() {
    let path = folder("foreign");
    let old = SystemTime::now() - 60 * DAY;
    let outside = folder("outside");
    file(&outside, "core.11111111.0.jsonl", old, old, 1);
    fs::create_dir(path.join("crash")).unwrap();
    file(&path.join("crash"), "a.dmp", old, old, 1);
    file(&path.join("crash"), "core.11111111.0.jsonl", old, old, 1);
    fs::create_dir(path.join("core.11111111.stdio.0.log")).unwrap();
    junction(&path.join("core.11111111.1.jsonl"), &outside);
    for name in ["kept.jsonl", "core.1111111.0.jsonl", "core.11111111.0.txt"] {
        file(&path, name, old, old, 1);
    }
    // These two are ours: one is the newest run that has ended, the other goes.
    file(&path, "core.22222222.0.jsonl", old, old + DAY, 1);
    file(&path, "core.11111111.0.jsonl", old, old, 1);
    let before = names(&path);
    let swept = sweep(&path, &Limits::RUNS, SystemTime::now()).unwrap();
    let mut left = before.clone();
    left.remove("core.11111111.0.jsonl");
    assert_eq!(names(&path), left);
    assert_eq!((swept.deleted_files, swept.kept_runs), (1, 1), "{swept:?}");
    assert_eq!(names(&outside), set(["core.11111111.0.jsonl"]));
    assert_eq!(
        names(&path.join("crash")),
        set(["a.dmp", "core.11111111.0.jsonl"])
    );
    // The junction first, so that the removal does not go through it.
    fs::remove_dir(path.join("core.11111111.1.jsonl")).unwrap();
    fs::remove_dir_all(path).unwrap();
    fs::remove_dir_all(outside).unwrap();
}

#[test]
fn a_folder_that_cannot_be_listed_is_an_error() {
    let path = folder("missing").join("logs");
    let error = sweep(&path, &Limits::RUNS, SystemTime::now()).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    let error = sources(&path, "01234567").unwrap_err();
    assert!(
        matches!(&error, ReadError::Unreadable(failure) if failure.path == path && failure.os_error == 3),
        "{error:?}"
    );
    fs::remove_dir(path.parent().unwrap()).unwrap();
}

fn ask(
    folder: &Path,
    source: &str,
    from: Option<u64>,
    before: Option<u64>,
    max: u32,
) -> Result<LogReadResult, ReadError> {
    read(
        folder,
        &LogRead {
            source: source.into(),
            from_offset: from,
            before_offset: before,
            max_bytes: max,
        },
    )
}

/// The bytes of the lines of an answer as JSON, each with its comma.
fn json_of_lines(answer: &LogReadResult) -> usize {
    answer
        .lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap().len() + 1)
        .sum()
}

/// An answer fits a message with its envelope, and more than one line only within `LOG_READ_MAX_BYTES`.
fn fits(answer: &LogReadResult) {
    let bytes = serde_json::to_vec(answer).unwrap().len();
    assert!(bytes + 1024 < MAX_MESSAGE_BYTES as usize, "{bytes} bytes");
    if answer.lines.len() > 1 {
        assert!(json_of_lines(answer) as u64 <= LOG_READ_MAX_BYTES);
    }
}

/// All lines from `from` on, following `nextOffset`, and the last answer.
fn forwards(folder: &Path, source: &str, from: u64, max: u32) -> (Vec<String>, LogReadResult) {
    let (mut lines, mut at) = (Vec::new(), from);
    loop {
        let answer = ask(folder, source, Some(at), None, max).unwrap();
        fits(&answer);
        assert!(answer.next_offset >= at, "{at}: {answer:?}");
        lines.extend(answer.lines.iter().cloned());
        if answer.eof {
            return (lines, answer);
        }
        assert!(answer.next_offset > at, "no progress at {at}");
        at = answer.next_offset;
    }
}

/// All lines that end before `before`, or before the end, following `startOffset`.
fn backwards(folder: &Path, source: &str, mut before: Option<u64>, max: u32) -> Vec<String> {
    let mut lines = Vec::new();
    loop {
        let answer = ask(folder, source, None, before, max).unwrap();
        fits(&answer);
        lines.splice(0..0, answer.lines.iter().cloned());
        if answer.start_offset == 0 {
            return lines;
        }
        assert!(
            before.is_none_or(|before| answer.start_offset < before),
            "no progress before {before:?}"
        );
        before = Some(answer.start_offset);
    }
}

/// From every offset forwards, and before every offset backwards, each whole line comes exactly once: empty, long and
/// multibyte lines, broken UTF-8, and an end without a line end, which no read gives as a line.
#[test]
fn every_offset_gives_each_whole_line_once_in_both_directions() {
    let path = folder("offsets");
    let name = "core.01234567.0.jsonl";
    let raw: [&[u8]; 6] = [
        b"",
        b"a",
        &[b'x'; 300],
        "\u{e9}\u{1f3b5} \u{3b1}".as_bytes(),
        &[0xff, b'b', 0xe2, 0x82],
        b"",
    ];
    let mut content = Vec::new();
    // Start, end with its line end, and text of each line.
    let mut lines = Vec::new();
    for line in raw {
        let start = content.len() as u64;
        content.extend_from_slice(line);
        content.push(b'\n');
        lines.push((
            start,
            content.len() as u64,
            String::from_utf8_lossy(line).into_owned(),
        ));
    }
    let finished = content.len() as u64;
    content.extend_from_slice(b"tail without an end");
    fs::write(path.join(name), &content).unwrap();
    let size = content.len() as u64;
    assert_eq!(lines[4].2, "\u{fffd}b\u{fffd}");
    let texts = |keep: &dyn Fn(u64, u64) -> bool| -> Vec<String> {
        lines
            .iter()
            .filter(|(start, end, _)| keep(*start, *end))
            .map(|(.., text)| text.clone())
            .collect()
    };
    for max in [0, 1, 400, 65536] {
        for offset in 0..=size {
            let (got, last) = forwards(&path, name, offset, max);
            assert_eq!(
                got,
                texts(&|start, _| start >= offset),
                "from {offset}, {max}"
            );
            assert_eq!(
                last.next_offset,
                offset.max(finished),
                "from {offset}, {max}"
            );
            assert_eq!(last.unfinished_bytes, size - last.next_offset);
            let got = backwards(&path, name, Some(offset), max);
            assert_eq!(
                got,
                texts(&|_, end| end <= offset),
                "before {offset}, {max}"
            );
        }
        assert_eq!(backwards(&path, name, None, max), texts(&|_, _| true));
    }
    // One answer from the end of the file has all lines that fit, with what the end has without a line end.
    let answer = ask(&path, name, None, None, 65536).unwrap();
    assert_eq!(answer.lines, texts(&|_, _| true));
    assert_eq!((answer.start_offset, answer.next_offset), (0, finished));
    assert!(answer.eof);
    assert_eq!(answer.unfinished_bytes, size - finished);
    assert_eq!((answer.previous, answer.next), (None, None));
    // Only the last line fits; it comes all the same, and the next answer has the one before it.
    let answer = ask(&path, name, None, Some(lines[3].1), 1).unwrap();
    assert_eq!(answer.lines, [lines[3].2.clone()]);
    assert_eq!(
        (answer.start_offset, answer.next_offset),
        (lines[3].0, lines[3].1)
    );
    assert!(!answer.eof);
    assert_eq!(answer.unfinished_bytes, 0);
    fs::remove_dir_all(path).unwrap();
}

/// A stretch without a line end that is longer than a line may be, also at the end of the file, or whose JSON form alone
/// would be too large for a message, comes as its first 1,024 bytes and ` [cut]`, as after a power loss. The walk
/// forwards and the walk backwards see the same lines, every answer fits a message, and 512 KiB counts as
/// `LOG_READ_MAX_BYTES`.
#[test]
fn a_damaged_or_long_line_comes_cut_and_both_walks_agree() {
    let path = folder("damage");
    let max = LOG_LINE_MAX_BYTES as usize;
    let cut = |byte: u8| String::from_utf8(vec![byte; 1024]).unwrap() + " [cut]";
    let mut cases: Vec<(Vec<u8>, Vec<String>, u64)> = Vec::new();
    for zeros in [200 * 1024, 300 * 1024] {
        let mut content = b"good 1\n".to_vec();
        content.resize(content.len() + zeros, 0);
        content.extend_from_slice(b"good 2\ngood 3\n");
        cases.push((content, vec!["good 1".into(), cut(0), "good 3".into()], 0));
    }
    let mut content = b"a\n".to_vec();
    for (byte, length) in [(b'\\', max), (1, max), (b'x', max + 1)] {
        content.resize(content.len() + length, byte);
        content.push(b'\n');
    }
    content.extend_from_slice(b"b\n");
    let backslashes = "\\".repeat(max);
    let lines = vec!["a".into(), backslashes, cut(1), cut(b'x'), "b".into()];
    cases.push((content, lines, 0));
    // One control character more than the longest line that our writers make, whose JSON form is then 4 bytes too long.
    let mut content = vec![1];
    content.resize(max, b'\\');
    content.push(b'\n');
    let first = format!("\u{1}{}", "\\".repeat(1023)) + " [cut]";
    cases.push((content, vec![first], 0));
    // A text file of escape characters: each line grows six times as JSON.
    let mut content = Vec::new();
    for _ in 0..40 {
        content.resize(content.len() + 8192, 0x1b);
        content.push(b'\n');
    }
    cases.push((content, vec!["\u{1b}".repeat(8192); 40], 0));
    // A stretch of 2 MiB without a line end ends at each multiple of 512 KiB that lies more than a line behind its start,
    // and each part comes cut, the last one too.
    let mut content = b"a\n".to_vec();
    content.resize(content.len() + 2 * 1024 * 1024, b'x');
    content.extend_from_slice(b"\nb\n");
    let mut lines = vec!["a".to_owned()];
    lines.extend(vec![cut(b'x'); 4]);
    lines.extend(["xx [cut]".to_owned(), "b".to_owned()]);
    cases.push((content, lines, 0));
    // Zero bytes at the end, which no line end follows: more than a line may have are damage and come cut, fewer may
    // be a line that is being written.
    let mut content = b"good\n".to_vec();
    content.resize(content.len() + 300 * 1024, 0);
    cases.push((content, vec!["good".into(), cut(0)], 0));
    let mut content = b"good\n".to_vec();
    content.resize(content.len() + max, 0);
    cases.push((content, vec!["good".into()], max as u64));
    cases.push((vec![0; max + 1], vec![cut(0)], 0));
    for (index, (content, lines, unfinished)) in cases.into_iter().enumerate() {
        let name = format!("core.01234567.{index}.jsonl");
        fs::write(path.join(&name), &content).unwrap();
        for max in [64 * 1024, 512 * 1024] {
            let (forward, last) = forwards(&path, &name, 0, max);
            assert!(forward == lines, "case {index}, {max}: forwards");
            assert_eq!(last.unfinished_bytes, unfinished, "case {index}");
            let backward = backwards(&path, &name, None, max);
            assert!(backward == lines, "case {index}, {max}: backwards");
        }
    }
    fs::remove_dir_all(path).unwrap();
}

/// A file that another program holds without sharing it is read again until it is free, for up to a second, as every
/// read of a file is (ADR-0014 item 16); after that the read fails with the OS error and the wait.
#[test]
fn a_held_file_is_read_again_until_it_is_free() {
    use std::os::windows::fs::OpenOptionsExt;
    let path = folder("held");
    let name = "core.01234567.0.jsonl";
    fs::write(path.join(name), b"line\n").unwrap();
    let hold = || {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path.join(name))
            .unwrap()
    };
    let held = hold();
    let released = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
    });
    let answer = ask(&path, name, Some(0), None, 65536).unwrap();
    assert_eq!(answer.lines, ["line"]);
    released.join().unwrap();
    let held = hold();
    let begun = std::time::Instant::now();
    let refused = ask(&path, name, Some(0), None, 65536);
    assert!(begun.elapsed() >= utai_storage::PATIENCE);
    assert!(
        matches!(&refused, Err(ReadError::Unreadable(failure))
            if failure.os_error == 32 && failure.waited.is_some_and(|waited| waited.tries > 1)),
        "{refused:?}"
    );
    drop(held);
    fs::remove_dir_all(path).unwrap();
}

/// A request whose source is no name of a log file is refused before the folder is looked at: this folder does not even
/// exist at first.
#[test]
fn a_name_that_is_no_log_file_touches_nothing() {
    let path = folder("names").join("logs");
    for name in [
        "",
        "..\\core.01234567.0.jsonl",
        "../core.01234567.0.jsonl",
        "\\core.01234567.0.jsonl",
        "\\\\server\\logs\\core.01234567.0.jsonl",
        "crash\\a.dmp",
        "crash\\core.01234567.0.jsonl",
        "core.01234567.0.jsonl:stream",
        "core.01234567.0.jsonl::$DATA",
        "core.01234567.00.jsonl",
        "NUL.01234567.0.jsonl",
        "COM1.01234567.stdio.0.log",
        "settings.json",
    ] {
        let refused = ask(&path, name, None, None, 1);
        assert!(
            matches!(refused, Err(ReadError::Request(_))),
            "{name}: {refused:?}"
        );
    }
    let both = ask(&path, "core.01234567.0.jsonl", Some(0), Some(0), 1);
    assert!(matches!(both, Err(ReadError::Request(_))), "{both:?}");
    // The listing fails, with the folder named.
    let unlisted = ask(&path, "core.01234567.0.jsonl", None, None, 1);
    assert!(
        matches!(&unlisted, Err(ReadError::Unreadable(failure)) if failure.path == path),
        "{unlisted:?}"
    );
    fs::create_dir(&path).unwrap();
    let gone = ask(&path, "core.01234567.0.jsonl", None, None, 1);
    let file = path.join("core.01234567.0.jsonl");
    assert!(
        matches!(&gone, Err(ReadError::Absent(path)) if *path == file),
        "{gone:?}"
    );
    fs::write(path.join("core.01234567.0.jsonl"), b"line\n").unwrap();
    for (from, before) in [(Some(6), None), (None, Some(6))] {
        let behind = ask(&path, "core.01234567.0.jsonl", from, before, 1);
        assert!(matches!(behind, Err(ReadError::Request(_))), "{behind:?}");
    }
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// Only what the listing calls a regular file is listed or read: a folder, a junction and, where this account may make
/// one, a link with the name of a log count as no file.
#[test]
fn a_link_or_a_folder_with_the_name_of_a_log_is_no_file() {
    let path = folder("links");
    let outside = folder("links-outside");
    fs::write(outside.join("secret.txt"), b"not a log\n").unwrap();
    fs::write(path.join("core.01234567.0.jsonl"), b"line\n").unwrap();
    fs::create_dir(path.join("core.01234567.1.jsonl")).unwrap();
    junction(&path.join("core.01234567.2.jsonl"), &outside);
    let mut others = vec!["core.01234567.1.jsonl", "core.01234567.2.jsonl"];
    match std::os::windows::fs::symlink_file(
        outside.join("secret.txt"),
        path.join("core.01234567.3.jsonl"),
    ) {
        Ok(()) => others.push("core.01234567.3.jsonl"),
        // ERROR_PRIVILEGE_NOT_HELD: neither an administrator nor developer mode.
        Err(error) if error.raw_os_error() == Some(1314) => {
            eprintln!("no right to make a link here; only the folder and the junction are tried");
        }
        Err(error) => panic!("{error}"),
    }
    let listed = sources(&path, "01234567").unwrap();
    assert_eq!(listed.sources.len(), 1, "{listed:?}");
    let chain = &listed.sources[0];
    assert_eq!(
        (chain.source.as_str(), chain.files, chain.bytes),
        ("core.01234567.0.jsonl", 1, 5)
    );
    let answer = ask(&path, "core.01234567.0.jsonl", Some(0), None, 1).unwrap();
    assert_eq!((answer.lines, answer.next), (vec!["line".to_owned()], None));
    for name in others {
        let refused = ask(&path, name, None, None, 1);
        assert!(
            matches!(&refused, Err(ReadError::Absent(_))),
            "{name}: {refused:?}"
        );
    }
    fs::remove_dir(path.join("core.01234567.2.jsonl")).unwrap();
    fs::remove_dir_all(path).unwrap();
    fs::remove_dir_all(outside).unwrap();
}

/// One entry for each chain, named by its newest file: the chains of the run that is going first, however old, then the
/// newest runs; in a run by instance, events before text. Other names stay out.
#[test]
fn sources_give_one_entry_per_chain_with_this_run_first() {
    let path = folder("sources");
    let now = SystemTime::now();
    let ago = |hours: u32| now - Duration::from_secs(60 * 60) * hours;
    for (name, hours, bytes) in [
        ("core.aaaaaaaa.0.jsonl", 49, 10),
        ("core.aaaaaaaa.3.jsonl", 48, 20),
        ("core.aaaaaaaa.stdio.0.log", 48, 30),
        ("audio.aaaaaaaa.0.jsonl", 48, 40),
        ("guardian.bbbbbbbb.0.jsonl", 1, 50),
        ("core.cccccccc.0.jsonl", 25, 60),
        ("core.cccccccc.1.jsonl", 24, 70),
        ("notes.txt", 0, 1),
        ("core.aaaaaaaa.0.jsonl.part", 0, 1),
    ] {
        file(&path, name, ago(hours), ago(hours), bytes);
    }
    fs::create_dir(path.join("crash")).unwrap();
    file(&path.join("crash"), "core.dddddddd.0.jsonl", now, now, 1);
    let listed = sources(&path, "aaaaaaaa").unwrap();
    assert_eq!(listed.folder, path.display().to_string());
    assert_eq!((listed.run.as_str(), listed.omitted), ("aaaaaaaa", 0));
    let entries: Vec<_> = listed
        .sources
        .iter()
        .map(|s| {
            (
                s.source.as_str(),
                s.instance.as_str(),
                s.run.as_str(),
                s.kind.clone(),
                s.files,
                s.bytes,
            )
        })
        .collect();
    assert_eq!(
        entries,
        [
            (
                "audio.aaaaaaaa.0.jsonl",
                "audio",
                "aaaaaaaa",
                LogKind::Events,
                1,
                40
            ),
            (
                "core.aaaaaaaa.3.jsonl",
                "core",
                "aaaaaaaa",
                LogKind::Events,
                2,
                30
            ),
            (
                "core.aaaaaaaa.stdio.0.log",
                "core",
                "aaaaaaaa",
                LogKind::Text,
                1,
                30
            ),
            (
                "guardian.bbbbbbbb.0.jsonl",
                "guardian",
                "bbbbbbbb",
                LogKind::Events,
                1,
                50
            ),
            (
                "core.cccccccc.1.jsonl",
                "core",
                "cccccccc",
                LogKind::Events,
                2,
                130
            ),
        ]
    );
    for source in &listed.sources {
        let modified = source.modified.as_deref().unwrap();
        assert!(utai_log::is_timestamp(modified), "{modified}");
    }
    // The time of the newest file of the chain.
    assert_eq!(
        listed.sources[1].modified,
        Some(utai_log::timestamp_of(ago(48)).unwrap())
    );
    fs::remove_dir_all(path).unwrap();
}

/// However many chains there are, the answer stays within half a message; the oldest are counted, not sent.
#[test]
fn sources_stay_within_half_a_message() {
    let path = folder("many");
    let now = SystemTime::now();
    let count = 2000;
    for n in 0..count {
        let name = format!("{n:0150}.abcdef01.0.jsonl");
        file(&path, &name, now, now, 1);
    }
    let listed = sources(&path, "01234567").unwrap();
    let entries: usize = listed
        .sources
        .iter()
        .map(|s| serde_json::to_vec(s).unwrap().len() + 1)
        .sum();
    assert!(entries <= 512 * 1024, "{entries}");
    assert!(listed.omitted > 0, "{}", listed.sources.len());
    assert_eq!(listed.sources.len() + listed.omitted as usize, count);
    assert!(serde_json::to_vec(&listed).unwrap().len() + 1024 < MAX_MESSAGE_BYTES as usize);
    fs::remove_dir_all(path).unwrap();
}

/// A chain that rolled and lost its middle files to its bound: each file names the next lower and the lowest later
/// one that is there, `previous` when the lines reach its start and `next` with its end.
#[test]
fn a_file_names_its_neighbours_in_the_chain() {
    let path = folder("chain");
    let run = "fedcba98".to_owned() + &"0".repeat(24);
    let log = Logger::with_limit(&path, "core", "core", &run, 1).unwrap();
    for _ in 0..6 {
        log.log(
            Level::Info,
            "test.line",
            "A line.",
            Default::default(),
            None,
        )
        .unwrap();
    }
    let name = |index: u64| format!("core.fedcba98.{index}.jsonl");
    // The first and the last three stay.
    let listed = sources(&path, "fedcba98").unwrap();
    assert_eq!(listed.sources.len(), 1);
    assert_eq!(
        (listed.sources[0].source.clone(), listed.sources[0].files),
        (name(5), 4)
    );
    for (index, from, previous, next) in [
        (0, Some(0), None, Some(3)),
        (3, Some(0), Some(0), Some(4)),
        (4, None, Some(3), Some(5)),
        (5, None, Some(4), None),
    ] {
        let answer = ask(&path, &name(index), from, None, 65536).unwrap();
        assert_eq!(answer.lines.len(), 1, "{index}");
        assert!(answer.eof);
        assert_eq!(answer.previous, previous.map(name), "{index}");
        assert_eq!(answer.next, next.map(name), "{index}");
    }
    // Not at the start of the file: no previous.
    let line = fs::metadata(path.join(name(3))).unwrap().len();
    let answer = ask(&path, &name(3), Some(line), None, 1).unwrap();
    assert_eq!((answer.lines.len(), answer.previous.clone()), (0, None));
    assert_eq!(answer.next, Some(name(4)));
    // Not at its end: no next. A text chain with three lines of 10 bytes in its first file and one in the second.
    let text = utai_log::TextLog::new(&path, "core", &run, 30).unwrap();
    for n in 1..=4 {
        text.write_line(&format!("line {n:04}")).unwrap();
    }
    let first = "core.fedcba98.stdio.0.log";
    let answer = ask(&path, first, Some(0), None, 1).unwrap();
    assert_eq!(answer.lines, ["line 0001"]);
    assert!(!answer.eof);
    assert_eq!((answer.previous, answer.next), (None, None));
    let answer = ask(&path, first, Some(10), None, 65536).unwrap();
    assert_eq!(answer.lines, ["line 0002", "line 0003"]);
    assert!(answer.eof);
    assert_eq!(answer.next.as_deref(), Some("core.fedcba98.stdio.1.log"));
    drop((log, text));
    fs::remove_dir_all(path).unwrap();
}

/// The folder of a run in which audio was started three times. The third process is there already when somebody asks for
/// what the second one wrote.
#[test]
fn the_last_events_of_a_process_are_not_those_of_the_ones_before_and_after_it() {
    let path = folder("last");
    let line = |pid: u32, n: usize| format!(r#"{{"evt":"test.line","pid":{pid},"f":{{"n":{n}}}}}"#);
    let write = |name: &str, lines: &[String], unfinished: &str| {
        fs::write(path.join(name), lines.join("\n") + "\n" + unfinished).unwrap();
    };
    let lines = |pid, numbers: std::ops::Range<usize>| numbers.map(|n| line(pid, n)).collect();
    let [first, second, more, third]: [Vec<_>; 4] = [
        lines(10, 0..3),
        lines(20, 0..5),
        lines(20, 5..30),
        lines(30, 0..2),
    ];
    write("audio.01234567.0.jsonl", &first, "");
    write("audio.01234567.1.jsonl", &second, "");
    // It ended in the middle of a line.
    write("audio.01234567.2.jsonl", &more, "{\"evt\":");
    write("audio.01234567.10.jsonl", &third, "");
    write("core.01234567.11.jsonl", &lines(20, 90..95), "");
    write("audio.89abcdef.12.jsonl", &lines(20, 90..95), "");
    write("audio.01234567.stdio.13.log", &lines(20, 90..95), "");
    let last = |pid, most| last_events(&path, "audio", "01234567", pid, most).unwrap();
    assert_eq!(last(20, 20), more[5..]);
    assert_eq!(last(10, 20), first);
    assert_eq!(last(30, 1), third[1..]);
    assert_eq!(last(40, 20), [""; 0]);
    assert_eq!(
        last_events(&path, "probe", "01234567", 20, 20).unwrap(),
        [""; 0]
    );

    // No more than a read gives.
    let long = |n| format!(r#"{{"pid":50,"text":"{}{n}"}}"#, "x".repeat(20_000));
    write("audio.01234567.14.jsonl", &[1, 2, 3, 4].map(long), "");
    assert_eq!(last(50, 20), [2, 3, 4].map(long));
    fs::remove_dir_all(&path).unwrap();
    let error = last_events(&path, "audio", "01234567", 20, 20).unwrap_err();
    assert!(matches!(error, ReadError::Unreadable(_)), "{error:?}");
}
