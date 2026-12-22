// SPDX-License-Identifier: GPL-3.0-or-later
//! Unbuffered, thread-safe rolling logs. A log bounds its own chain of files; [`files::sweep`] deletes the runs that
//! have ended and that the limits no longer keep.
pub mod files;

use files::LogFile;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    borrow::Cow,
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use utai_protocol::constants::LOG_ROTATION_BYTES;

pub const JSON_EXTENSION: &str = "jsonl";

/// How many names a log tries for its next file before it reports that the name is taken.
pub const NAMES_TRIED: u64 = 1000;

/// How many of its last files a chain keeps besides its first one, which holds the versions, the devices and the start.
/// A chain therefore has at most this many and one files of `LOG_ROTATION_BYTES`.
pub const LAST_FILES_KEPT: usize = 3;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

struct State {
    file: File,
    index: u64,
    bytes: u64,
    path: PathBuf,
    /// The first file once a later one is written. It stays open until the log is dropped: the guardian's sweep takes a run
    /// whose files can all be opened for deletion as ended, and between its listing and its probe the chain can roll.
    first: Option<File>,
    /// The files of this log after the first one, oldest first, the one being written last. Only these are deleted, never
    /// a file of an earlier start of the same instance.
    later: VecDeque<PathBuf>,
}

/// A rotation unit writes exactly one complete line per OS write. Files are
/// created exclusively and never overwritten. A log begins above the highest
/// index that its chain has in the folder, so a later start of an instance in
/// the run writes after the files of the earlier ones, and the order of the
/// indexes is that of time. A name that is taken all the same belongs to a log
/// of the same name that writes at the same time, so the next free index is
/// used. The caller keeps the names of different logs apart: the guardian
/// refuses a child with its own name.
///
/// Other programs may read the files but not write, rename or delete them while they are open. A log keeps its first file
/// and its last [`LAST_FILES_KEPT`] and deletes the others of its own as it rolls; a file that another program holds then
/// stays for the guardian's sweep.
pub struct TextLog {
    folder: PathBuf,
    /// The instance, run and kind of the files. Its index is unused: [`open`] is given the index of each file.
    name: LogFile,
    limit: u64,
    state: Mutex<State>,
}

