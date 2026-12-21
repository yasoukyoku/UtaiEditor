// SPDX-License-Identifier: GPL-3.0-or-later
//! The files in the crash folder. Each has the suffix `.part` until it is whole, and none ever replaces that of another
//! crash. A dump and its record are named alike, so a name belongs to one crash: it is taken when either of the two files
//! has it.
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};
use utai_crash_format::{
    Announcement, DUMP_SUFFIX, PART_SUFFIX, RECORD_SUFFIX, TICKS_PER_MS, stem,
};
use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

/// How many milliseconds a file moves on when its name is taken, before the guardian gives up.
const NAME_TRIES: u64 = 100;

pub struct Files {
    folder: PathBuf,
    held: Mutex<BTreeMap<String, u32>>,
}

impl Files {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            held: Mutex::default(),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The crashes of this run that must stay, by the names without suffixes and with the pid of their process: it runs
    /// on, or its record is still to come.
    ///
    /// The lock is held while a whole file gets its name: between a look at one of the two files and the making of the
    /// other no other thread may take the name. Nothing is written meanwhile, because a process that crashes can wait for
    /// this.
    pub fn held(&self) -> MutexGuard<'_, BTreeMap<String, u32>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes the folder if it is not there. The result is its extended form, because MoveFileExW takes no longer path than
    /// 259 characters in the plain one.
    fn make(&self) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.folder)?;
        Ok(fs::canonicalize(&self.folder).unwrap_or_else(|_| self.folder.clone()))
    }

    /// Creates the file for a dump of this process, and the folder if it is not there. An error has the name of its call.
    pub fn create(
        &self,
        instance: &str,
        announcement: &Announcement,
    ) -> Result<(File, PathBuf), (&'static str, io::Error)> {
        let folder = self.make().map_err(|error| ("CreateDirectoryW", error))?;
        let (time, pid) = (announcement.request_time, announcement.pid);
        first_free(instance, time, pid, |stem| {
            new_file(folder.join(stem + DUMP_SUFFIX + PART_SUFFIX))
        })
        .map_err(|error| ("CreateFileW", error))
    }

    /// Gives a whole dump its name, that of the process that it shows, and returns that name.
    pub fn publish(
        &self,
        part: &Path,
        instance: &str,
        announcement: &Announcement,
    ) -> io::Result<String> {
        let mut held = self.held();
        let (time, pid) = (announcement.request_time, announcement.pid);
        let stem = name_dump(part, instance, time, pid)?;
        held.insert(stem.clone(), pid);
        Ok(stem + DUMP_SUFFIX)
    }

    /// Writes the record of a crash that left the dump `file`.
    pub fn record_beside(&self, file: &str, record: &[u8]) -> io::Result<()> {
        let name = file.strip_suffix(DUMP_SUFFIX).unwrap_or(file).to_owned() + RECORD_SUFFIX;
        let folder = self.make()?;
        let part = write_part(folder.join(name.clone() + PART_SUFFIX), record)?;
        or_remove(&part, rename_new(&part, &folder.join(name)))
    }

    /// Writes the record of a crash without a dump. `time` is that of its request or, without one, of the end.
    pub fn record_alone(
        &self,
        instance: &str,
        time: u64,
        pid: u32,
        record: &[u8],
    ) -> io::Result<()> {
        let folder = self.make()?;
        let part = first_free(instance, time, pid, |stem| {
            write_part(folder.join(stem + RECORD_SUFFIX + PART_SUFFIX), record)
        })?;
        let mut held = self.held();
        let named = first_free(instance, time, pid, |stem| {
            not_taken(&folder.join(stem.clone() + DUMP_SUFFIX))?;
            rename_new(&part, &folder.join(stem.clone() + RECORD_SUFFIX))?;
            held.insert(stem, pid);
            Ok(())
        });
        or_remove(&part, named)
    }

    /// Nothing more comes of this process. Says whether a crash of it was held.
    pub fn release(&self, pid: u32) -> bool {
        let mut held = self.held();
        let before = held.len();
        held.retain(|_, holder| *holder != pid);
        held.len() < before
    }
}

