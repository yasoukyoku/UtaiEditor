// SPDX-License-Identifier: GPL-3.0-or-later
//! The files in `recovery/` below the data root.
use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Seek},
    path::{Path, PathBuf},
    time::Instant,
};
use utai_storage::{Failure, Held, Waited, retry};

const LOCK: &str = r"recovery\lock";
const JOURNAL: &str = r"recovery\document.utai-journal";
const MARK: &str = r"recovery\replay.mark";

/// What the journal thread does with its files. A test puts a slow or failing disk in the place of [`Files`].
pub(crate) trait Store: Send + 'static {
    /// The journal.
    fn path(&self) -> &Path;
    /// Closes the journal, gives the lock back and takes it again. Who does not have it leaves the folder alone.
    fn claim(&mut self, until: Instant) -> Result<(), Failure>;
    fn has_lock(&self) -> bool;
    /// Opens the journal, to append to it or only to read it, and says whether there is one.
    fn open(&mut self, write: bool, until: Instant) -> Result<bool, Failure>;
    /// Closes the journal and keeps the lock.
    fn close(&mut self);
    /// Where the next append begins; nothing while the journal is not open.
    fn end(&self) -> Option<u64>;
    fn content(&mut self) -> impl Read + Seek;
    /// The last wait of the opening or of a read that nobody has asked for yet.
    fn waited(&mut self) -> Option<Waited>;
    fn flush(&mut self) -> Result<(), Failure>;
    /// After an error a part of the bytes can stand behind the end, or all of them.
    fn append(&mut self, bytes: &[u8], until: Instant) -> Result<Option<Waited>, Failure>;
    fn cut(&mut self, end: u64) -> Result<(), Failure>;
    /// Writes a file beside the journal, under a free name, and leaves the journal alone. After an error
    /// `Failure::replaced` says whether the whole file is there.
    fn keep(
        &mut self,
        name: &Path,
        bytes: &[u8],
        until: Instant,
    ) -> Result<Option<Waited>, Failure>;
    /// Puts a new journal in the place of the old one, which keeps the name `keep` if one is given. After an error the
    /// journal can be closed, and `Failure::replaced` says whether the new one is there.
    fn start(
        &mut self,
        bytes: &[u8],
        keep: Option<&Path>,
        until: Instant,
    ) -> Result<Option<Waited>, Failure>;
    /// What the last opening wrote of how far it got ([`super::mark`]), if there is something that can be read.
    fn mark(&self) -> Option<Vec<u8>>;
    /// Begins a new one, which is empty.
    fn begin_mark(&mut self) -> io::Result<File>;
    fn remove_mark(&mut self, until: Instant) -> io::Result<()>;
}

pub(crate) struct Files {
    root: PathBuf,
    path: PathBuf,
    /// Before the lock, because fields are dropped in this order: who gets the lock must not meet our open journal.
    journal: Option<Held>,
    lock: Option<File>,
}

impl Files {
    /// Touches nothing yet. The folder below the data root is made with the lock, the data root never.
    pub fn new(data_root: PathBuf) -> Self {
        Self {
            path: data_root.join(JOURNAL),
            root: data_root,
            journal: None,
            lock: None,
        }
    }
    fn journal(&mut self) -> &mut Held {
        self.journal.as_mut().expect("the journal is open")
    }
}

impl Store for Files {
    fn path(&self) -> &Path {
        &self.path
    }
    fn claim(&mut self, until: Instant) -> Result<(), Failure> {
        self.close();
        drop(self.lock.take());
        self.lock = Some(utai_storage::claim(&self.root, LOCK, until)?);
        Ok(())
    }
    fn has_lock(&self) -> bool {
        self.lock.is_some()
    }
    fn open(&mut self, write: bool, until: Instant) -> Result<bool, Failure> {
        let open = if write {
            Held::open
        } else {
            Held::open_to_read
        };
        self.journal = open(&self.path, until)?;
        Ok(self.journal.is_some())
    }
    fn close(&mut self) {
        self.journal = None;
    }
    fn end(&self) -> Option<u64> {
        self.journal.as_ref().map(Held::end)
    }
    fn content(&mut self) -> impl Read + Seek {
        self.journal()
    }
    fn waited(&mut self) -> Option<Waited> {
        self.journal().waited()
    }
    fn flush(&mut self) -> Result<(), Failure> {
        self.journal().flush()
    }
    fn append(&mut self, bytes: &[u8], until: Instant) -> Result<Option<Waited>, Failure> {
        self.journal().append(bytes, until)
    }
    fn cut(&mut self, end: u64) -> Result<(), Failure> {
        self.journal().cut(end)
    }
    fn keep(
        &mut self,
        name: &Path,
        bytes: &[u8],
        until: Instant,
    ) -> Result<Option<Waited>, Failure> {
        Held::start(&mut None, name, bytes, None, until)
    }
    fn start(
        &mut self,
        bytes: &[u8],
        keep: Option<&Path>,
        until: Instant,
    ) -> Result<Option<Waited>, Failure> {
        Held::start(&mut self.journal, &self.path, bytes, keep, until)
    }
    fn mark(&self) -> Option<Vec<u8>> {
        // Of a file that is something else no more than what shows that.
        const MORE_THAN_A_MARK: u64 = 100;
        let mut mark = Vec::new();
        let file = File::open(self.root.join(MARK)).ok()?;
        file.take(MORE_THAN_A_MARK).read_to_end(&mut mark).ok()?;
        Some(mark)
    }
    fn begin_mark(&mut self) -> io::Result<File> {
        File::create(self.root.join(MARK))
    }
    fn remove_mark(&mut self, until: Instant) -> io::Result<()> {
        // Without the lock it can be that of another core.
        if !self.has_lock() {
            return Ok(());
        }
        let mark = self.root.join(MARK);
        match retry(until, || fs::remove_file(&mark)).0 {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }
}