fn component(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn invalid(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, detail)
}
/// The index above the highest one that the chain of `name` has in the folder, or 0 for a chain that has no file yet. Every
/// entry counts whose name is that of a file of the chain, whatever it is.
fn first_index(folder: &Path, name: &LogFile) -> io::Result<u64> {
    let mut first = 0;
    for entry in fs::read_dir(folder)? {
        let Some(file) = entry?.file_name().to_str().and_then(LogFile::parse) else {
            continue;
        };
        // Windows takes a name in any case of its ASCII letters as the same.
        let same = file.instance.eq_ignore_ascii_case(&name.instance)
            && file.run8 == name.run8
            && file.text == name.text;
        if same {
            first = first.max(file.index.checked_add(1).ok_or_else(no_index)?);
        }
    }
    Ok(first)
}
fn no_index() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no index is left above the highest one of the chain",
    )
}
/// How many names that Windows refuses with OS error 5 a log passes over before it gives up. A name whose deletion is
/// pending gives that error, but so does a folder that refuses to create any file, where each further name would be one
/// more call under the lock of the log, at every line. A chain and one: more deletions of another log of the same name
/// are not expected to be pending at once.
const REFUSED_NAMES_PASSED: u32 = LAST_FILES_KEPT as u32 + 1;
/// Creates the file with the first free index from this one on.
fn open(folder: &Path, name: &LogFile, mut index: u64) -> io::Result<State> {
    let last = index.saturating_add(NAMES_TRIED - 1);
    let mut refused = 0;
    loop {
        let path = folder.join(
            LogFile {
                index,
                ..name.clone()
            }
            .name(),
        );
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        // Readers only: no other program can delete the file, or open it for deletion, while it is written.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(
            &mut options,
            windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ,
        );
        match options.open(&path) {
            Ok(file) => {
                return Ok(State {
                    file,
                    index,
                    bytes: 0,
                    path,
                    first: None,
                    later: VecDeque::new(),
                });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && index < last => {
                index += 1;
            }
            // A name that another log of the instance is deleting stays until the last handle of that file is closed, and
            // Windows refuses to create it until then with OS error 5, access denied: it is taken as well, a few times.
            Err(error)
                if error.raw_os_error() == Some(5)
                    && refused < REFUSED_NAMES_PASSED
                    && index < last =>
            {
                refused += 1;
                index += 1;
            }
            Err(error) => return Err(error),
        }
    }
}
impl TextLog {
    /// Plain-text child output, using the candidate stdio naming scheme.
    pub fn new(folder: &Path, name: &str, run: &str, limit: u64) -> io::Result<Self> {
        Self::create(folder, name, run, limit, true)
    }
    /// The JSON log of a process that hands over finished lines, under the name that it would give its own file.
    pub fn events(folder: &Path, name: &str, run: &str, limit: u64) -> io::Result<Self> {
        Self::create(folder, name, run, limit, false)
    }
    fn create(folder: &Path, name: &str, run: &str, limit: u64, stdio: bool) -> io::Result<Self> {
        if !component(name)
            || run.len() != 32
            || !run
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || limit == 0
        {
            return Err(invalid("invalid log name, run id or rotation limit"));
        }
        let name = LogFile {
            instance: name.into(),
            run8: run[..8].into(),
            text: stdio,
            index: 0,
        };
        let state = Mutex::new(open(folder, &name, first_index(folder, &name)?)?);
        Ok(Self {
            folder: folder.into(),
            name,
            limit,
            state,
        })
    }
    /// The argument excludes the final newline. Embedded newlines are refused.
    pub fn write_line(&self, line: &str) -> io::Result<()> {
        self.write_generated(|| Ok(line.to_owned()))
    }
    fn write_generated(&self, make_line: impl FnOnce() -> io::Result<String>) -> io::Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| io::Error::other("log lock poisoned"))?;
        let line = make_line()?;
        if line.contains('\n') || line.contains('\r') {
            return Err(invalid("a log call must contain one line"));
        }
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        if state.bytes > 0 && state.bytes.saturating_add(bytes.len() as u64) > self.limit {
            let index = state.index.checked_add(1).ok_or_else(no_index)?;
            let next = open(&self.folder, &self.name, index)?;
            state.roll(next);
        }
        // File is not buffered. A successful call hands the whole line to the OS;
        // a short write is an error rather than a second write of a partial line.
        let written = state.file.write(&bytes)?;
        state.bytes += written as u64;
        if written != bytes.len() {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "short log write"));
        }
        Ok(())
    }
    pub fn current_path(&self) -> io::Result<PathBuf> {
        Ok(self
            .state
            .lock()
            .map_err(|_| io::Error::other("log lock poisoned"))?
            .path
            .clone())
    }
}
impl State {
    /// Goes on in `next`, which is already open, so that the chain is never without an open file, and deletes the file of
    /// this log that the chain no longer keeps.
    fn roll(&mut self, next: State) {
        let previous = std::mem::replace(&mut self.file, next.file);
        if self.first.is_none() {
            self.first = Some(previous);
        } else {
            drop(previous);
        }
        self.index = next.index;
        self.bytes = 0;
        self.path = next.path;
        self.later.push_back(self.path.clone());
        while self.later.len() > LAST_FILES_KEPT {
            if let Some(old) = self.later.pop_front() {
                // A file that another program holds stays; the guardian's sweep deletes it with its run.
                let _ = fs::remove_file(old);
            }
        }
    }
}

/// What makes a line an event. Every other field is skipped unread, so that it may hold what a script writes, such as
/// half of a surrogate pair, and be nested at any depth.
#[derive(Deserialize)]
#[expect(dead_code, reason = "only that they are texts matters")]
struct Event<'a> {
    #[serde(borrow)]
    t: Cow<'a, str>,
    #[serde(borrow)]
    lvl: Cow<'a, str>,
    #[serde(borrow)]
    evt: Cow<'a, str>,
}

/// Whether a text is one line of a JSON log: an object with a time, a level and an event.
pub fn is_event(line: &str) -> bool {
    // The struct alone would also take an array of three texts.
    line.trim_start().starts_with('{')
        && !line.contains(['\r', '\n'])
        && serde_json::from_str::<Event>(line).is_ok()
}

/// The most bytes that a line of a JSON log may have, without its line end: the contract's `logLineMaxBytes`. Above it
/// [`Logger`] cuts the line's fields. The log of the Electron shell and the guardian's reading of a child's stdout take
/// the same constant.
pub use utai_protocol::constants::LOG_LINE_MAX_BYTES;