/// Gives a whole dump the first name from this time on that no crash has, and returns that name without its suffix.
pub fn name_dump(part: &Path, instance: &str, time: u64, pid: u32) -> io::Result<String> {
    first_free(instance, time, pid, |stem| {
        not_taken(&part.with_file_name(stem.clone() + RECORD_SUFFIX))?;
        rename_new(part, &part.with_file_name(stem.clone() + DUMP_SUFFIX))?;
        Ok(stem)
    })
}

fn new_file(path: PathBuf) -> io::Result<(File, PathBuf)> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)?;
    Ok((file, path))
}

pub fn not_taken(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Writes a whole file that still lacks its name.
pub fn write_part(path: PathBuf, bytes: &[u8]) -> io::Result<PathBuf> {
    let (mut file, part) = new_file(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    or_remove(&part, written)?;
    Ok(part)
}

pub fn or_remove(part: &Path, result: io::Result<()>) -> io::Result<()> {
    result.inspect_err(|_| {
        let _ = fs::remove_file(part);
    })
}

/// Tries names from this time on, one millisecond after the other, until one is not taken.
fn first_free<T>(
    instance: &str,
    time: u64,
    pid: u32,
    mut take: impl FnMut(String) -> io::Result<T>,
) -> io::Result<T> {
    let mut result = Err(io::ErrorKind::AlreadyExists.into());
    for step in 0..NAME_TRIES {
        result = take(stem(
            instance,
            time.saturating_add(step * TICKS_PER_MS),
            pid,
        ));
        if !matches!(&result, Err(error) if error.kind() == io::ErrorKind::AlreadyExists) {
            break;
        }
    }
    result
}

/// `std::fs::rename` would replace a file that has the name.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: Both strings are terminated and live for the call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::tests::Folder;
    use std::{
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };
    use utai_crash_format::{Trigger, parse_stem};

    #[test]
    fn a_dump_gets_its_name_when_it_is_whole_and_replaces_nothing() {
        let folder = Folder::new();
        // Longer than Windows takes a path without the prefix for extended ones.
        let files = Files::new(folder.path.join("a".repeat(200)).join("crash"));
        let announcement = Announcement {
            trigger: Trigger::PanicHook,
            pid: 7,
            thread_id: 8,
            process_start_time: 9,
            request_time: 134_000_000_000_000_000,
            exception_code: 10,
        };
        let mut names = Vec::new();
        for round in 0_u8..3 {
            let (mut file, part) = files.create("first", &announcement).unwrap();
            assert!(part.to_str().unwrap().ends_with(".dmp.part"));
            file.write_all(&[round]).unwrap();
            drop(file);
            // The dump turned out to be that of another process than the file was made for.
            let name = files.publish(&part, "second", &announcement).unwrap();
            assert!(!part.exists());
            assert_eq!(fs::read(files.folder().join(&name)).unwrap(), [round]);
            let read = parse_stem(name.strip_suffix(DUMP_SUFFIX).unwrap()).unwrap();
            assert_eq!((read.instance.as_str(), read.pid), ("second", 7));
            names.push(read.filetime);
        }
        let first = announcement.request_time;
        assert_eq!(
            names,
            [first, first + TICKS_PER_MS, first + 2 * TICKS_PER_MS]
        );
        // A dump that is still being written keeps its name too.
        let (_file, one) = files.create("first", &announcement).unwrap();
        let (_other, two) = files.create("first", &announcement).unwrap();
        assert_ne!(one, two);
    }

    #[test]
    fn a_name_belongs_to_one_crash() {
        let folder = Folder::new();
        let files = Files::new(folder.path.join("crash"));
        let time = 134_000_000_000_000_000;
        let announcement = Announcement {
            trigger: Trigger::PanicHook,
            pid: 7,
            thread_id: 8,
            process_start_time: 9,
            request_time: time,
            exception_code: 10,
        };
        let dump = |content: &[u8]| {
            let (mut file, part) = files.create("all", &announcement).unwrap();
            file.write_all(content).unwrap();
            drop(file);
            files.publish(&part, "all", &announcement).unwrap()
        };
        // Everything happens in the same millisecond.
        files.record_alone("all", time, 7, b"alone").unwrap();
        let first = dump(b"first dump");
        let second = dump(b"second dump");
        files.record_alone("all", time, 7, b"alone again").unwrap();
        files.record_beside(&second, b"of the second").unwrap();
        files.record_beside(&first, b"of the first").unwrap();
        files.record_alone("other", time, 8, b"of another").unwrap();
        let mut found: Vec<_> = fs::read_dir(files.folder())
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let text = String::from_utf8(fs::read(&path).unwrap()).unwrap();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                let (stem, suffix) = name.split_once('.').unwrap();
                let stem = parse_stem(stem).unwrap();
                let step = (stem.filetime - time) / TICKS_PER_MS;
                (stem.pid, step, suffix.to_owned(), text)
            })
            .collect();
        found.sort();
        let found: Vec<_> = found
            .iter()
            .map(|(pid, step, suffix, text)| (*pid, *step, suffix.as_str(), text.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (7, 0, "json", "alone"),
                (7, 1, "dmp", "first dump"),
                (7, 1, "json", "of the first"),
                (7, 2, "dmp", "second dump"),
                (7, 2, "json", "of the second"),
                (7, 3, "json", "alone again"),
                (8, 0, "json", "of another"),
            ]
        );
        // A record is not replaced either.
        let error = files.record_beside(&first, b"another").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_dir(files.folder()).unwrap().count(), 7);
        // The four crashes of a process are let go together.
        assert_eq!(files.held().len(), 5);
        assert!(files.release(7));
        assert_eq!(files.held().len(), 1);
        assert!(!files.release(7));
    }

    #[test]
    fn only_the_name_of_a_whole_file_waits_for_other_names() {
        let folder = Folder::new();
        let files = Arc::new(Files::new(folder.path.join("crash")));
        let time = 134_000_000_000_000_000;
        let announcement = Announcement {
            trigger: Trigger::CrashHandler,
            pid: 7,
            thread_id: 8,
            process_start_time: 9,
            request_time: time,
            exception_code: 10,
        };
        let held = files.held();
        let writer = thread::spawn({
            let files = files.clone();
            move || {
                files.create("all", &announcement).unwrap();
                files.record_alone("all", time, 7, b"whole").unwrap();
            }
        });
        let record = stem("all", time, 7) + RECORD_SUFFIX;
        let part = files.folder().join(record.clone() + PART_SUFFIX);
        let record = files.folder().join(record);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !fs::read(&part).is_ok_and(|bytes| bytes == b"whole") {
            assert!(Instant::now() < deadline, "the record waits with its bytes");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!record.exists());
        drop(held);
        writer.join().unwrap();
        assert_eq!(fs::read(record).unwrap(), b"whole");
        assert!(!part.exists());
    }

    #[test]
    fn a_name_that_cannot_be_had_is_an_error_after_some_tries() {
        let folder = Folder::new();
        let mut tries = 0;
        let error = first_free("all", 0, 7, |_| -> io::Result<()> {
            tries += 1;
            Err(io::Error::from_raw_os_error(183))
        })
        .unwrap_err();
        assert_eq!((tries, error.raw_os_error()), (NAME_TRIES, Some(183)));
        // Any other error ends the search at once.
        let error = name_dump(&folder.path.join("gone"), "gone", 0, 7).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        // An error names the call that failed.
        let crashes = folder.path.join("crash");
        fs::write(&crashes, b"in the way").unwrap();
        let announcement = Announcement {
            trigger: Trigger::CrashHandler,
            pid: 7,
            thread_id: 8,
            process_start_time: 9,
            request_time: 0,
            exception_code: 10,
        };
        let (call, _) = Files::new(crashes)
            .create("none", &announcement)
            .unwrap_err();
        assert_eq!(call, "CreateDirectoryW");
    }
}
