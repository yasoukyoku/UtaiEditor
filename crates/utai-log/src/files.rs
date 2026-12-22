// SPDX-License-Identifier: GPL-3.0-or-later
//! The names of log files, and the deletion of the runs that the limits no longer keep (docs/dev/logs.md).
//!
//! Only regular files in the folder itself whose whole name is that of a log are touched. No link is followed or
//! deleted, nothing is deleted recursively, and every other name stays.
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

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
