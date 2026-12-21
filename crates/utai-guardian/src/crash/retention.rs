// SPDX-License-Identifier: GPL-3.0-or-later
//! What stays in the crash folder, and what becomes of the files that an earlier run left unfinished.
//!
//! Only regular files that lie in the folder itself and have exactly a name of the guardian are touched. No link is
//! followed or removed, and no error here stops the guardian or keeps it from starting.
use super::{
    files::{name_dump, not_taken, or_remove, rename_new, write_part},
    records::{Crashes, Say, Who},
};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::PoisonError,
    time::SystemTime,
};
use utai_crash_format::{
    DUMP_SUFFIX, DumpFacts, DumpName, PANIC_DUMP_CODE, PART_SUFFIX, RECORD_SUFFIX, TICKS_PER_MS,
    filetime, parse_stem, read_dump,
};
use utai_log::Level;
use utai_protocol::types::{DumpMetadata, DumpTrigger, Role};
use utai_supervise::exit_code_text;

/// How long a crash is kept: 30 days, in the steps of a FILETIME. Provisional.
const KEPT_TIME: u64 = 30 * 24 * 60 * 60 * 1000 * TICKS_PER_MS;
/// How much the crashes may take together: 64 MiB. Provisional.
const KEPT_BYTES: u64 = 64 * 1024 * 1024;

/// A file of ours.
struct Found {
    path: PathBuf,
    /// Its name without suffixes, which all files of a crash share.
    stem: String,
    name: DumpName,
    /// The dump, or else the record.
    is_dump: bool,
    /// It was never finished.
    is_part: bool,
    bytes: u64,
}

impl Found {
    fn new(path: PathBuf, bytes: u64) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let whole = name.strip_suffix(PART_SUFFIX);
        let is_part = whole.is_some();
        let whole = whole.unwrap_or(name);
        let dump = whole.strip_suffix(DUMP_SUFFIX);
        let stem = dump.or_else(|| whole.strip_suffix(RECORD_SUFFIX))?;
        Some(Self {
            name: parse_stem(stem)?,
            is_dump: dump.is_some(),
            is_part,
            stem: stem.to_owned(),
            bytes,
            path,
        })
    }

    fn is_too_old(&self, now: u64) -> bool {
        now.saturating_sub(self.name.filetime) > KEPT_TIME
    }
}

#[derive(Default)]
struct Removed {
    files: u64,
    bytes: u64,
    /// What could be neither removed nor finished.
    failed: u64,
}

impl Removed {
    fn remove(&mut self, file: &Found) -> bool {
        let gone = fs::remove_file(&file.path).is_ok();
        if gone {
            self.files += 1;
            self.bytes += file.bytes;
        } else {
            self.failed += 1;
        }
        gone
    }
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

impl Crashes {
    /// Puts the folder in order when the guardian starts, before anything of this run can be in it.
    pub fn tidy(&self, say: Say<'_>) {
        if !self.alone {
            return;
        }
        if let Some(link) = self.link() {
            say(
                Level::Warn,
                "crash.folderIsLink",
                "The crash folder is a link, so nothing is ever removed from it.",
                json!({"path": link}),
                None,
            );
            return;
        }
        let now = filetime(SystemTime::now());
        let found = self.list();
        let mut removed = Removed::default();
        let mut records = BTreeSet::new();
        for file in found.iter().filter(|file| !file.is_dump) {
            if file.is_part {
                removed.remove(file);
            } else {
                records.insert(file.stem.as_str());
            }
        }
        for file in found.iter().filter(|file| file.is_dump) {
            let recorded = records.contains(file.stem.as_str());
            if recorded && !file.is_part {
                continue;
            }
            if file.is_part && file.is_too_old(now) {
                removed.remove(file);
                continue;
            }
            match File::open(&file.path).and_then(|mut dump| read_dump(&mut dump)) {
                Ok(facts) => {
                    if !self.previous_dump(file, &facts, recorded, say) {
                        removed.failed += 1;
                    }
                }
                Err(error) if file.is_part && error.kind() == io::ErrorKind::InvalidData => {
                    removed.remove(file);
                }
                // Somebody has it open. The next start tries again.
                Err(_) if file.is_part => removed.failed += 1,
                // It has its name, but it cannot be read now or is no dump. It stays like any other crash.
                Err(_) => {}
            }
        }
        self.trim_at(now, removed, say);
    }

