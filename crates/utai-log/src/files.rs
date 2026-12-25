// SPDX-License-Identifier: GPL-3.0-or-later
//! The names of log files, the deletion of the runs that the limits no longer keep, and the reading of the files for a
//! page (docs/dev/logs.md).
//!
//! Only regular files in the folder itself whose whole name is that of a log are touched. No link is followed or
//! deleted, nothing is deleted recursively, and every other name stays.
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use utai_protocol::{
    constants::{LOG_LINE_MAX_BYTES, LOG_READ_MAX_BYTES},
    types::{LogKind, LogRead, LogReadResult, LogSource, LogSources},
};
use utai_storage::Failure;

/// One file of a log folder, as its name says it. The only place that builds or reads these names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFile {
    /// The instance of the plan, or the name of the program's own log.
    pub instance: String,
    /// The first 8 digits of the run id.
    pub run8: String,
    /// Captured text, `<instance>.<run8>.stdio.<n>.log`; else events, `<instance>.<run8>.<n>.jsonl`.
    pub text: bool,
    pub index: u64,
}

impl LogFile {
    /// The file of a log whose whole name this is. Any other name gives `None`: another extension or case, an index with
    /// a leading zero, and a name that Windows reads as a device (ADR-0014 item 14), such as `NUL.01234567.0.jsonl`.
    pub fn parse(name: &str) -> Option<Self> {
        let (rest, text) = match name.strip_suffix(".log") {
            Some(rest) => (rest, true),
            None => (
                name.strip_suffix(&format!(".{}", crate::JSON_EXTENSION))?,
                false,
            ),
        };
        let mut parts = rest.split('.');
        let instance = parts.next()?;
        let run8 = parts.next()?;
        if text && parts.next()? != "stdio" {
            return None;
        }
        let index = parts.next()?.parse().ok()?;
        if parts.next().is_some()
            || !crate::component(instance)
            || run8.len() != 8
            || !run8
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return None;
        }
        let file = Self {
            instance: instance.into(),
            run8: run8.into(),
            text,
            index,
        };
        // The name that the log itself would give: no sign, no leading zero.
        (file.name() == name && utai_storage::check_name(name).is_ok()).then_some(file)
    }

    pub fn name(&self) -> String {
        let Self {
            instance,
            run8,
            index,
            ..
        } = self;
        if self.text {
            format!("{instance}.{run8}.stdio.{index}.log")
        } else {
            format!("{instance}.{run8}.{index}.{}", crate::JSON_EXTENSION)
        }
    }
}

/// What the guardian keeps of the runs that have ended.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// A run whose newest file is older goes.
    pub age: Duration,
    /// What the kept runs may take together, without the newest run that has ended and the runs that are still going.
    pub bytes: u64,
}

impl Limits {
    /// Those of the guardian: 30 days and 256 MiB. Decided by the project, not measured; the owner may change them.
    pub const RUNS: Self = Self {
        age: Duration::from_secs(30 * 24 * 60 * 60),
        bytes: 256 * 1024 * 1024,
    };
}

/// What a sweep did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub deleted_runs: u64,
    pub deleted_files: u64,
    pub deleted_bytes: u64,
    /// All runs that stay: those that are still going, the newest that have ended, and those within the limits.
    pub kept_runs: u64,
    pub kept_bytes: u64,
    /// Runs that stay because a program holds one of their files and does not share its deletion: a log that is still
    /// written, or a viewer that holds an old file. Windows tells the two apart by nothing.
    pub in_use: u64,
    /// Files that could not be looked at or deleted for another reason, with the OS error. A run whose look failed stays
    /// whole; a deletion that failed leaves the file. A file that was already gone is no failure.
    pub skipped: Vec<(String, i32)>,
    /// The folder is a link or a junction, so nothing in it was looked at or deleted.
    pub folder_is_link: bool,
}

/// A file of a run, as the listing gave it.
struct Found {
    path: PathBuf,
    name: String,
    bytes: u64,
}

#[derive(Default)]
struct Run {
    files: Vec<Found>,
    bytes: u64,
    /// The last-write time of its newest file. After a power loss no handle was closed, and it can be as old as the last
    /// flush of the file. The time of creation would not help: it is never the later one in a file that is written in
    /// place, and a copy of the app root sets it to the time of the copy.
    newest: Option<SystemTime>,
}

/// What a look at the files of a run found.
enum Look {
    Ended,
    InUse,
    Failed(String, i32),
}

impl Run {
    /// Whether a program holds one of the files. Every log holds its first file and the one that it writes without
    /// sharing their deletion, so a run that is still going always has such a file, also if its chain rolled since the
    /// listing.
    fn look(&self) -> Look {
        for file in &self.files {
            match open_for_deletion(&file.path) {
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) if error.raw_os_error() == Some(SHARING_VIOLATION) => {
                    return Look::InUse;
                }
                Err(error) => {
                    return Look::Failed(file.name.clone(), error.raw_os_error().unwrap_or(0));
                }
            }
        }
        Look::Ended
    }
}

const SHARING_VIOLATION: i32 = 32;

fn open_for_deletion(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        options
            .access_mode(DELETE)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            // A link that took the place of a file since the listing is looked at, not what it leads to.
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path)
}

/// A regular file by what the listing says of the entry itself. `is_file` refuses a folder and every reparse point that
/// stands for another name (`IsReparseTagNameSurrogate`), that is a link or a junction, and lets the others through, such
/// as the placeholder of a file that a cloud service syncs (not tried with one). The look of the sweep opens such a file
/// itself with `FILE_FLAG_OPEN_REPARSE_POINT` and reads nothing of it.
fn is_plain_file(metadata: &fs::Metadata) -> bool {
    metadata.is_file()
}