/// In a line that is too long, each member of `f` whose JSON form has more bytes than this becomes `{"cutBytes": n}`.
const MEMBER_CUT_BYTES: usize = 4 * 1024;

pub struct Logger {
    output: TextLog,
    role: String,
    run: String,
    /// The lines that could not be written since the last one that was.
    lost: AtomicU64,
    /// [`Logger::log_or_report`] has reported a failure on stderr.
    reported: AtomicBool,
}
#[derive(Clone, Copy, Serialize)]
struct Line<'a> {
    t: &'a str,
    lvl: Level,
    role: &'a str,
    pid: u32,
    tid: u32,
    run: &'a str,
    evt: &'a str,
    msg: &'a str,
    f: &'a Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<&'a str>,
    #[serde(skip_serializing_if = "is_zero")]
    lost: u64,
}
fn is_zero(count: &u64) -> bool {
    *count == 0
}
impl Line<'_> {
    /// The line as it is written: whole if it fits, else with the long members of `f` cut, else with all of `f` cut.
    fn bounded(&self) -> io::Result<String> {
        let fits = |text: &String| text.len() as u64 <= LOG_LINE_MAX_BYTES;
        let text = serde_json::to_string(self)?;
        if fits(&text) {
            return Ok(text);
        }
        let mut f = self.f.clone();
        for value in f.values_mut() {
            let bytes = serde_json::to_vec(value)?.len();
            if bytes > MEMBER_CUT_BYTES {
                *value = json!({ "cutBytes": bytes });
            }
        }
        let text = serde_json::to_string(&Line { f: &f, ..*self })?;
        if fits(&text) {
            return Ok(text);
        }
        let bytes = serde_json::to_vec(self.f)?.len();
        let f = Map::from_iter([("cutBytes".to_owned(), Value::from(bytes))]);
        let text = serde_json::to_string(&Line { f: &f, ..*self })?;
        if fits(&text) {
            return Ok(text);
        }
        Err(invalid("a log line is too long even without its fields"))
    }
}
impl Logger {
    pub fn new(folder: &Path, name: &str, role: &str, run: &str) -> io::Result<Self> {
        Self::with_limit(folder, name, role, run, LOG_ROTATION_BYTES)
    }
    pub fn with_limit(
        folder: &Path,
        name: &str,
        role: &str,
        run: &str,
        limit: u64,
    ) -> io::Result<Self> {
        if !role.is_ascii() {
            return Err(invalid("log role must be ASCII"));
        }
        Ok(Self {
            output: TextLog::create(folder, name, run, limit, false)?,
            role: role.into(),
            run: run.into(),
            lost: AtomicU64::new(0),
            reported: AtomicBool::new(false),
        })
    }
    /// Writes one line of at most [`LOG_LINE_MAX_BYTES`]. A line that cannot be written is counted, and the next line
    /// that is written says how many in `lost`.
    pub fn log(
        &self,
        lvl: Level,
        evt: &str,
        msg: &str,
        f: Map<String, Value>,
        code: Option<&str>,
    ) -> io::Result<()> {
        let written = self.write(lvl, evt, msg, &f, code);
        if written.is_err() {
            self.lost.fetch_add(1, Ordering::AcqRel);
        }
        written
    }
    /// [`Logger::log`] for a program that goes on without its log. The first failure is reported once on stderr, which
    /// the guardian keeps; every failed line is counted in `lost` of the next line that is written.
    pub fn log_or_report(
        &self,
        lvl: Level,
        evt: &str,
        msg: &str,
        f: Map<String, Value>,
        code: Option<&str>,
    ) {
        if let Err(error) = self.log(lvl, evt, msg, f, code)
            && !self.reported.swap(true, Ordering::AcqRel)
        {
            let _ = writeln!(
                io::stderr(),
                "The {} log write failed (os error {}).",
                self.role,
                error.raw_os_error().unwrap_or(0)
            );
        }
    }
    fn write(
        &self,
        lvl: Level,
        evt: &str,
        msg: &str,
        f: &Map<String, Value>,
        code: Option<&str>,
    ) -> io::Result<()> {
        if !evt.is_ascii()
            || !msg.is_ascii()
            || code.is_some_and(|c| !c.is_ascii())
            || !f.keys().all(|key| key.is_ascii())
        {
            return Err(invalid("log text and field names must be ASCII"));
        }
        let mut told = 0;
        let written = self.output.write_generated(|| {
            // Taken under the lock of the file, so that no other line tells the same failures.
            told = self.lost.swap(0, Ordering::AcqRel);
            Line {
                t: &timestamp()?,
                lvl,
                role: &self.role,
                pid: std::process::id(),
                tid: thread_id(),
                run: &self.run,
                evt,
                msg,
                f,
                code,
                lost: told,
            }
            .bounded()
        });
        if written.is_err() {
            // The line that told them was not written; a later one tells them.
            self.lost.fetch_add(told, Ordering::AcqRel);
        }
        written
    }
    pub fn current_path(&self) -> io::Result<PathBuf> {
        self.output.current_path()
    }
}