    /// Nothing more comes of this process, so its crashes may go like all others. If there were any, the oldest crashes are
    /// removed until the rest is within the limits.
    pub fn let_go(&self, pid: u32, say: Say<'_>) {
        // One after the other, so that no crash is let go whose record a list does not have yet.
        let _one = self.trimming.lock().unwrap_or_else(PoisonError::into_inner);
        // Another guardian may still write here.
        if self.files.release(pid) && self.alone && self.link().is_none() {
            self.trim_at(filetime(SystemTime::now()), Removed::default(), say);
        }
    }

    /// The folder or the one above it if that is a link: then the files are somewhere else.
    fn link(&self) -> Option<&Path> {
        let folder = self.files.folder();
        let mut places = [Some(folder), folder.parent()].into_iter().flatten();
        places.find(|place| is_link(place))
    }

    fn list(&self) -> Vec<Found> {
        // The extended form, for the same reason as when a file gets its name.
        let folder = fs::canonicalize(self.files.folder());
        let entries = folder.and_then(fs::read_dir).into_iter().flatten();
        entries
            .flatten()
            .filter_map(|entry| {
                // Those of a link and not of what it leads to. A link is no file.
                let metadata = entry.metadata().ok()?;
                metadata
                    .is_file()
                    .then(|| Found::new(entry.path(), metadata.len()))?
            })
            .collect()
    }

    fn trim_at(&self, now: u64, mut removed: Removed, say: Say<'_>) {
        let mut crashes = BTreeMap::<_, Vec<_>>::new();
        for file in self.list() {
            let age = (file.name.filetime, file.stem.clone());
            crashes.entry(age).or_default().push(file);
        }
        // After the list, so that they have each name in it that was given meanwhile.
        let held = self.files.held().clone();
        // What has to stay does not count: it would push the others out.
        crashes.retain(|(_, stem), files| {
            !held.contains_key(stem) && !files.iter().any(|file| file.is_part)
        });
        let mut bytes: u64 = crashes.values().flatten().map(|file| file.bytes).sum();
        let mut left = crashes.len();
        for files in crashes.values_mut() {
            // The newest crash stays, however large it is.
            let is_too_much = bytes > KEPT_BYTES && left > 1;
            if !is_too_much && !files[0].is_too_old(now) {
                break;
            }
            left -= 1;
            bytes -= files.iter().map(|file| file.bytes).sum::<u64>();
            // The dump first. If it stays, because a debugger has it open, its record stays as well.
            files.sort_by_key(|file| !file.is_dump);
            for file in files {
                if !removed.remove(file) {
                    break;
                }
            }
        }
        let level = match removed {
            Removed {
                files: 0,
                failed: 0,
                ..
            } => return,
            Removed { failed: 0, .. } => Level::Info,
            _ => Level::Warn,
        };
        say(
            level,
            "crash.folderTrimmed",
            "The crash folder was put in order.",
            json!({"files": removed.files, "bytes": removed.bytes, "failed": removed.failed}),
            None,
        );
    }