/// The last-write time, as the listing gives it (see [`Run::newest`]).
fn file_time(metadata: &fs::Metadata) -> Option<SystemTime> {
    metadata.modified().ok()
}

/// The log files of a folder: each regular file in the folder itself whose whole name [`LogFile`] accepts, with what the
/// listing says of the entry, not of what a link leads to. The only walk of a log folder.
fn entries(folder: &Path) -> io::Result<Vec<(LogFile, fs::Metadata, PathBuf)>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let Some(file) = entry.file_name().to_str().and_then(LogFile::parse) else {
            continue;
        };
        let metadata = entry.metadata()?;
        if is_plain_file(&metadata) {
            found.push((file, metadata, entry.path()));
        }
    }
    Ok(found)
}

/// The runs of a folder by the names of their files.
fn list(folder: &Path) -> io::Result<BTreeMap<String, Run>> {
    let mut runs = BTreeMap::<String, Run>::new();
    for (file, metadata, path) in entries(folder)? {
        let name = file.name();
        let run = runs.entry(file.run8).or_default();
        run.bytes += metadata.len();
        run.newest = run.newest.max(file_time(&metadata));
        run.files.push(Found {
            path,
            name,
            bytes: metadata.len(),
        });
    }
    Ok(runs)
}

/// Deletes the runs that the limits no longer keep. The unit is a run, never a file, so that a run that stays is whole.
/// The walk takes the runs at or before `now` from the newest on, then those ahead of `now` from the nearest on. A run
/// that is still going stays and does not count. The newest run that has ended stays, however old and large it is, and
/// does not count either; if its time lies ahead of `now`, the newest run that has ended at or before `now` stays in the
/// same way. Any other run stays while its newest file is at most `limits.age` old and all runs that count fit into
/// `limits.bytes`; a time ahead of `now` counts as no age. A run that does not fit goes, and the walk goes on.
///
/// A folder that is a link or a junction is left alone, as the crash folder is: `folder_is_link`, and nothing deleted.
///
/// Caller: the guardian, once at its start, before it starts any child. An error is that of the listing; then nothing
/// was deleted.
pub fn sweep(folder: &Path, limits: &Limits, now: SystemTime) -> io::Result<Swept> {
    sweep_with(folder, limits, now, || {})
}

/// [`sweep`], with `between` called after the listing and before the first look at a run.
fn sweep_with(
    folder: &Path,
    limits: &Limits,
    now: SystemTime,
    between: impl FnOnce(),
) -> io::Result<Swept> {
    // The files are then somewhere else, which the limits of this folder were not made for.
    if fs::symlink_metadata(folder).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Ok(Swept {
            folder_is_link: true,
            ..Swept::default()
        });
    }
    let runs = list(folder)?;
    between();
    let mut runs: Vec<_> = runs.into_iter().collect();
    // At or before now from the newest on, then ahead of now from the nearest on; a run without a time is the oldest. A
    // run that lies far ahead, as the clock was wrong when it was written, does not take the size first.
    let class = |run: &Run| match run.newest {
        Some(time) if time <= now => 0,
        Some(_) => 1,
        None => 2,
    };
    runs.sort_by(|(a, run_a), (b, run_b)| {
        let by_time = if class(run_a) == 0 {
            run_b.newest.cmp(&run_a.newest)
        } else {
            run_a.newest.cmp(&run_b.newest)
        };
        (class(run_a).cmp(&class(run_b)))
            .then(by_time)
            .then(b.cmp(a))
    });
    let looked: Vec<_> = runs
        .into_iter()
        .map(|(_, run)| {
            let look = run.look();
            (run, look)
        })
        .collect();
    // The newest run that has ended always stays. A time ahead of the clock says nothing about which run came last, since
    // the clock was wrong then or is now, so the newest run that has ended at or before now stays as well.
    let ended = |look: &Look| matches!(look, Look::Ended);
    let last_by_time = (looked.iter().enumerate())
        .filter(|(_, (_, look))| ended(look))
        .max_by(|(a, (run_a, _)), (b, (run_b, _))| run_a.newest.cmp(&run_b.newest).then(b.cmp(a)))
        .map(|(place, _)| place);
    let last_by_now = (looked.iter())
        .position(|(run, look)| ended(look) && run.newest.is_some_and(|time| time <= now));
    let last = |place| Some(place) == last_by_time || Some(place) == last_by_now;
    let mut swept = Swept::default();
    let mut counted = 0u64;
    for (place, (run, look)) in looked.into_iter().enumerate() {
        let keep = match look {
            Look::InUse => {
                swept.in_use += 1;
                true
            }
            Look::Failed(name, error) => {
                swept.skipped.push((name, error));
                true
            }
            Look::Ended if last(place) => true,
            Look::Ended => {
                let age = run.newest.map_or(Duration::MAX, |time| {
                    now.duration_since(time).unwrap_or_default()
                });
                let fits = age <= limits.age && counted.saturating_add(run.bytes) <= limits.bytes;
                if fits {
                    counted += run.bytes;
                }
                fits
            }
        };
        if keep {
            swept.kept_runs += 1;
            swept.kept_bytes += run.bytes;
        } else {
            delete(run, &mut swept);
        }
    }
    Ok(swept)
}

