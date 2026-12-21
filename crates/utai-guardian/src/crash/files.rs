// SPDX-License-Identifier: GPL-3.0-or-later
//! The files of the dumps in the crash folder. A dump has the suffix `.part` until it is whole, and nothing is ever
//! replaced.
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use utai_crash_format::{Announcement, DUMP_SUFFIX, PART_SUFFIX, TICKS_PER_MS, stem};
use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

/// How many milliseconds a file moves on when its name is taken, before the server gives up.
const NAME_TRIES: u64 = 100;

/// Creates the file for a dump of this process, and the folder if it is not there. An error has the name of its call.
pub fn create(
    folder: &Path,
    instance: &str,
    announcement: &Announcement,
) -> Result<(File, PathBuf), (&'static str, io::Error)> {
    fs::create_dir_all(folder).map_err(|error| ("CreateDirectoryW", error))?;
    // The extended form, because MoveFileExW takes no longer path than 259 characters in the plain one.
    let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.into());
    first_free(instance, announcement, |name| {
        let path = folder.join(name + PART_SUFFIX);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok((file, path))
    })
    .map_err(|error| ("CreateFileW", error))
}

/// Gives a whole dump its name, that of the process that it shows, and returns that name.
pub fn publish(part: &Path, instance: &str, announcement: &Announcement) -> io::Result<String> {
    first_free(instance, announcement, |name| {
        rename_new(part, &part.with_file_name(&name))?;
        Ok(name)
    })
}

/// Tries names from the time of the request on, one millisecond after the other, until one is not taken.
fn first_free<T>(
    instance: &str,
    announcement: &Announcement,
    mut take: impl FnMut(String) -> io::Result<T>,
) -> io::Result<T> {
    let mut result = Err(io::ErrorKind::AlreadyExists.into());
    for step in 0..NAME_TRIES {
        let time = announcement
            .request_time
            .saturating_add(step * TICKS_PER_MS);
        result = take(stem(instance, time, announcement.pid) + DUMP_SUFFIX);
        if !matches!(&result, Err(error) if error.kind() == io::ErrorKind::AlreadyExists) {
            break;
        }
    }
    result
}

/// `std::fs::rename` would replace a file that has the name.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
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
    use std::io::Write;
    use utai_crash_format::{Trigger, parse_stem};

    #[test]
    fn a_dump_gets_its_name_when_it_is_whole_and_replaces_nothing() {
        let folder = Folder::new();
        // Longer than Windows takes a path without the prefix for extended ones.
        let crashes = folder.path.join("a".repeat(200)).join("crash");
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
            let (mut file, part) = create(&crashes, "first", &announcement).unwrap();
            assert!(part.to_str().unwrap().ends_with(".dmp.part"));
            file.write_all(&[round]).unwrap();
            drop(file);
            // The dump turned out to be that of another process than the file was made for.
            let name = publish(&part, "second", &announcement).unwrap();
            assert!(!part.exists());
            assert_eq!(fs::read(crashes.join(&name)).unwrap(), [round]);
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
        let (_file, one) = create(&crashes, "first", &announcement).unwrap();
        let (_other, two) = create(&crashes, "first", &announcement).unwrap();
        assert_ne!(one, two);
    }

    #[test]
    fn a_name_that_cannot_be_had_is_an_error_after_some_tries() {
        let folder = Folder::new();
        let announcement = Announcement {
            trigger: Trigger::CrashHandler,
            pid: 7,
            thread_id: 8,
            process_start_time: 9,
            request_time: 0,
            exception_code: 10,
        };
        let mut tries = 0;
        let error = first_free("all", &announcement, |_| -> io::Result<()> {
            tries += 1;
            Err(io::Error::from_raw_os_error(183))
        })
        .unwrap_err();
        assert_eq!((tries, error.raw_os_error()), (NAME_TRIES, Some(183)));
        // Any other error ends the search at once.
        let error = publish(&folder.path.join("gone"), "gone", &announcement).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        // An error names the call that failed.
        let crashes = folder.path.join("crash");
        fs::write(&crashes, b"in the way").unwrap();
        let (call, _) = create(&crashes, "none", &announcement).unwrap_err();
        assert_eq!(call, "CreateDirectoryW");
    }
}