#[cfg(windows)]
fn thread_id() -> u32 {
    // SAFETY: No arguments; returns the calling OS thread's id.
    unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
}

/// The length of a [`timestamp`], such as `2026-12-21T13:20:09.128+09:00`.
pub const TIMESTAMP_BYTES: usize = 29;

/// Whether a text has the form of a [`timestamp`].
pub fn is_timestamp(text: &str) -> bool {
    text.len() == TIMESTAMP_BYTES
        && text.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 | 26 => byte == b':',
            19 => byte == b'.',
            23 => byte == b'+' || byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// A line of captured text without the time at which the guardian read it, such as `out text` of
/// `2026-12-21T13:20:09.128+09:00 out text`. A line without a time stays as it is.
pub fn without_time(line: &str) -> &str {
    match line.split_at_checked(TIMESTAMP_BYTES) {
        Some((time, rest)) if is_timestamp(time) => rest.strip_prefix(' ').unwrap_or(line),
        _ => line,
    }
}

/// A text without the texts of the operating system, which are in the language of Windows: no log and no record gets
/// them. `windows::core::Error` and `std::io::Error` print such a text as a field `message` right behind the error
/// number, `code: HRESULT(0x80070005), message: "..."` and `Os { code: 5, kind: PermissionDenied, message: "..." }`, at
/// whatever depth they lie in another error, as in the message of `unwrap()`. Only these fields go; the number, the kind
/// and the names of the types stay, and so does a field `message` anywhere else, such as the English sentence of an
/// `std::io::Error` that the standard library makes itself.
pub fn without_system_text(text: &str) -> String {
    const FIELD: &str = ", message: \"";
    let (mut kept, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(FIELD) {
        let quoted = &rest[at + FIELD.len()..];
        if !behind_error_number(&rest[..at]) {
            kept.push_str(&rest[..at + FIELD.len()]);
            rest = quoted;
            continue;
        }
        kept.push_str(&rest[..at]);
        let mut escaped = false;
        let end = quoted.find(|c| {
            let closes = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            closes
        });
        rest = end.map_or("", |end| &quoted[end + 1..]);
    }
    kept + rest
}

/// Whether a text ends with the number of an error of the operating system, as `Os { code: -5, kind: Other` or
/// `code: HRESULT(0x80070005)`.
fn behind_error_number(text: &str) -> bool {
    /// The text without the characters at its end that `take` accepts, if there is at least one.
    fn strip(text: &str, take: fn(char) -> bool) -> Option<&str> {
        let rest = text.trim_end_matches(take);
        (rest.len() < text.len()).then_some(rest)
    }
    let os = || {
        let rest = strip(text, |c| c.is_ascii_alphanumeric())?.strip_suffix(", kind: ")?;
        let rest = strip(rest, |c| c.is_ascii_digit())?;
        let rest = rest.strip_suffix('-').unwrap_or(rest);
        rest.strip_suffix("Os { code: ")
    };
    let hresult = || {
        let rest = strip(text.strip_suffix(')')?, |c| c.is_ascii_hexdigit())?;
        rest.strip_suffix("code: HRESULT(0x")
    };
    os().is_some() || hresult().is_some()
}

/// Candidate RFC 3339 representation, with the offset at the captured instant.
#[cfg(windows)]
pub fn timestamp() -> io::Result<String> {
    use windows_sys::Win32::{
        Foundation::FILETIME, System::SystemInformation::GetSystemTimePreciseAsFileTime,
    };
    let mut precise = FILETIME::default();
    // SAFETY: The output points to a live FILETIME.
    unsafe {
        GetSystemTimePreciseAsFileTime(&mut precise);
    }
    local_text(&precise)
}

/// A time in the form of a [`timestamp`], such as that of a file.
#[cfg(windows)]
pub fn timestamp_of(time: std::time::SystemTime) -> io::Result<String> {
    use windows_sys::Win32::Foundation::FILETIME;
    /// Units of 100 ns from 1601 to 1970.
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
    let ticks = match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => u64::try_from(after.as_nanos() / 100)
            .ok()
            .and_then(|ticks| UNIX_EPOCH_TICKS.checked_add(ticks)),
        Err(before) => u64::try_from(before.duration().as_nanos() / 100)
            .ok()
            .and_then(|ticks| UNIX_EPOCH_TICKS.checked_sub(ticks)),
    }
    .ok_or_else(|| invalid("a time outside the range of Windows"))?;
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    local_text(&file)
}

/// The local time of a time of Windows, with its offset at that instant.
#[cfg(windows)]
fn local_text(time: &windows_sys::Win32::Foundation::FILETIME) -> io::Result<String> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx,
        },
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: Both the given FILETIME and the UTC output are live.
    if unsafe { FileTimeToSystemTime(time, &mut utc) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Null selects current dynamic timezone rules; UTC and output are live.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let (mut utc_file, mut local_file) = (FILETIME::default(), FILETIME::default());
    // SAFETY: The UTC structure came from Windows and the output is live.
    if unsafe { SystemTimeToFileTime(&utc, &mut utc_file) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Encoding the local civil components as UTC gives the offset delta.
    if unsafe { SystemTimeToFileTime(&local, &mut local_file) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let ticks =
        |t: FILETIME| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as i64;
    Ok(format_timestamp(&local, ticks(utc_file), ticks(local_file)))
}
fn format_timestamp(
    local: &windows_sys::Win32::Foundation::SYSTEMTIME,
    utc_ticks: i64,
    local_ticks: i64,
) -> String {
    let offset = (local_ticks - utc_ticks) / 600_000_000;
    let sign = if offset < 0 { '-' } else { '+' };
    let offset = offset.abs();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{sign}{:02}:{:02}",
        local.wYear,
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
        local.wSecond,
        local.wMilliseconds,
        offset / 60,
        offset % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timestamp_offsets_include_negative_and_half_hours() {
        let local = windows_sys::Win32::Foundation::SYSTEMTIME {
            wYear: 2026,
            wMonth: 1,
            wDay: 31,
            wHour: 20,
            wMinute: 5,
            wSecond: 1,
            wMilliseconds: 123,
            ..Default::default()
        };
        for (minutes, suffix) in [
            (-480i64, "-08:00"),
            (-210, "-03:30"),
            (330, "+05:30"),
            (0, "+00:00"),
        ] {
            assert_eq!(
                format_timestamp(&local, 600_000_000 * 1000, 600_000_000 * (1000 + minutes)),
                format!("2026-01-31T20:05:01.123{suffix}")
            );
        }
    }
    #[test]
    fn an_event_is_an_object_with_a_time_a_level_and_an_event() {
        let whole =
            r#"{"t":"2026-01-31T20:05:01.123+09:00","lvl":"info","evt":"a.b","f":{"x":[1]}}"#;
        assert!(is_event(whole));
        let deep = format!("{}{}", "[".repeat(300), "]".repeat(300));
        for odd in [
            r#"{"t":"now","lvl":"info","evt":"a.b","msg":"cut \ud83d"}"#.to_string(),
            r#"{"t":"now","lvl":"info","evt":"a.b","f":{"name":"\udc00x"}}"#.to_string(),
            format!(r#"{{"t":"now","lvl":"info","evt":"a.b","f":{deep}}}"#),
        ] {
            assert!(is_event(&odd), "{odd}");
        }
        for other in [
            "",
            "text",
            r#"["t","info","a.b"]"#,
            r#"{"lvl":"info","evt":"a.b"}"#,
            r#"{"t":"now","evt":"a.b"}"#,
            r#"{"t":"now","lvl":"info"}"#,
            r#"{"t":1,"lvl":"info","evt":"a.b"}"#,
            r#"{"t":"now","lvl":"info","evt":"a.b""#,
            r#"{"t":"now","lvl":"info","evt":"a.b"} more"#,
            "{\"t\":\"now\",\r\"lvl\":\"info\",\"evt\":\"a.b\"}",
        ] {
            assert!(!is_event(other), "{other:?}");
        }
    }
    #[test]
    fn json_lines_extension_is_stable() {
        assert_eq!(JSON_EXTENSION, "jsonl");
    }
    #[test]
    fn the_systems_text_is_left_out_and_its_number_stays() {
        let error = io::Error::from_raw_os_error(5);
        let unwrapped = format!("called `Result::unwrap()` on an `Err` value: {error:?}");
        assert!(unwrapped.contains("message: \""), "{unwrapped}");
        assert_eq!(
            without_system_text(&unwrapped),
            "called `Result::unwrap()` on an `Err` value: Os { code: 5, kind: PermissionDenied }"
        );
        // Quotes and backslashes inside the text, two texts, a negative number, and one that is cut off.
        let nested = "Err((Error { code: HRESULT(0x80070005), message: \"a \\\"b\\\\\" }, \
                      Os { code: -2, kind: Other, message: \"c\" }))";
        assert_eq!(
            without_system_text(nested),
            "Err((Error { code: HRESULT(0x80070005) }, Os { code: -2, kind: Other }))"
        );
        assert_eq!(
            without_system_text("Os { code: 2, kind: NotFound, message: \"abc"),
            "Os { code: 2, kind: NotFound"
        );
        assert_eq!(without_system_text("no system text"), "no system text");
    }
    #[test]
    fn a_message_that_is_no_text_of_the_system_stays() {
        use std::io::Read;
        let error = (&b""[..]).read_exact(&mut [0; 1]).unwrap_err();
        let unwrapped = format!("called `Result::unwrap()` on an `Err` value: {error:?}");
        assert!(unwrapped.contains("message: \""), "{unwrapped}");
        assert_eq!(without_system_text(&unwrapped), unwrapped);
        // A field of another type behind a number, then a text of the system.
        for kept in [
            "Item { code: 2, message: \"x\" }",
            "Os { code: , kind: Other, message: \"x\" }",
            "Os { code: 2, kind: , message: \"x\" }",
            "Error { code: HRESULT(0x), message: \"x\" }",
            "Error { code: 0x80070005, message: \"x\" }",
        ] {
            assert_eq!(without_system_text(kept), kept);
        }
        assert_eq!(
            without_system_text(
                "A { b: 1, message: \"a\" }, Os { code: 2, kind: NotFound, message: \"b\" }"
            ),
            "A { b: 1, message: \"a\" }, Os { code: 2, kind: NotFound }"
        );
    }
    #[test]
    fn the_time_of_a_file_has_the_form_of_a_timestamp() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};
        let day = UNIX_EPOCH + Duration::from_secs(2 * 24 * 60 * 60);
        let text = timestamp_of(day).unwrap();
        assert!(is_timestamp(&text), "{text}");
        // 3 January 1970 in UTC is the 2nd, 3rd or 4th in every time zone.
        assert!(text.starts_with("1970-01-0"), "{text}");
        // The same second and offset as a timestamp taken next to it.
        let before = timestamp().unwrap();
        let now = timestamp_of(SystemTime::now()).unwrap();
        let after = timestamp().unwrap();
        assert!(is_timestamp(&now), "{now}");
        let second = |text: &str| (text[..19].to_owned(), text[23..].to_owned());
        assert!(
            second(&now) == second(&before) || second(&now) == second(&after),
            "{before} {now} {after}"
        );
    }
    #[test]
    fn a_captured_line_loses_only_a_whole_time() {
        let now = timestamp().unwrap();
        assert!(is_timestamp(&now), "{now}");
        for (line, rest) in [
            (format!("{now} out text"), "out text"),
            (format!("{now} err "), "err "),
            ("2026-01-31T20:05:01.123-03:30 out x".into(), "out x"),
        ] {
            assert_eq!(without_time(&line), rest, "{line}");
        }
        // No time, not a time, or no space after it.
        for line in [
            "out text".to_owned(),
            String::new(),
            "2026-01-31T20:05:01.123+0900 out x".into(),
            "2026-01-31 20:05:01.123+09:00 out x".into(),
            format!("{now}out"),
            format!("{now}\u{e9}"),
            "\u{e9}".repeat(20),
        ] {
            assert_eq!(without_time(&line), line);
        }
    }
}