fn delete(run: Run, swept: &mut Swept) {
    let mut whole = true;
    for file in run.files {
        match fs::remove_file(&file.path) {
            Ok(()) => {
                swept.deleted_files += 1;
                swept.deleted_bytes += file.bytes;
            }
            // Another guardian was faster.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                whole = false;
                swept
                    .skipped
                    .push((file.name, error.raw_os_error().unwrap_or(0)));
            }
        }
    }
    if whole {
        swept.deleted_runs += 1;
    }
}

/// The JSON form of the entries of [`sources`] stays within this, half of a message.
const SOURCES_MAX_BYTES: usize = 512 * 1024;
/// A line whose JSON form alone has more bytes comes cut, so that an answer with it still fits a message. A line of
/// `LOG_LINE_MAX_BYTES` that JSON makes twice as long, as quotes and backslashes do, still comes whole with its two
/// quotes: every line that our writers make, whose JSON has no control character unescaped.
const LINE_JSON_MAX_BYTES: u64 = 2 * LOG_LINE_MAX_BYTES + 2;
/// What a line that is too long keeps of its start, before [`CUT`].
const CUT_BYTES: u64 = 1024;
const CUT: &str = " [cut]";
/// What a read looks at in one step.
const BLOCK: u64 = 64 * 1024;
/// In a stretch without a line end, each offset that is a multiple of this and lies more than `LOG_LINE_MAX_BYTES`
/// behind the last line end counts as a line end, so that no line is longer than this and a line. More than a line and
/// less than a multiple of a line, so that at most one such offset lies within a line of the start of any line.
const PIECE: u64 = 8 * BLOCK;
const FILE_NOT_FOUND: i32 = 2;

/// A chain as the listing gives it: the files of one instance, run and kind.
#[derive(Default)]
struct Chain {
    files: u32,
    bytes: u64,
    /// The index of the newest file and its time.
    newest: Option<(u64, Option<SystemTime>)>,
}

/// The chains of a log folder for `log.sources`: one entry for each instance, run and kind, named by its newest file.
/// The chains of `run8`, the run that is going, come first, then those of the other runs from the newest to the oldest;
/// in a run by instance, events before text. Entries go in while their JSON form stays within 512 KiB; the chains from
/// the first that does not fit on are counted in `omitted`. `bytes` and `modified` are those of the listing, which lag
/// behind for a file that is open.
///
/// Caller: core's log thread. An error is that of the listing, after the retries of [`read`].
pub fn sources(folder: &Path, run8: &str) -> Result<LogSources, ReadError> {
    let until = Instant::now() + utai_storage::PATIENCE;
    let mut chains = BTreeMap::<(String, String, bool), Chain>::new();
    for (file, metadata, _) in patiently(folder, until, || entries(folder))? {
        let chain = chains
            .entry((file.run8, file.instance, file.text))
            .or_default();
        chain.files = chain.files.saturating_add(1);
        chain.bytes += metadata.len();
        if chain.newest.is_none_or(|(index, _)| index < file.index) {
            chain.newest = Some((file.index, file_time(&metadata)));
        }
    }
    let mut runs = BTreeMap::<String, Option<SystemTime>>::new();
    for ((run, ..), chain) in &chains {
        let newest = runs.entry(run.clone()).or_default();
        *newest = (*newest).max(chain.newest.and_then(|(_, time)| time));
    }
    let mut chains: Vec<_> = chains.into_iter().collect();
    // Stable, so that a run keeps the order of the keys.
    chains.sort_by_key(|((run, ..), _)| {
        (
            run != run8,
            std::cmp::Reverse(runs[run]),
            std::cmp::Reverse(run.clone()),
        )
    });
    let mut answer = LogSources {
        folder: folder.display().to_string(),
        run: run8.into(),
        sources: Vec::new(),
        omitted: 0,
    };
    let mut bytes = 0;
    for ((run8, instance, text), chain) in chains {
        let Some((index, time)) = chain.newest else {
            continue;
        };
        let source = LogSource {
            source: LogFile {
                instance: instance.clone(),
                run8: run8.clone(),
                text,
                index,
            }
            .name(),
            instance,
            run: run8,
            kind: if text { LogKind::Text } else { LogKind::Events },
            files: chain.files,
            bytes: chain.bytes,
            modified: time.and_then(|time| crate::timestamp_of(time).ok()),
        };
        let size = serde_json::to_vec(&source).map_or(usize::MAX, |json| json.len() + 1);
        if answer.omitted == 0 && bytes + size <= SOURCES_MAX_BYTES {
            bytes += size;
            answer.sources.push(source);
        } else {
            answer.omitted += 1;
        }
    }
    Ok(answer)
}

