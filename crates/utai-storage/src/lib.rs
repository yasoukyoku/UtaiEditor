// SPDX-License-Identifier: GPL-3.0-or-later
//! File storage: three-outcome reads, atomic writes, a file that is appended to, quarantine of bad files, bounded retries
//! and the check of file names (ADR-0014 items 10 to 12, 14 and 16). docs/dev/storage.md says what holds on which file
//! system.
mod held;

pub use held::{Held, claim, kept_name};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read as _, Write as _},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

/// How long one operation waits, all its steps together, for files that another program holds.
pub const PATIENCE: Duration = Duration::from_secs(1);
const PAUSE: Duration = Duration::from_millis(20);
/// ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION. The first one also means a missing right or
/// a read-only file, but a rename reports a held target with it, so it cannot be left out.
const HELD: [i32; 3] = [5, 32, 33];
/// FILE_SHARE_READ and FILE_SHARE_DELETE: others may read and rename the file, but not write to it.
const NO_WRITER: u32 = 0x1 | 0x4;

/// A file was held and we waited: the number of tries, the whole time and the last OS error.
#[derive(Debug, Clone, Copy)]
pub struct Waited {
    pub tries: u32,
    pub time: Duration,
    pub os_error: i32,
}

/// What STORAGE_CANNOT_READ and STORAGE_CANNOT_WRITE need, and the wait if there was one.
#[derive(Debug)]
pub struct Failure {
    pub path: PathBuf,
    /// 0 if the error did not come from Windows.
    pub os_error: i32,
    pub waited: Option<Waited>,
    /// The file already has its new content and only the last flush failed, so that a power loss may undo the rename, or
    /// [`Held::start`] could not open it again. When it is false, the file is as it was, except after [`Held::append`]
    /// and [`Held::cut`], which say what they leave.
    pub replaced: bool,
}

fn failure(path: &Path, error: &io::Error, waited: Option<Waited>) -> Failure {
    Failure {
        path: path.into(),
        os_error: error.raw_os_error().unwrap_or(0),
        waited,
        replaced: false,
    }
}

/// Repeats a file call while Windows says that the file is held, until it ends otherwise or `until` has passed. The
/// call runs at least once. It sleeps between two tries, so it belongs on a thread that nothing else waits for.
pub fn retry<T>(
    until: Instant,
    mut call: impl FnMut() -> io::Result<T>,
) -> (io::Result<T>, Option<Waited>) {
    let begun = Instant::now();
    let mut waited: Option<Waited> = None;
    loop {
        let result = call();
        let now = Instant::now();
        if let Some(waited) = &mut waited {
            waited.tries += 1;
            waited.time = now - begun;
        }
        match result.as_ref().err().and_then(io::Error::raw_os_error) {
            Some(os_error) if HELD.contains(&os_error) && now < until => {
                let first = Waited {
                    tries: 1,
                    time: Duration::ZERO,
                    os_error,
                };
                waited.get_or_insert(first).os_error = os_error;
                thread::sleep(PAUSE.min(until - now));
            }
            _ => return (result, waited),
        }
    }
}