    /// Gives a whole dump that nobody finished its name, and a dump without a record a record. `recorded` says that there
    /// is a record of this name. The result is whether all of it could be done: if not, the next start tries again.
    fn previous_dump(&self, file: &Found, facts: &DumpFacts, recorded: bool, say: Say<'_>) -> bool {
        // The name was given before the dump told whose it is.
        let other = facts.pid.filter(|&pid| pid != file.name.pid);
        let who = Who {
            role: "unknown".into(),
            instance: if other.is_some() {
                "unknown".into()
            } else {
                file.name.instance.clone()
            },
            pid: other.unwrap_or(file.name.pid),
            process_start_time: None,
        };
        let mut name = format!("{}{DUMP_SUFFIX}", file.stem);
        let whole = file.path.with_file_name(&name);
        // The record is that of this dump, which was finished after it.
        let is_late = recorded && other.is_none() && not_taken(&whole).is_ok();
        if file.is_part && !is_late {
            match name_dump(&file.path, &who.instance, file.name.filetime, who.pid) {
                Ok(stem) => name = stem + DUMP_SUFFIX,
                Err(_) => return false,
            }
        }
        let exception_code = facts.exception_code.map(exit_code_text);
        let mut fields = json!({
            "file": name, "instance": who.instance, "pid": who.pid, "dumpBytes": facts.bytes,
        });
        if let Some(code) = &exception_code {
            fields["exceptionCode"] = code.as_str().into();
        }
        let written = if is_late {
            // Before the dump has its name, because only one without it is looked at again.
            let record = format!("{}{RECORD_SUFFIX}", file.stem);
            correct(&file.path.with_file_name(record), &name, facts.bytes)
        } else {
            let by_panic = facts.exception_code == Some(PANIC_DUMP_CODE);
            let record = DumpMetadata {
                role: Role(who.role.clone()),
                instance: Some(who.instance.clone()),
                pid: who.pid,
                process_start_time: None,
                exit_code: None,
                exit_code_name: None,
                end_class: None,
                exception_code,
                trigger: by_panic.then_some(DumpTrigger::PanicHook),
                panic_message: None,
                log_tail: Vec::new(),
                dump_file: Some(name.clone()),
                dump_bytes: Some(facts.bytes),
                no_dump_reason: None,
                no_dump_detail: None,
            };
            serde_json::to_vec_pretty(&record)
                .map_err(Into::into)
                .and_then(|record| self.files.record_beside(&name, &record))
        };
        if let Err(cause) = written {
            self.record_failed(&who, &cause, say);
            return false;
        }
        if is_late && rename_new(&file.path, &whole).is_err() {
            return false;
        }
        say(
            Level::Warn,
            "crash.previousDump",
            "A dump of an earlier run was found.",
            fields,
            None,
        );
        true
    }
}

/// Tells the record of a process of the dump that was finished after it. Whatever else is in it stays.
fn correct(path: &Path, dump: &str, bytes: u64) -> io::Result<()> {
    let mut record: Map<String, Value> = serde_json::from_slice(&fs::read(path)?)?;
    record.retain(|field, _| !matches!(field.as_str(), "noDumpReason" | "noDumpDetail"));
    record.insert("dumpFile".into(), dump.into());
    record.insert("dumpBytes".into(), bytes.into());
    let mut part = path.to_owned().into_os_string();
    part.push(PART_SUFFIX);
    let part = write_part(part.into(), &serde_json::to_vec_pretty(&record)?)?;
    or_remove(&part, fs::rename(&part, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::tests::{Folder, whole_dump};
    use std::{
        fs::OpenOptions,
        os::windows::{
            fs::{OpenOptionsExt, symlink_file},
            process::CommandExt,
        },
        process::Command,
    };
    use utai_crash_format::{Announcement, Trigger, stem};
    use windows_sys::Win32::{
        Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ},
        System::Threading::CREATE_NO_WINDOW,
    };

    const NOW: u64 = 134_100_000_000_000_000;
    const MINUTE: u64 = 60 * 1000 * TICKS_PER_MS;
    const MIB: u64 = 1024 * 1024;

    fn crashes(folder: &Folder) -> Crashes {
        let path = folder.path.join("logs").join("crash");
        fs::create_dir_all(&path).unwrap();
        Crashes::new(path, true)
    }

    fn put(crashes: &Crashes, name: &str, bytes: u64) {
        let file = File::create_new(crashes.files.folder().join(name)).unwrap();
        file.set_len(bytes).unwrap();
    }

    fn names_in(folder: &Path) -> BTreeSet<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn names(crashes: &Crashes) -> BTreeSet<String> {
        names_in(crashes.files.folder())
    }

    fn set<const N: usize>(names: [String; N]) -> BTreeSet<String> {
        names.into()
    }

    fn trim_at(crashes: &Crashes, now: u64, folder: &Folder) {
        crashes.trim_at(now, Removed::default(), &folder.say());
    }

    /// Lets a process go that left a crash, of which nothing is in the folder.
    fn let_go(crashes: &Crashes, folder: &Folder) {
        crashes.files.held().insert("a crash".into(), 9);
        crashes.let_go(9, &folder.say());
    }

    /// What the server does for a process that crashes: a dump of this size gets its name.
    fn crash(crashes: &Crashes, instance: &str, pid: u32, bytes: u64) -> String {
        let announcement = Announcement {
            trigger: Trigger::CrashHandler,
            pid,
            thread_id: 1,
            process_start_time: 1,
            // The later a pid, the later its crash.
            request_time: filetime(SystemTime::now()) - (1000 - u64::from(pid)) * MINUTE,
            exception_code: 1,
        };
        let (file, part) = crashes.files.create(instance, &announcement).unwrap();
        file.set_len(bytes).unwrap();
        drop(file);
        let name = crashes.files.publish(&part, instance, &announcement);
        name.unwrap().strip_suffix(DUMP_SUFFIX).unwrap().to_owned()
    }

    /// Opens a file as another program can have it open.
    fn hold(path: &Path, share: u32) -> File {
        let mut options = OpenOptions::new();
        options.read(true).share_mode(share).open(path).unwrap()
    }

    fn files_of<const N: usize>(stems: [&String; N]) -> BTreeSet<String> {
        let files = stems.map(|stem| [format!("{stem}.dmp"), format!("{stem}.json")]);
        files.into_iter().flatten().collect()
    }

    fn junction(from: &Path, to: &Path) {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([from, to])
            // With a console of its own: now and then a Ctrl+C in that of the tests ended it.
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    #[test]
    fn the_oldest_crashes_go_first_and_whole_until_the_rest_fits() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let [old, middle, new] = [30, 20, 10].map(|ago| stem("core", NOW - ago * MINUTE, 7));
        for stem in [&new, &old, &middle] {
            put(&crashes, &format!("{stem}.dmp"), 30 * MIB);
            put(&crashes, &format!("{stem}.json"), 2 * MIB);
        }
        trim_at(&crashes, NOW, &folder);
        let kept = files_of([&middle, &new]);
        assert_eq!(names(&crashes), kept);
        let lines = folder.own_lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["evt"], "crash.folderTrimmed");
        assert_eq!(lines[0]["lvl"], "info");
        assert_eq!(
            lines[0]["f"],
            json!({"files": 2, "bytes": 32 * MIB, "failed": 0})
        );
        // These are 64 MiB, and that fits. One byte more does not, and it is not the newest crash that goes.
        trim_at(&crashes, NOW, &folder);
        assert_eq!(names(&crashes), kept);
        put(&crashes, &(stem("audio", NOW, 8) + ".json"), 1);
        trim_at(&crashes, NOW, &folder);
        let mut kept = files_of([&new]);
        kept.insert(stem("audio", NOW, 8) + ".json");
        assert_eq!(names(&crashes), kept);
        // One that is too large alone makes all others go, but nobody would ever see it if it went as well.
        let large = stem("worker", NOW + MINUTE, 9);
        put(&crashes, &format!("{large}.dmp"), KEPT_BYTES + 1);
        trim_at(&crashes, NOW, &folder);
        assert_eq!(names(&crashes), set([format!("{large}.dmp")]));
        trim_at(&crashes, NOW + 2 * KEPT_TIME, &folder);
        assert_eq!(names(&crashes), BTreeSet::new());
    }

    #[test]
    fn the_limits_hold_within_one_run_but_not_for_a_process_that_runs_on() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let record = |stem: &str| {
            let dump = format!("{stem}.dmp");
            crashes.files.record_beside(&dump, b"{}").unwrap();
        };
        // It caught a panic and has a record of it.
        let runs_on = crash(&crashes, "runs-on", 1, 40 * MIB);
        record(&runs_on);
        for pid in 2..=5 {
            let ended = crash(&crashes, "ended", pid, 40 * MIB);
            // Without its record, a dump stays, and does not push another one out.
            let before = names(&crashes);
            let_go(&crashes, &folder);
            assert_eq!(names(&crashes), before);
            record(&ended);
            crashes.let_go(pid, &folder.say());
            assert_eq!(names(&crashes), files_of([&runs_on, &ended]));
        }
        assert_eq!(folder.own_lines().len(), 3);
        // Now it is the oldest one.
        crashes.let_go(1, &folder.say());
        assert!(!names(&crashes).contains(&format!("{runs_on}.dmp")));
        assert_eq!(names(&crashes).len(), 2);
    }