/// Why [`read`] or [`sources`] gave no answer. A file of a log has the outcomes of every read of a file (ADR-0014
/// item 10): there, absent, or unreadable.
#[derive(Debug)]
pub enum ReadError {
    /// The source names no log file, both offsets are given, or an offset lies behind the end of the file. For a name that
    /// is refused nothing was touched.
    Request(&'static str),
    /// The folder is there and the file is not. What the listing would not call a regular file, such as a link or a folder
    /// with the name of a log, counts as no file.
    Absent(PathBuf),
    /// The folder could not be listed, or the file could not be opened or read, also after waiting up to
    /// `utai_storage::PATIENCE` for one that another program holds (ADR-0014 item 16).
    Unreadable(Failure),
}

/// Repeats a call while another program holds the file or folder, as every read of the storage layer does.
fn patiently<T>(
    path: &Path,
    until: Instant,
    call: impl FnMut() -> io::Result<T>,
) -> Result<T, ReadError> {
    let (result, waited) = utai_storage::retry(until, call);
    result.map_err(|error| {
        ReadError::Unreadable(Failure {
            path: path.into(),
            os_error: error.raw_os_error().unwrap_or(0),
            waited,
            replaced: false,
        })
    })
}

/// Whole lines of one file for `log.read` (docs/dev/protocol.md): with `fromOffset` from there on, else backwards from
/// `beforeOffset` or from the end of the file. At least one line comes if there is one, then lines while their JSON form
/// stays within `maxBytes`, of which at most `LOG_READ_MAX_BYTES` counts. A line that is longer than
/// `LOG_LINE_MAX_BYTES`, also at the end of the file, or whose JSON form alone has more than twice that and two bytes,
/// comes as its first 1,024 bytes and ` [cut]`. In a stretch without a line end, each multiple of [`PIECE`] that lies more
/// than `LOG_LINE_MAX_BYTES` behind the last line end counts as one, and the lines after it come cut as well.
///
/// The work of a read does not grow with the file: each end is found by looking at less than a piece and a line, and a
/// line after the first is read only while its length in the file fits what is left of the bytes of the answer
/// (`Taken::room`), so besides its first line a read finds the ends only of lines that fit the answer and of the line
/// that it leaves.
///
/// The folder is listed for the other files of the chain before the file is read. A log never writes a file again once it
/// has made a later one, so the lines read after a listing that found a later file are all that the file has. The listing
/// and the read are repeated while another program holds the folder or the file, until `utai_storage::PATIENCE` has
/// passed (ADR-0014 item 16).
///
/// Caller: core's log thread.
pub fn read(folder: &Path, request: &LogRead) -> Result<LogReadResult, ReadError> {
    read_with(folder, request, || {})
}

/// [`read`], with `between` called after the look for the other files of the chain and before the file is opened.
fn read_with(
    folder: &Path,
    request: &LogRead,
    between: impl FnOnce(),
) -> Result<LogReadResult, ReadError> {
    let file = LogFile::parse(&request.source)
        .ok_or(ReadError::Request("source is not the name of a log file"))?;
    if request.from_offset.is_some() && request.before_offset.is_some() {
        return Err(ReadError::Request(
            "fromOffset and beforeOffset are given together",
        ));
    }
    let until = Instant::now() + utai_storage::PATIENCE;
    let (previous, next) = patiently(folder, until, || neighbours(folder, &file))?;
    between();
    let path = folder.join(file.name());
    let lines = |reader: &mut Reader| -> io::Result<_> {
        let mut taken = Taken {
            texts: Vec::new(),
            bytes: 0,
            budget: u64::from(request.max_bytes).min(LOG_READ_MAX_BYTES),
        };
        let (start, next, eof) = match request.from_offset {
            Some(from) => reader.forward(from, &mut taken)?,
            None => reader.backward(request.before_offset.unwrap_or(reader.size), &mut taken)?,
        };
        Ok((taken.texts, start, next, eof))
    };
    let read = patiently(&path, until, || {
        let mut reader = Reader::open(&path)?;
        let behind = request.from_offset.or(request.before_offset) > Some(reader.size);
        let read = if behind {
            None
        } else {
            Some(lines(&mut reader)?)
        };
        Ok((read, reader.size))
    });
    let (Some((lines, start_offset, next_offset, eof)), size) = (match read {
        Err(ReadError::Unreadable(failure))
            if failure.os_error == FILE_NOT_FOUND && folder.is_dir() =>
        {
            return Err(ReadError::Absent(path));
        }
        read => read?,
    }) else {
        return Err(ReadError::Request(
            "the offset lies behind the end of the file",
        ));
    };
    Ok(LogReadResult {
        start_offset,
        lines,
        next_offset,
        eof,
        unfinished_bytes: if eof { size - next_offset } else { 0 },
        previous: previous
            .filter(|_| start_offset == 0)
            .map(|file| file.name()),
        next: next.filter(|_| eof).map(|file| file.name()),
    })
}

/// The next lower and the lowest higher file of the chain of `file` that the listing calls regular files.
fn neighbours(folder: &Path, file: &LogFile) -> io::Result<(Option<LogFile>, Option<LogFile>)> {
    let (mut previous, mut next) = (None::<LogFile>, None::<LogFile>);
    for (other, ..) in entries(folder)? {
        let same =
            other.instance == file.instance && other.run8 == file.run8 && other.text == file.text;
        if !same {
            continue;
        }
        if other.index < file.index && previous.as_ref().is_none_or(|p| p.index < other.index) {
            previous = Some(other);
        } else if other.index > file.index && next.as_ref().is_none_or(|n| n.index > other.index) {
            next = Some(other);
        }
    }
    Ok((previous, next))
}

/// The last events that the process `pid` wrote as `instance` in the run `run8`, in their order: at most `most`, and no
/// more than a [`read`] gives. They are those of its newest file. A file has one writer, so each line of it says whose it
/// is, and a process that was started later has files with higher indexes. Without a file of this process there are none.
///
/// Caller: the thread of core that looks at what a dead process has left of an export.
pub fn last_events(
    folder: &Path,
    instance: &str,
    run8: &str,
    pid: u32,
    most: usize,
) -> Result<Vec<String>, ReadError> {
    #[derive(serde::Deserialize)]
    struct Writer {
        pid: u32,
    }
    let is_its =
        |line: &String| serde_json::from_str::<Writer>(line).is_ok_and(|writer| writer.pid == pid);
    let until = Instant::now() + utai_storage::PATIENCE;
    let mut files = patiently(folder, until, || entries(folder))?;
    files.retain(|(file, ..)| !file.text && file.instance == instance && file.run8 == run8);
    files.sort_by_key(|(file, ..)| std::cmp::Reverse(file.index));
    for (_, _, path) in files {
        let mut taken = patiently(&path, until, || {
            let mut reader = Reader::open(&path)?;
            let mut taken = Taken {
                texts: Vec::new(),
                bytes: 0,
                budget: LOG_READ_MAX_BYTES,
            };
            reader.backward(reader.size, &mut taken)?;
            Ok(taken.texts)
        })?;
        if taken.iter().any(is_its) {
            return Ok(taken.split_off(taken.len().saturating_sub(most)));
        }
    }
    Ok(Vec::new())
}

/// The lines of an answer and the bytes of their JSON form, each with its comma.
struct Taken {
    texts: Vec<String>,
    bytes: u64,
    budget: u64,
}

impl Taken {
    /// Whether a line of `length` bytes in the file can still come: the first one always does, and the JSON form of a line
    /// has at least two bytes more than the line, also after broken UTF-8 became U+FFFD.
    fn room(&self, length: u64) -> bool {
        self.texts.is_empty() || self.bytes + length + 3 <= self.budget
    }