/// Refuses while somebody has the file open for writing: an editor that saves in place empties the file first, and what
/// is read then is neither the old nor the new content.
fn contents(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    OpenOptions::new()
        .read(true)
        .share_mode(NO_WRITER)
        .open(path)?
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The three outcomes of a read.
#[derive(Debug)]
pub enum Read {
    Found(Found),
    Absent(Slot),
    /// The file may be there and good. No right to write comes with it, so nothing can be written back over it.
    Unreadable(Failure),
}

/// The bytes of a file that could be read. Only a parser gets them.
#[derive(Debug)]
pub struct Found(Slot);

/// A file whose content is bad. Dropping it leaves the file as it is.
#[derive(Debug)]
pub struct Bad(Slot);

/// The right to write one file. It comes only from a file that is absent or whose content was read and parsed.
///
/// ```compile_fail
/// // The fields are private; `tests::a_slot_has_these_fields` holds the same line, which compiles inside the crate.
/// let slot = utai_storage::Slot { root: "a".into(), path: "a/b".into(), seen: None };
/// ```
#[derive(Debug)]
pub struct Slot {
    root: PathBuf,
    path: PathBuf,
    /// What the read found, `None` for an absent file.
    seen: Option<Vec<u8>>,
}

/// Why a file was not written or not set aside.
#[derive(Debug)]
pub enum NotWritten {
    /// The file is no longer what was read; nothing was done. Read it again.
    Changed,
    Failed(Failure),
}

/// Reads `root/file`. `root` is a folder that is there whenever its drive is, so a file that is not found is absent
/// only below a root that is: a drive that is gone gives the same error as a missing folder.
pub fn read(root: &Path, file: &str, until: Instant) -> Read {
    let path = root.join(file);
    let slot = |path, seen| Slot {
        root: root.into(),
        path,
        seen,
    };
    let (result, waited) = retry(until, || contents(&path));
    match result {
        Ok(bytes) => Read::Found(Found(slot(path, Some(bytes)))),
        Err(error) if error.kind() == io::ErrorKind::NotFound && root.is_dir() => {
            Read::Absent(slot(path, None))
        }
        Err(error) => Read::Unreadable(failure(&path, &error, waited)),
    }
}

impl Found {
    /// Gives the parser's value and the right to write, or its error and the bad file, without that right.
    pub fn parse<T, E>(
        self,
        parse: impl FnOnce(&[u8]) -> Result<T, E>,
    ) -> Result<(T, Slot), (E, Bad)> {
        match parse(self.0.seen.as_deref().unwrap_or_default()) {
            Ok(value) => Ok((value, self.0)),
            Err(error) => Err((error, Bad(self.0))),
        }
    }
}

impl Bad {
    /// Renames the file to `<name>.corrupt-<n>` with the first free number and gives that path; the content stays as it
    /// is, and the next read finds the file absent.
    pub fn set_aside(self, until: Instant) -> Result<PathBuf, NotWritten> {
        let path = &self.0.path;
        let mut number = 1;
        let aside = loop {
            let name = beside(path, &format!("corrupt-{number}"));
            // The empty file reserves the name, because a rename replaces whatever has it.
            match File::create_new(&name) {
                Ok(_) => break name,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && number < 1000 => {
                    number += 1;
                }
                Err(error) => return Err(NotWritten::Failed(failure(path, &error, None))),
            }
        };
        match self.0.rename(path, &aside, until) {
            Ok(_) => Ok(aside),
            Err(error) => {
                let _ = fs::remove_file(&aside);
                Err(error)
            }
        }
    }
}

impl Slot {
    /// Writes the whole file, or nothing if it is no longer what was read: missing folders below the root, then
    /// `<name>.utai-partial`, a flush, a rename over the file and another flush.
    pub fn write(self, bytes: &[u8], until: Instant) -> Result<Option<Waited>, NotWritten> {
        create_folders(&self.root, &self.path)
            .map_err(|error| NotWritten::Failed(failure(&self.path, &error, None)))?;
        let (file, temp, held) =
            write_partial(&self.path, bytes, until).map_err(NotWritten::Failed)?;
        match self.rename(&temp, &self.path, until) {
            Ok(waited) => {
                flush_name(&file, &self.path, waited.or(held)).map_err(NotWritten::Failed)
            }
            Err(error) => {
                // While the file is open nobody else can write to it, so this cannot be the file of a second writer.
                let _ = fs::remove_file(&temp);
                Err(error)
            }
        }
    }

    /// A rename from or to the file, if the file still is what was read. Every try looks again, because an edit fits
    /// into the wait between two tries. Between the look and the rename an edit can still be lost, but hardly ever.
    fn rename(&self, from: &Path, to: &Path, until: Instant) -> Result<Option<Waited>, NotWritten> {
        let (renamed, waited) = retry(until, || {
            let now = match contents(&self.path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                read => Some(read?),
            };
            if now != self.seen {
                return Ok(false);
            }
            fs::rename(from, to).map(|()| true)
        });
        match renamed {
            Ok(true) => Ok(waited),
            Ok(false) => Err(NotWritten::Changed),
            Err(error) => Err(NotWritten::Failed(failure(&self.path, &error, waited))),
        }
    }
}

/// `<name>.<end>`: the files that belong to a file lie beside it, so that a rename between them never copies.
fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(end);
    name.into()
}

/// One by one and only below the root: a root that is gone is an error, never a new folder.
fn create_folders(root: &Path, path: &Path) -> io::Result<()> {
    let below = path.strip_prefix(root).ok();
    let mut folder = root.to_owned();
    for part in below.and_then(Path::parent).into_iter().flatten() {
        folder.push(part);
        match fs::create_dir(&folder) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// The first steps of an atomic write: opens `<name>.utai-partial`, writes and flushes the content and gives the open
/// file, its path and the wait. When it fails, only the partial file of another program can be there.
fn write_partial(
    path: &Path,
    bytes: &[u8],
    until: Instant,
) -> Result<(File, PathBuf, Option<Waited>), Failure> {
    // One fixed name: a crash leaves at most this file, and the next write overwrites it.
    let temp = beside(path, "utai-partial");
    let (file, waited) = retry(until, || {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(NO_WRITER)
            .open(&temp)
    });
    let mut file = file.map_err(|error| failure(path, &error, waited))?;
    match file.write_all(bytes).and_then(|()| file.sync_all()) {
        Ok(()) => Ok((file, temp, waited)),
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(failure(path, &error, waited))
        }
    }
}

/// The last step of an atomic write whose content the caller wrote and flushed, whatever the target holds: renames
/// `temp` over `target`, then flushes `file`, the handle of `temp` that is still open. When it fails without having
/// replaced the target, `temp` is still there and belongs to the caller.
pub fn replace(
    file: &File,
    temp: &Path,
    target: &Path,
    until: Instant,
) -> Result<Option<Waited>, Failure> {
    let (renamed, waited) = retry(until, || fs::rename(temp, target));
    renamed.map_err(|error| failure(target, &error, waited))?;
    flush_name(file, target, waited)
}

/// The new name is metadata, which Windows keeps in its cache until the file is flushed once more.
fn flush_name(
    file: &File,
    target: &Path,
    waited: Option<Waited>,
) -> Result<Option<Waited>, Failure> {
    match file.sync_all() {
        Ok(()) => Ok(waited),
        Err(error) => Err(Failure {
            replaced: true,
            ..failure(target, &error, waited)
        }),
    }
}

/// Refuses a file name that Windows does not take as it stands, with the reason in English: a device, a stream of
/// another file, a dot or space at the end, which Windows drops, a character that is not allowed, or no name at all.
/// The rule is Microsoft's list, on the text alone: whether a device name with an extension opens the device depends on
/// the version of Windows, and on a new one the mistake would not show.
pub fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.ends_with([' ', '.']) {
        return Err("The file name is empty or ends with a space or a dot.");
    }
    if name.contains(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c)) {
        return Err("The file name has a character that Windows does not allow.");
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    // Windows takes the superscript digits one to three as digits here.
    let digits = "123456789\u{b9}\u{b2}\u{b3}";
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || port.is_some_and(|n| n.chars().count() == 1 && digits.contains(n))
    {
        return Err("The file name belongs to a device.");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
