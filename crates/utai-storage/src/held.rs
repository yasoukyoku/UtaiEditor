// SPDX-License-Identifier: GPL-3.0-or-later
//! A file that one process keeps open and appends to, and the lock that says which process that is (docs/dev/storage.md,
//! "A file that is appended to").
use super::{
    Failure, PATIENCE, Waited, beside, create_folders, failure, flush_name, retry, write_partial,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Instant,
};

/// FILE_SHARE_READ: others may read the file, but not write to it, rename it or delete it.
const READERS: u32 = 0x1;
/// ERROR_FILE_EXISTS.
const EXISTS: i32 = 80;

/// Opens `root/file` as a lock, which one handle at a time can have: everybody else gets error 32 after the deadline.
/// Windows closes the handle, however the process ends. Missing folders below the root are made, never the root itself.
pub fn claim(root: &Path, file: &str, until: Instant) -> Result<File, Failure> {
    let path = root.join(file);
    create_folders(root, &path).map_err(|error| failure(&path, &error, None))?;
    let (lock, waited) = retry(until, || {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(READERS)
            .open(&path)
    });
    lock.map_err(|error| failure(&path, &error, waited))
}

/// The first free `<name>.kept-<n>` beside `path`, for [`Held::start`].
pub fn kept_name(path: &Path) -> PathBuf {
    let mut number = 1;
    loop {
        let name = beside(path, &format!("kept-{number}"));
        if fs::symlink_metadata(&name).is_err() {
            return name;
        }
        number += 1;
    }
}

/// A file that stays open, so that others can read it but not write to it, rename it or delete it. `Read` and `Seek` give
/// its content, from the beginning at first; only [`append`](Held::append) and [`cut`](Held::cut) change it.
#[derive(Debug)]
pub struct Held {
    pub(crate) path: PathBuf,
    pub(crate) file: File,
    pub(crate) end: u64,
    pub(crate) waited: Option<Waited>,
}

impl Held {
    /// `None` if the file is not there. If its folder is not there either, that is a failure.
    pub fn open(path: &Path, until: Instant) -> Result<Option<Held>, Failure> {
        or_absent(open(path, true, until))
    }

    /// The same for a file that cannot be opened for writing. `append` and `cut` fail then.
    pub fn open_to_read(path: &Path, until: Instant) -> Result<Option<Held>, Failure> {
        or_absent(open(path, false, until))
    }

    /// Where the next append begins: the length of the file when it was opened, and after that the end of the last
    /// append or cut that succeeded.
    pub fn end(&self) -> u64 {
        self.end
    }

    /// The last wait of the opening or of a read, given once: a read has no place for it in its answer.
    pub fn waited(&mut self) -> Option<Waited> {
        self.waited.take()
    }

    /// Flushes what the file has. If a process ended before its flush, what it wrote can be read, but a power loss can
    /// still take it away.
    pub fn flush(&mut self) -> Result<(), Failure> {
        let flushed = self.file.sync_all();
        flushed.map_err(|error| failure(&self.path, &error, None))
    }

    /// Writes behind the end and flushes, so that the bytes are on the disk when it returns. After an error a part of
    /// them can stand behind the end, or all of them: cut the file back to [`end`](Held::end) before the next append.
    /// A flush that failed is not repeated, because nobody can tell what a second one says about the first.
    pub fn append(&mut self, bytes: &[u8], until: Instant) -> Result<Option<Waited>, Failure> {
        let (written, waited) = retry(until, || {
            self.file.seek(SeekFrom::Start(self.end))?;
            self.file.write_all(bytes)
        });
        written
            .and_then(|()| self.file.sync_all())
            .map_err(|error| failure(&self.path, &error, waited))?;
        self.end += bytes.len() as u64;
        Ok(waited)
    }

    /// Cuts off what stands behind `end`, a place in the file, and flushes. After an error nobody can tell how long the
    /// file is: open it again and read it.
    pub fn cut(&mut self, end: u64) -> Result<(), Failure> {
        let cut = self.file.set_len(end);
        cut.map_err(|error| failure(&self.path, &error, None))?;
        self.flush()?;
        self.end = end;
        Ok(())
    }

    /// Puts a new file with `bytes` in the place of the one that is `held` and opens it: a partial file, a flush, a
    /// rename and another flush. With `keep`, which comes from [`kept_name`], the old file stays under that name.
    /// `path` always names a whole file, the old one or the new one.
    ///
    /// Without a file in `held` the new one is the first of its name. If there is one by then, nobody has read it, so it
    /// stays, and the error is 80.
    ///
    /// Afterwards `held` is the new file. The rename needs the old one closed. So after an error `held` is either as it
    /// was, or `None`: then open the file again and read it before you write.
    pub fn start(
        held: &mut Option<Held>,
        path: &Path,
        bytes: &[u8],
        keep: Option<&Path>,
        until: Instant,
    ) -> Result<Option<Waited>, Failure> {
        let (file, temp, waited) = write_partial(path, bytes, until)?;
        let renamed = put_in_place(held, &file, &temp, path, keep, until).map_err(|failure| {
            if !failure.replaced {
                let _ = fs::remove_file(&temp);
            }
            Failure {
                waited: failure.waited.or(waited),
                ..failure
            }
        })?;
        // Appends must not go through this handle: it shares deletion, so they could end in a file that is gone.
        drop(file);
        let new = open(path, true, until).map_err(|failure| Failure {
            replaced: true,
            ..failure
        })?;
        *held = Some(new);
        Ok(renamed.or(waited))
    }
}

/// The rename of a start anew: the old file gets its second name and is closed, and the partial file `temp` replaces it.
pub(crate) fn put_in_place(
    held: &mut Option<Held>,
    file: &File,
    temp: &Path,
    path: &Path,
    keep: Option<&Path>,
    until: Instant,
) -> Result<Option<Waited>, Failure> {
    if let Some(name) = keep {
        fs::hard_link(path, name).map_err(|error| failure(path, &error, None))?;
    }
    let new = held.take().is_none();
    let (renamed, waited) = retry(until, || {
        if new && fs::symlink_metadata(path).is_ok() {
            return Err(io::Error::from_raw_os_error(EXISTS));
        }
        fs::rename(temp, path)
    });
    renamed.map_err(|error| {
        if let Some(name) = keep {
            let _ = fs::remove_file(name);
        }
        failure(path, &error, waited)
    })?;
    // From here on the second name is the only one that the old file has.
    flush_name(file, path, waited)
}

/// A part that another program has locked is waited for like a file that it holds. Each read has its own `PATIENCE`.
impl Read for Held {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let (read, waited) = retry(Instant::now() + PATIENCE, || self.file.read(buffer));
        self.waited = waited.or(self.waited);
        read
    }
}

impl Seek for Held {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

fn open(path: &Path, write: bool, until: Instant) -> Result<Held, Failure> {
    let (opened, waited) = retry(until, || {
        let file = OpenOptions::new()
            .read(true)
            .write(write)
            .share_mode(READERS)
            .open(path)?;
        let end = file.metadata()?.len();
        Ok(Held {
            path: path.into(),
            file,
            end,
            waited: None,
        })
    });
    let held = opened.map_err(|error| failure(path, &error, waited))?;
    Ok(Held { waited, ..held })
}

/// ERROR_FILE_NOT_FOUND: a folder or a drive that is not there gives another error.
fn or_absent(opened: Result<Held, Failure>) -> Result<Option<Held>, Failure> {
    match opened {
        Ok(held) => Ok(Some(held)),
        Err(Failure { os_error: 2, .. }) => Ok(None),
        Err(failure) => Err(failure),
    }
}