    fn take(&mut self, text: String) -> bool {
        let bytes = json_bytes(&text) + 1;
        if !self.texts.is_empty() && self.bytes + bytes > self.budget {
            return false;
        }
        self.bytes += bytes;
        self.texts.push(text);
        true
    }
}

/// The bytes of a text as a JSON string, as serde_json writes it.
fn json_bytes(text: &str) -> u64 {
    2 + text
        .bytes()
        .map(|byte| match byte {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0..=0x1f => 6,
            _ => 1,
        })
        .sum::<u64>()
}

/// A log file opened to be read with full sharing, so that a read never blocks the writer or a deletion. Only what the
/// file had when it was opened is read.
///
/// A line runs from the end before it to the next one. An end is a line end, after which the next line begins, or a piece
/// end: a multiple of [`PIECE`] at which a stretch without a line end has gone on for more than `LOG_LINE_MAX_BYTES`, and
/// at which the next line begins. Each end is found from either side by looking at less than `PIECE` and a line, so that
/// the walks forwards and backwards see the same lines and no line costs more.
struct Reader {
    file: fs::File,
    size: u64,
    /// The block that was read last: its offset and its bytes.
    block: (u64, Vec<u8>),
    /// The bytes read so far.
    looked: u64,
}

/// An end: a line end at `at`, or a piece end at `at`.
#[derive(Clone, Copy)]
struct End {
    at: u64,
    line_end: bool,
}

impl End {
    /// Where the next line begins.
    fn next(self) -> u64 {
        self.at + u64::from(self.line_end)
    }
}

const LINE: u64 = LOG_LINE_MAX_BYTES;

impl Reader {
    fn open(path: &Path) -> io::Result<Self> {
        let no_file = || io::Error::from_raw_os_error(FILE_NOT_FOUND);
        if !is_plain_file(&fs::symlink_metadata(path)?) {
            return Err(no_file());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            };
            options
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                // A link that took the place of the file since the look above is opened itself, and refused below.
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(path)?;
        let metadata = file.metadata()?;
        if !is_plain_file(&metadata) {
            return Err(no_file());
        }
        Ok(Self {
            file,
            size: metadata.len(),
            block: (0, Vec::new()),
            looked: 0,
        })
    }