    #[test]
    fn a_crash_is_kept_for_thirty_days() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let last = stem("core", NOW - KEPT_TIME, 7);
        let over = stem("core", NOW - KEPT_TIME - TICKS_PER_MS, 7);
        // One from the future, because the clock was set back.
        let future = stem("core", NOW + 1000 * KEPT_TIME, 7);
        for stem in [&last, &over, &future] {
            put(&crashes, &format!("{stem}.json"), 1);
        }
        trim_at(&crashes, NOW, &folder);
        assert_eq!(
            names(&crashes),
            set([format!("{last}.json"), format!("{future}.json")])
        );
    }

    #[test]
    fn a_file_without_a_name_of_ours_stays_however_old_and_large_it_is() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let old = stem("core", 0, 7);
        for name in [
            "notes.txt".to_owned(),
            "core.dmp".into(),
            "core.dmp.part".into(),
            old.clone(),
            format!("{old}.txt"),
            format!("{old}.part"),
            format!("{old}.txt.part"),
            format!("{old}.dmp.bak"),
            format!("{old}.json.part.part"),
            format!("{old}.DMP"),
            // The pid would be written without a zero, and there is no 13th month.
            "core-16010101T000000000Z-07.dmp".into(),
            "core-20261301T000000000Z-7.dmp".into(),
            "-16010101T000000000Z-7.dmp".into(),
        ] {
            put(&crashes, &name, 10 * MIB);
        }
        // A folder has a name of ours, and one inside it as well.
        let inside = crashes.files.folder().join(stem("audio", 0, 7) + ".dmp");
        fs::create_dir(&inside).unwrap();
        fs::write(inside.join(format!("{old}.dmp")), b"in a folder").unwrap();
        let before = names(&crashes);
        assert_eq!(before.len(), 14);
        crashes.tidy(&folder.say());
        trim_at(&crashes, u64::MAX, &folder);
        assert_eq!(names(&crashes), before);
        assert_eq!(names_in(&inside).len(), 1);
        assert_eq!(folder.own_lines(), [json!(null); 0]);
    }

    #[test]
    fn a_link_is_neither_followed_nor_removed() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let outside = folder.path.join("outside").join("crash");
        fs::create_dir_all(&outside).unwrap();
        let old = stem("core", 0, 7);
        let theirs = ["dmp", "json", "dmp.part"].map(|suffix| format!("{old}.{suffix}"));
        for name in &theirs {
            fs::write(outside.join(name), whole_dump(7)).unwrap();
        }
        let theirs = names_in(&outside);
        // A link in the folder that has a name of ours.
        let link = crashes.files.folder().join(stem("audio", 0, 8) + ".dmp");
        junction(&link, &outside);
        // Windows lets only some users make such a link.
        let to_a_file = crashes.files.folder().join(format!("{old}.dmp"));
        let made = symlink_file(outside.join(format!("{old}.dmp")), &to_a_file).is_ok();
        println!("a link to a file was made: {made}");
        let before = names(&crashes);
        crashes.tidy(&folder.say());
        let_go(&crashes, &folder);
        assert_eq!(names(&crashes), before);
        assert_eq!(names_in(&outside), theirs);
        assert_eq!(folder.own_lines(), [json!(null); 0]);
        // The folder itself is a link, or the one above it. That is said once.
        let alias = folder.path.join("alias");
        fs::create_dir(&alias).unwrap();
        junction(&alias.join("crash"), &outside);
        let above = folder.path.join("above");
        junction(&above, outside.parent().unwrap());
        for (place, link) in [
            (alias.join("crash"), alias.join("crash")),
            (above.join("crash"), above),
        ] {
            assert!(place.is_dir());
            let lines = folder.own_lines().len();
            let crashes = Crashes::new(place, true);
            crashes.tidy(&folder.say());
            let_go(&crashes, &folder);
            assert_eq!(names_in(&outside), theirs);
            let said = folder.own_lines().split_off(lines);
            assert_eq!(said.len(), 1);
            assert_eq!(said[0]["evt"], "crash.folderIsLink");
            assert_eq!(said[0]["lvl"], "warn");
            assert_eq!(said[0]["f"], json!({"path": link}));
        }
        // Without a link in the way they are gone.
        Crashes::new(outside.clone(), true).tidy(&folder.say());
        assert_eq!(names_in(&outside), BTreeSet::new());
    }

    #[test]
    fn a_crash_of_which_more_can_come_stays() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        // Both are of the year 1601, and only one is that of a process that still runs.
        crashes.files.record_alone("own", 0, 7, b"{}").unwrap();
        put(&crashes, &(stem("other", 0, 7) + ".json"), 100 * MIB);
        // The server writes this dump at the moment.
        let begun = stem("begun", 0, 7);
        put(&crashes, &format!("{begun}.dmp.part"), 100 * MIB);
        put(&crashes, &format!("{begun}.json"), 1);
        let_go(&crashes, &folder);
        assert_eq!(
            names(&crashes),
            set([
                stem("own", 0, 7) + ".json",
                format!("{begun}.dmp.part"),
                format!("{begun}.json"),
            ])
        );
    }

    #[test]
    fn beside_another_guardian_nothing_is_touched() {
        let folder = Folder::new();
        let crashes = Crashes {
            alone: false,
            ..crashes(&folder)
        };
        for name in ["dmp", "json", "dmp.part", "json.part"] {
            put(
                &crashes,
                &format!("{}.{name}", stem("core", 0, 7)),
                100 * MIB,
            );
        }
        put(&crashes, &(stem("audio", NOW, 7) + ".dmp.part"), 1);
        let before = names(&crashes);
        crashes.tidy(&folder.say());
        let_go(&crashes, &folder);
        assert_eq!(names(&crashes), before);
        assert_eq!(folder.own_lines(), [json!(null); 0]);
    }

    #[test]
    fn a_file_that_cannot_be_removed_holds_nothing_up() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let [held, free] = ["held", "free"].map(|instance| stem(instance, 0, 7));
        for (name, bytes) in [("dmp", KEPT_BYTES), ("json", 1)] {
            put(&crashes, &format!("{held}.{name}"), bytes);
            put(&crashes, &format!("{free}.{name}"), 1);
        }
        let now = filetime(SystemTime::now());
        let young = [now - MINUTE, now].map(|time| stem("young", time, 7) + ".json");
        for name in &young {
            put(&crashes, name, 1);
        }
        let open = hold(&crashes.files.folder().join(format!("{held}.dmp")), 0);
        crashes.tidy(&folder.say());
        // The record stays with its dump, and no younger crash goes in its place.
        let mut expected = files_of([&held]);
        expected.extend(young.clone());
        assert_eq!(names(&crashes), expected);
        let line = folder.own_lines().pop().unwrap();
        assert_eq!(line["lvl"], "warn");
        assert_eq!(line["f"], json!({"files": 2, "bytes": 2, "failed": 1}));
        drop(open);
        crashes.tidy(&folder.say());
        assert_eq!(names(&crashes), set(young));
        // No folder, and a file in its place.
        fs::remove_dir_all(crashes.files.folder()).unwrap();
        crashes.tidy(&folder.say());
        fs::write(crashes.files.folder(), b"in the way").unwrap();
        crashes.tidy(&folder.say());
        assert_eq!(folder.own_lines().len(), 2);
    }

    #[test]
    fn a_dump_that_somebody_has_open_at_the_start_waits_for_the_next_one_and_pushes_nothing_out() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let now = filetime(SystemTime::now());
        let [old, unreadable] = ["old", "unreadable"]
            .map(|instance| stem(instance, now - KEPT_TIME - MINUTE, 7) + ".dmp.part");
        let [other, unfinished, named] =
            ["other", "unfinished", "named"].map(|instance| stem(instance, now, 7));
        put(&crashes, &old, KEPT_BYTES + 1);
        put(&crashes, &format!("{other}.json"), 1);
        let place = crashes.files.folder();
        let [part, dump] = [format!("{unfinished}.dmp.part"), format!("{named}.dmp")];
        for name in [&part, &dump] {
            fs::write(place.join(name), whole_dump(7)).unwrap();
        }
        let before = names(&crashes);
        let open = [&old, &part, &dump].map(|name| hold(&place.join(name), 0));
        // Nobody will ever read this one, but it can be removed.
        put(&crashes, &unreadable, 1);
        let _open = hold(&place.join(&unreadable), FILE_SHARE_DELETE);
        crashes.tidy(&folder.say());
        assert_eq!(names(&crashes), before);
        let lines = folder.own_lines();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["evt"], "crash.folderTrimmed");
        assert_eq!(lines[0]["lvl"], "warn");
        assert_eq!(lines[0]["f"], json!({"files": 1, "bytes": 1, "failed": 2}));
        drop(open);
        crashes.tidy(&folder.say());
        let mut expected = files_of([&unfinished, &named]);
        expected.insert(format!("{other}.json"));
        assert_eq!(names(&crashes), expected);
    }

    #[test]
    fn a_record_that_cannot_be_corrected_at_one_start_is_corrected_at_the_next() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let now = filetime(SystemTime::now());
        let [late, half] = ["late", "half"].map(|instance| stem(instance, now, 7));
        let place = crashes.files.folder();
        let bytes = whole_dump(7).len();
        let denies = json!({"pid": 7, "noDumpReason": "interrupted"});
        // That guardian ended before the dump had its name.
        let is_correct = json!({"pid": 7, "dumpFile": format!("{half}.dmp"), "dumpBytes": bytes});
        for (stem, record) in [(&late, &denies), (&half, &is_correct)] {
            fs::write(place.join(format!("{stem}.dmp.part")), whole_dump(7)).unwrap();
            fs::write(place.join(format!("{stem}.json")), record.to_string()).unwrap();
        }
        let read = |stem: &str| -> Value {
            let record = fs::read(place.join(format!("{stem}.json"))).unwrap();
            serde_json::from_slice(&record).unwrap()
        };
        let open = hold(&place.join(format!("{late}.json")), FILE_SHARE_READ);
        crashes.tidy(&folder.say());
        let mut expected = files_of([&half]);
        expected.extend([format!("{late}.dmp.part"), format!("{late}.json")]);
        assert_eq!(names(&crashes), expected);
        assert_eq!((read(&late), read(&half)), (denies, is_correct));
        let events = |event: &str| {
            let lines = folder.own_lines().into_iter();
            lines
                .filter(|line| line["evt"] == event)
                .map(|line| line["f"]["instance"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(events("crash.previousDump"), ["half"]);
        assert_eq!(events("crash.recordFailed"), ["late"]);
        drop(open);
        crashes.tidy(&folder.say());
        assert_eq!(names(&crashes), files_of([&half, &late]));
        assert_eq!(
            read(&late),
            json!({"pid": 7, "dumpFile": format!("{late}.dmp"), "dumpBytes": bytes})
        );
        assert_eq!(events("crash.previousDump"), ["half", "late"]);
    }

    #[test]
    fn a_dump_that_is_whole_gets_its_name_and_a_record_and_any_other_part_goes() {
        let folder = Folder::new();
        let crashes = crashes(&folder);
        let place = crashes.files.folder().to_owned();
        let now = filetime(SystemTime::now());
        let named = |instance: &str| stem(instance, now, 7);
        let write = |name: String, content: &[u8]| fs::write(place.join(name), content).unwrap();
        let read = |name: String| -> Value {
            serde_json::from_slice(&fs::read(place.join(name)).unwrap()).unwrap()
        };
        let whole = whole_dump(7);
        write(named("alone") + ".dmp.part", &whole);
        write(named("named") + ".dmp", &whole);
        // The dump was finished after the record of its process.
        write(named("late") + ".dmp.part", &whole);
        let late = json!({
            "pid": 7, "exitCode": "0xC0000005", "noDumpReason": "interrupted", "noDumpDetail": "too late",
            "logTail": ["last line"], "later": "a field that this guardian does not know",
        });
        write(named("late") + ".json", late.to_string().as_bytes());
        // The dump shows another process than the one that its name was made for, which has a record.
        write(named("first") + ".dmp.part", &whole_dump(8));
        write(named("first") + ".json", late.to_string().as_bytes());
        // The name was taken when the dump was to get it.
        write(named("taken") + ".dmp.part", &whole);
        write(named("taken") + ".dmp", &whole);
        write(named("taken") + ".json", late.to_string().as_bytes());
        // Cut, not a dump at all, and a record that was never finished.
        write(named("cut") + ".dmp.part", &whole[..whole.len() - 1]);
        write(named("empty") + ".dmp.part", b"");
        write(named("record") + ".json.part", b"{");
        // Named like a dump and none. Nobody knows what it is, so it only grows old.
        write(named("strange") + ".dmp", b"no dump");
        crashes.tidy(&folder.say());
        let next = stem("taken", now + TICKS_PER_MS, 7);
        let other = stem("unknown", now, 8);
        let mut expected = set([named("first") + ".json", named("strange") + ".dmp"]);
        for stem in [
            named("alone"),
            named("named"),
            named("late"),
            named("taken"),
            next.clone(),
            other.clone(),
        ] {
            expected.extend([format!("{stem}.dmp"), format!("{stem}.json")]);
        }
        assert_eq!(names(&crashes), expected);
        assert_eq!(
            read(named("alone") + ".json"),
            json!({
                "role": "unknown", "instance": "alone", "pid": 7, "logTail": [],
                "dumpFile": named("alone") + ".dmp", "dumpBytes": whole.len(),
            })
        );
        assert_eq!(
            read(named("late") + ".json"),
            json!({
                "pid": 7, "exitCode": "0xC0000005", "logTail": ["last line"],
                "later": "a field that this guardian does not know",
                "dumpFile": named("late") + ".dmp", "dumpBytes": whole.len(),
            })
        );
        assert_eq!(read(named("first") + ".json"), late);
        assert_eq!(read(named("taken") + ".json"), late);
        assert_eq!(read(next + ".json")["pid"], 7);
        let other = read(other + ".json");
        assert_eq!(
            (&other["instance"], &other["pid"]),
            (&json!("unknown"), &json!(8))
        );
        let lines = folder.own_lines();
        let mut found: Vec<_> = lines
            .iter()
            .filter(|line| line["evt"] == "crash.previousDump")
            .map(|line| line["f"]["instance"].as_str().unwrap())
            .collect();
        found.sort_unstable();
        assert_eq!(found, ["alone", "late", "named", "taken", "unknown"]);
        let trimmed = lines.last().unwrap();
        assert_eq!(trimmed["evt"], "crash.folderTrimmed");
        assert_eq!(trimmed["f"]["files"], 3);
        // The next start finds nothing to do.
        crashes.tidy(&folder.say());
        assert_eq!(names(&crashes), expected);
        assert_eq!(folder.own_lines().len(), lines.len());
    }
}
