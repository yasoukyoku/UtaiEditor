// SPDX-License-Identifier: GPL-3.0-or-later
//! Unbuffered, thread-safe rolling logs. Retention belongs to the caller.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    borrow::Cow,
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use utai_protocol::constants::LOG_ROTATION_BYTES;

pub const JSON_EXTENSION: &str = "jsonl";

/// How many names a log tries for its next file before it reports that the name is taken.
pub const NAMES_TRIED: u64 = 1000;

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
}

/// A rotation unit writes exactly one complete line per OS write. Files are
/// created exclusively and never overwritten. A taken name belongs to another
/// start of the same instance in this run, so the next free index is used. The
/// caller keeps the names of different logs apart: the guardian refuses a child
/// with its own name.
pub struct TextLog {
    folder: PathBuf,
    stem: String,
    extension: &'static str,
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
/// Creates the file with the first free index from this one on.
fn open(folder: &Path, stem: &str, extension: &str, mut index: u64) -> io::Result<State> {
    let last = index + (NAMES_TRIED - 1);
    loop {
        let path = folder.join(format!("{stem}.{index}.{extension}"));
        let created = OpenOptions::new().write(true).create_new(true).open(&path);
        match created {
            Ok(file) => {
                return Ok(State {
                    file,
                    index,
                    bytes: 0,
                    path,
                });
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && index < last => {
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
        let stem = format!("{name}.{}{}", &run[..8], if stdio { ".stdio" } else { "" });
        let extension = if stdio { "log" } else { JSON_EXTENSION };
        let state = Mutex::new(open(folder, &stem, extension, 0)?);
        Ok(Self {
            folder: folder.into(),
            stem,
            extension,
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
            *state = open(&self.folder, &self.stem, self.extension, state.index + 1)?;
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

pub struct Logger {
    output: TextLog,
    role: String,
    run: String,
}
#[derive(Serialize)]
struct Line<'a> {
    t: String,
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
        })
    }
    pub fn log(
        &self,
        lvl: Level,
        evt: &str,
        msg: &str,
        f: Map<String, Value>,
        code: Option<&str>,
    ) -> io::Result<()> {
        if !evt.is_ascii()
            || !msg.is_ascii()
            || code.is_some_and(|c| !c.is_ascii())
            || !f.keys().all(|key| key.is_ascii())
        {
            return Err(invalid("log text and field names must be ASCII"));
        }
        self.output.write_generated(|| {
            let line = Line {
                t: timestamp()?,
                lvl,
                role: &self.role,
                pid: std::process::id(),
                tid: thread_id(),
                run: &self.run,
                evt,
                msg,
                f: &f,
                code,
            };
            Ok(serde_json::to_string(&line)?)
        })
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

/// Candidate RFC 3339 representation, with the offset at the captured instant.
#[cfg(windows)]
pub fn timestamp() -> io::Result<String> {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::{
            SystemInformation::GetSystemTimePreciseAsFileTime,
            Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx},
        },
    };
    let mut precise = FILETIME::default();
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: The output points to a live FILETIME.
    unsafe {
        GetSystemTimePreciseAsFileTime(&mut precise);
    }
    // SAFETY: Both the captured FILETIME and the UTC output are live.
    if unsafe { FileTimeToSystemTime(&precise, &mut utc) } == 0 {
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
}