    /// Exactly the bytes from `at` that fit `buffer`.
    fn read_at(&mut self, mut buffer: &mut [u8], mut at: u64) -> io::Result<()> {
        #[cfg(windows)]
        use std::os::windows::fs::FileExt;
        self.looked += buffer.len() as u64;
        while !buffer.is_empty() {
            match self.file.seek_read(buffer, at) {
                // Shorter than at the opening: no log does that.
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(read) => {
                    buffer = &mut buffer[read..];
                    at += read as u64;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// The block that holds `at`, which lies before the size, and its offset.
    fn block_of(&mut self, at: u64) -> io::Result<(u64, &[u8])> {
        let start = at - at % BLOCK;
        if self.block.0 != start || self.block.1.is_empty() {
            let mut bytes = vec![0; (self.size - start).min(BLOCK) as usize];
            self.read_at(&mut bytes, start)?;
            self.block = (start, bytes);
        }
        Ok((start, &self.block.1))
    }

    fn byte(&mut self, at: u64) -> io::Result<u8> {
        let (start, bytes) = self.block_of(at)?;
        Ok(bytes[(at - start) as usize])
    }

    /// The first line end in `from..to`.
    fn newline_in(&mut self, mut from: u64, to: u64) -> io::Result<Option<u64>> {
        while from < to {
            let (start, bytes) = self.block_of(from)?;
            let end = (start + bytes.len() as u64).min(to);
            let block = &bytes[(from - start) as usize..(end - start) as usize];
            if let Some(found) = block.iter().position(|b| *b == b'\n') {
                return Ok(Some(from + found as u64));
            }
            from = end;
        }
        Ok(None)
    }

    /// The last line end in `from..to`.
    fn newline_back(&mut self, from: u64, mut to: u64) -> io::Result<Option<u64>> {
        while to > from {
            let (start, bytes) = self.block_of(to - 1)?;
            let low = start.max(from);
            let block = &bytes[(low - start) as usize..(to - start) as usize];
            if let Some(found) = block.iter().rposition(|b| *b == b'\n') {
                return Ok(Some(low + found as u64));
            }
            to = low;
        }
        Ok(None)
    }

    /// Whether `at` is a piece end: a multiple of `PIECE` inside the file with no line end at it or within a line before
    /// it. `PIECE` is more than a line, so the bytes before it are in the file.
    fn piece_end(&mut self, at: u64) -> io::Result<bool> {
        Ok(at > 0
            && at < self.size
            && at.is_multiple_of(PIECE)
            && self.newline_back(at - LINE - 1, at + 1)?.is_none())
    }

    /// The first end at `from` or behind it, or `None` if the file ends before one.
    fn end_after(&mut self, from: u64) -> io::Result<Option<End>> {
        // The first multiple of `PIECE` more than a line behind `from` is a piece end unless a line end comes first.
        let far = (from + LINE + 1).next_multiple_of(PIECE);
        let newline = self.newline_in(from, (far + 1).min(self.size))?;
        // At most one multiple lies before it, and it can be a piece end only if `from` is no line start.
        let near = (from + 1).next_multiple_of(PIECE);
        if near < far && newline.is_none_or(|at| near < at) && self.piece_end(near)? {
            return Ok(Some(End {
                at: near,
                line_end: false,
            }));
        }
        Ok(match newline {
            Some(at) => Some(End { at, line_end: true }),
            None if far < self.size => Some(End {
                at: far,
                line_end: false,
            }),
            None => None,
        })
    }

    /// The last end before `before`.
    fn end_before(&mut self, before: u64) -> io::Result<Option<End>> {
        // The last multiple of `PIECE` before it is a piece end unless a line end lies at it or within a line before it.
        let piece = before.saturating_sub(1) / PIECE * PIECE;
        let from = piece.saturating_sub(LINE + 1);
        Ok(match self.newline_back(from, before)? {
            Some(at) => Some(End { at, line_end: true }),
            None if piece > 0 => Some(End {
                at: piece,
                line_end: false,
            }),
            None => None,
        })
    }

    /// Whether a whole line begins at `at`. Bytes behind the last end are one if they are damage: more than a line may
    /// have, which no writer has in flight, such as the zeros that a power loss leaves, or any behind a piece end.
    fn whole_line_at(&mut self, at: u64, behind_piece: bool) -> io::Result<bool> {
        Ok(at < self.size
            && (behind_piece || self.size - at > LINE || self.end_after(at)?.is_some()))
    }

    /// The line from `start` to its end at `end`, without the end, or its first bytes if it is too long or lies behind a
    /// piece end.
    fn line(&mut self, start: u64, end: u64, behind_piece: bool) -> io::Result<String> {
        let length = end - start;
        if length <= LINE && !behind_piece {
            let mut bytes = vec![0; length as usize];
            self.read_at(&mut bytes, start)?;
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if json_bytes(&text) <= LINE_JSON_MAX_BYTES {
                return Ok(text);
            }
        }
        let mut bytes = vec![0; length.min(CUT_BYTES) as usize];
        self.read_at(&mut bytes, start)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned() + CUT)
    }

    /// Lines from `from` on; an offset inside a line moves to the next line start. Gives the start of the first line, the
    /// offset behind the last one, and whether no whole line follows.
    fn forward(&mut self, from: u64, taken: &mut Taken) -> io::Result<(u64, u64, bool)> {
        let mut at = from;
        let mut behind_piece = false;
        if from > 0 && from < self.size && self.byte(from - 1)? != b'\n' {
            behind_piece = self.piece_end(from)?;
            if !behind_piece {
                match self.end_after(from)? {
                    Some(end) => (at, behind_piece) = (end.next(), !end.line_end),
                    None => return Ok((from, from, true)),
                }
            }
        }
        let start = at;
        loop {
            let end = self.end_after(at)?;
            // Bytes behind the last end are a line only if they are damage (see `whole_line_at`).
            if end.is_none() && (at == self.size || (!behind_piece && self.size - at <= LINE)) {
                return Ok((start, at, true));
            }
            let stop = end.map_or(self.size, |end| end.at);
            if !taken.room(stop - at) || !taken.take(self.line(at, stop, behind_piece)?) {
                return Ok((start, at, false));
            }
            (at, behind_piece) = end.map_or((self.size, false), |end| (end.next(), !end.line_end));
        }
    }

    /// The lines that end at or before `before`, the last first. Gives the start of the first line, the offset behind the
    /// last one, and whether no whole line follows.
    fn backward(&mut self, before: u64, taken: &mut Taken) -> io::Result<(u64, u64, bool)> {
        let last = if before == self.size {
            // Bytes behind the last end that are a line (see `whole_line_at`) end with the file.
            let end = self.end_before(before)?;
            let tail = end.map_or(0, End::next);
            let behind_piece = end.is_some_and(|end| !end.line_end);
            let at = self.size;
            if self.size - tail > LINE || (behind_piece && tail < self.size) {
                Some(End {
                    at,
                    line_end: false,
                })
            } else {
                end
            }
        } else if self.piece_end(before)? {
            Some(End {
                at: before,
                line_end: false,
            })
        } else {
            self.end_before(before)?
        };
        let Some(mut end) = last else {
            // No line ends before it, so the first line of the file is the next one.
            return Ok((0, 0, !self.whole_line_at(0, false)?));
        };
        let behind = end.next();
        let start = loop {
            let previous = self.end_before(end.at)?;
            let start = previous.map_or(0, End::next);
            let behind_piece = previous.is_some_and(|end| !end.line_end);
            if !taken.room(end.at - start) || !taken.take(self.line(start, end.at, behind_piece)?) {
                break end.next();
            }
            match previous {
                Some(previous) => end = previous,
                None => break 0,
            }
        };
        taken.texts.reverse();
        let behind_piece = last.is_some_and(|end| !end.line_end && end.at < self.size);
        let eof = !self.whole_line_at(behind, behind_piece)?;
        Ok((start, behind, eof))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Logger;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "log-sweep-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    /// A closed file of a run that ended, with this time for its creation and its last write.
    fn ended(folder: &Path, name: &str, time: SystemTime) {
        use std::os::windows::fs::FileTimesExt;
        let file = fs::File::create(folder.join(name)).unwrap();
        let times = fs::FileTimes::new().set_modified(time).set_created(time);
        file.set_times(times).unwrap();
    }

    /// A run that ended a minute ago, the newest one, which always stays.
    fn newest(folder: &Path) {
        let minute = Duration::from_secs(60);
        ended(folder, "other.01234567.0.jsonl", SystemTime::now() - minute);
    }

    const NOTHING: Limits = Limits {
        age: Duration::ZERO,
        bytes: 0,
    };

    /// The listing is made, the chain of a running log rolls, and only then are its files looked at. The listing does not
    /// know the new file, and the one that the log wrote at the listing is closed now: only the first file shows that the
    /// run is still going.
    #[test]
    fn a_run_that_rolls_between_the_listing_and_the_look_stays() {
        let path = folder("race");
        newest(&path);
        let run = "fedcba98".to_owned() + &"0".repeat(24);
        let log = Logger::with_limit(&path, "guardian", "guardian", &run, 1).unwrap();
        let line = || {
            log.log(
                crate::Level::Info,
                "test.line",
                "A line.",
                Default::default(),
                None,
            )
            .unwrap();
        };
        // Files 0 and 1; 1 is written.
        line();
        line();
        let swept = sweep_with(&path, &NOTHING, SystemTime::now(), line).unwrap();
        assert_eq!(swept.in_use, 1, "{swept:?}");
        assert_eq!(swept.deleted_runs, 0, "{swept:?}");
        for index in 0..3 {
            assert!(
                path.join(format!("guardian.fedcba98.{index}.jsonl"))
                    .is_file()
            );
        }
        drop(log);
        fs::remove_dir_all(path).unwrap();
    }

    /// A file that cannot be looked at for another reason than a program that holds it keeps its whole run, and so does a
    /// file that is gone.
    #[test]
    fn a_failed_look_keeps_the_run_and_a_file_that_is_gone_is_no_failure() {
        let path = folder("look");
        newest(&path);
        let old = SystemTime::now() - 60 * DAY;
        for name in [
            "core.11111111.0.jsonl",
            "core.11111111.stdio.0.log",
            "audio.22222222.0.jsonl",
            "audio.22222222.stdio.0.log",
        ] {
            ended(&path, name, old);
        }
        let swept = sweep_with(&path, &Limits::RUNS, SystemTime::now(), || {
            // A folder took the place of a file, which cannot be opened like one: error 5.
            fs::remove_file(path.join("core.11111111.0.jsonl")).unwrap();
            fs::create_dir(path.join("core.11111111.0.jsonl")).unwrap();
            // Another guardian deleted this one.
            fs::remove_file(path.join("audio.22222222.0.jsonl")).unwrap();
        })
        .unwrap();
        assert_eq!(
            swept.skipped,
            [("core.11111111.0.jsonl".to_owned(), 5)],
            "{swept:?}"
        );
        assert!(path.join("core.11111111.stdio.0.log").is_file());
        assert!(!path.join("audio.22222222.stdio.0.log").exists());
        assert_eq!(swept.deleted_runs, 1, "{swept:?}");
        assert_eq!(swept.deleted_files, 1, "{swept:?}");
        assert_eq!(swept.kept_runs, 2, "{swept:?}");
        fs::remove_dir_all(path).unwrap();
    }

    /// A file that cannot be deleted stays and is reported, and its run is not counted as deleted; a file that is already
    /// gone is no failure.
    #[test]
    fn a_run_with_a_file_that_cannot_be_deleted_is_not_deleted() {
        use std::os::windows::fs::OpenOptionsExt;
        let path = folder("delete");
        let old = SystemTime::now() - 60 * DAY;
        for name in ["core.11111111.0.jsonl", "core.11111111.stdio.0.log"] {
            ended(&path, name, old);
        }
        let found = |name: &str| Found {
            path: path.join(name),
            name: name.into(),
            bytes: 0,
        };
        // Held without sharing its deletion, as a viewer may do after the look.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
            .open(path.join("core.11111111.0.jsonl"))
            .unwrap();
        let mut swept = Swept::default();
        let run = |names: &[&str]| Run {
            files: names.iter().map(|name| found(name)).collect(),
            ..Run::default()
        };
        delete(
            run(&["core.11111111.0.jsonl", "core.11111111.stdio.0.log"]),
            &mut swept,
        );
        assert_eq!(swept.deleted_runs, 0, "{swept:?}");
        assert_eq!(swept.deleted_files, 1, "{swept:?}");
        assert_eq!(
            swept.skipped,
            [("core.11111111.0.jsonl".to_owned(), 32)],
            "{swept:?}"
        );
        drop(held);
        assert!(path.join("core.11111111.0.jsonl").is_file());
        // Gone already, and then deleted: the run counts.
        delete(
            run(&["core.11111111.stdio.0.log", "core.11111111.0.jsonl"]),
            &mut swept,
        );
        assert_eq!(swept.deleted_runs, 1, "{swept:?}");
        assert_eq!(swept.deleted_files, 2, "{swept:?}");
        assert_eq!(swept.skipped.len(), 1, "{swept:?}");
        fs::remove_dir_all(path).unwrap();
    }

    fn request(source: &str, from: u64) -> LogRead {
        LogRead {
            source: source.into(),
            from_offset: Some(from),
            before_offset: None,
            max_bytes: 65536,
        }
    }

    /// A page that follows a chain. The first read looks for a later file and finds none; before it opens the file the
    /// log writes one more line and rolls. That line comes before `next` does, so the page that moves on loses nothing.
    #[test]
    fn a_line_written_before_a_roll_comes_before_next() {
        let path = folder("roll");
        let run = "fedcba98".to_owned() + &"0".repeat(24);
        // Lines of 10 bytes with their end, three to a file.
        let log = crate::TextLog::new(&path, "core", &run, 30).unwrap();
        let line = |n: u32| format!("line {n:04}");
        log.write_line(&line(1)).unwrap();
        log.write_line(&line(2)).unwrap();
        let (mut source, mut at, mut seen) =
            ("core.fedcba98.stdio.0.log".to_owned(), 0, Vec::new());
        let mut hook = Some(|| {
            log.write_line(&line(3)).unwrap();
            log.write_line(&line(4)).unwrap();
        });
        for _ in 0..10 {
            let between = hook.take();
            let answer = read_with(&path, &request(&source, at), || {
                if let Some(between) = between {
                    between();
                }
            })
            .unwrap();
            seen.extend(answer.lines);
            assert!(answer.eof);
            match answer.next {
                Some(next) => (source, at) = (next, 0),
                None if hook.is_none() && seen.len() == 4 => break,
                None => at = answer.next_offset,
            }
        }
        assert_eq!(seen, (1..=4).map(line).collect::<Vec<_>>());
        assert_eq!(source, "core.fedcba98.stdio.1.log");
        drop(log);
        fs::remove_dir_all(path).unwrap();
    }

    /// A file of 40 MiB without a line end, as a copy that went wrong may be: no read looks at more than a bound that does
    /// not depend on the size of the file, and the walks forwards and backwards see the same cut lines, one for each
    /// 512 KiB.
    #[test]
    fn the_work_of_a_read_does_not_grow_with_the_file() {
        let path = folder("large");
        let file = path.join("core.01234567.0.jsonl");
        let size = 40 * 1024 * 1024 + 100;
        fs::File::create(&file).unwrap().set_len(size).unwrap();
        let read = |forwards: bool, at: u64| {
            let mut reader = Reader::open(&file).unwrap();
            let mut taken = Taken {
                texts: Vec::new(),
                bytes: 0,
                budget: LOG_READ_MAX_BYTES,
            };
            let (start, next, eof) = if forwards {
                reader.forward(at, &mut taken).unwrap()
            } else {
                reader.backward(at, &mut taken).unwrap()
            };
            // The bound of docs/dev/logs.md, "Reading".
            assert!(reader.looked < 4 * 1024 * 1024, "{}", reader.looked);
            (taken.texts, start, next, eof)
        };
        let (mut forward, mut at) = (Vec::new(), 0);
        loop {
            let (lines, _, next, eof) = read(true, at);
            forward.extend(lines);
            if eof {
                break;
            }
            at = next;
        }
        let (mut backward, mut before) = (Vec::new(), size);
        loop {
            let (lines, start, ..) = read(false, before);
            backward.splice(0..0, lines);
            if start == 0 {
                break;
            }
            before = start;
        }
        let cut = |bytes: usize| "\0".repeat(bytes) + CUT;
        let mut lines = vec![cut(CUT_BYTES as usize); 80];
        lines.push(cut(100));
        assert!(forward == lines, "forwards: {}", forward.len());
        assert!(backward == lines, "backwards: {}", backward.len());
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn json_bytes_are_those_that_serde_json_writes() {
        let all: String = (0..=0x7f_u8).map(char::from).collect();
        for text in [
            "",
            "plain",
            all.as_str(),
            "\u{e9}\u{2028}\u{fffd}\u{1f3b5}",
            "\\\"\u{7f}",
        ] {
            let written = serde_json::to_string(text).unwrap().len() as u64;
            assert_eq!(json_bytes(text), written, "{text:?}");
        }
    }

    #[test]
    fn a_log_and_the_sweep_agree_on_the_names() {
        let path = folder("names");
        let run = "0123456789abcdef0123456789abcdef";
        let events = Logger::new(&path, "guardian", "guardian", run).unwrap();
        let text = crate::TextLog::new(&path, "core", run, 1).unwrap();
        for (path, instance, is_text) in [
            (events.current_path().unwrap(), "guardian", false),
            (text.current_path().unwrap(), "core", true),
        ] {
            let name = path.file_name().unwrap().to_str().unwrap();
            let file = LogFile::parse(name).unwrap();
            let expected = (instance, "01234567", is_text, 0);
            assert_eq!(
                (
                    file.instance.as_str(),
                    file.run8.as_str(),
                    file.text,
                    file.index
                ),
                expected
            );
        }
        drop((events, text));
        fs::remove_dir_all(path).unwrap();
    }
}
