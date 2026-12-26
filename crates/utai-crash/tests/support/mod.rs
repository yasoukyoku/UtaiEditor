// SPDX-License-Identifier: GPL-3.0-or-later
//! A dump server for the tests: minidumper's own, on a thread, with answers that the test chooses.
#![allow(dead_code)] // Every test program uses a part of it.
use minidumper::{Error, LoopAction, MinidumpBinary, Server, ServerHandler, SocketName};
use std::{
    fs::{self, File, OpenOptions},
    io,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    path::{Path, PathBuf},
    process,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_crash_format::{
    ANNOUNCEMENT_MESSAGE_KIND, Announcement, DUMP_SUFFIX, SOCKET_PATH_MAX_BYTES, stem,
};

/// Whatever a test waits for ends within this time, or the test fails. It is for a hang and decides nothing else, however
/// busy the machine is (docs/dev/ci.md).
pub const DEADLINE: Duration = Duration::from_secs(90);

/// Does the work on a thread of its own. Work that hangs fails the test and not the whole run.
#[track_caller]
pub fn within_deadline<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(work());
    });
    match receiver.recv_timeout(DEADLINE) {
        Ok(value) => value,
        Err(RecvTimeoutError::Disconnected) => match worker.join() {
            Err(payload) => resume_unwind(payload),
            Ok(()) => unreachable!("the work sent its value"),
        },
        Err(RecvTimeoutError::Timeout) => panic!("the work did not end within {DEADLINE:?}"),
    }
}

/// A path for a socket in the folder that no other test uses.
pub fn socket_path(folder: &Path) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        "uc{}-{}.s",
        process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let path = folder.join(name).into_os_string().into_string().unwrap();
    assert!(
        path.len() <= SOCKET_PATH_MAX_BYTES,
        "{path} has {} bytes, but a socket's path has room for {SOCKET_PATH_MAX_BYTES}: use a shorter folder",
        path.len()
    );
    // Only a process that failed and had the same number can have left a file there.
    let _ = fs::remove_file(&path);
    path
}

/// What the server does with a request.
#[derive(Clone, Copy, Debug)]
pub enum Answer {
    /// Writes the dump.
    Dump,
    /// Writes none and acknowledges all the same, as minidumper does when a dump fails.
    NoDump,
    /// The same after some time.
    NoDumpAfter(Duration),
    /// The same as soon as the test sets this.
    NoDumpOnce(&'static AtomicBool),
    /// Ends without an answer, and a new server takes its place.
    Restart,
}

/// What reached the server.
#[derive(Default)]
pub struct Seen {
    /// The announcements with their texts.
    pub announced: Vec<(Announcement, String)>,
    pub requests: usize,
    /// The dumps that minidumper wrote.
    pub dumps: Vec<PathBuf>,
    /// What minidumper said about the dumps that it could not write.
    pub failed: Vec<String>,
}

pub struct TestServer {
    pub path: String,
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestServer {
    /// Listens in `folder`, where the dumps go as well. The first request gets the first answer; there is none for a
    /// request that the test did not foresee.
    pub fn start(folder: &Path, answers: &[Answer]) -> Self {
        Self::start_at(socket_path(folder), folder, answers)
    }

    pub fn start_at(path: String, folder: &Path, answers: &[Answer]) -> Self {
        let handler = Handler {
            folder: folder.to_owned(),
            answers: answers.into(),
            seen: Arc::default(),
        };
        let seen = Arc::clone(&handler.seen);
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, listens) = mpsc::channel();
        let thread = thread::spawn({
            let (path, stop) = (path.clone(), Arc::clone(&stop));
            move || {
                loop {
                    let mut server = Server::with_name(SocketName::path(&path)).unwrap();
                    let _ = ready.send(());
                    let handler = Box::new(handler.clone());
                    match catch_unwind(AssertUnwindSafe(|| server.run(handler, &stop, None))) {
                        Ok(end) => return end.unwrap(),
                        Err(payload) if payload.is::<Restarted>() => {}
                        Err(payload) => resume_unwind(payload),
                    }
                }
            }
        });
        listens
            .recv_timeout(DEADLINE)
            .expect("the server does not listen");
        Self {
            path,
            seen,
            stop,
            thread: Some(thread),
        }
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        lock(&self.seen)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let Some(thread) = self.thread.take().filter(|_| !thread::panicking()) else {
            return;
        };
        if let Err(payload) = within_deadline(move || thread.join()) {
            resume_unwind(payload);
        }
    }
}

/// Unwinds out of minidumper's server, which has no other way to end before it answers.
struct Restarted;

#[derive(Clone)]
struct Handler {
    folder: PathBuf,
    answers: Arc<[Answer]>,
    seen: Arc<Mutex<Seen>>,
}

fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ServerHandler for Handler {
    fn create_minidump_file(&self) -> io::Result<(File, PathBuf)> {
        let (number, announced) = {
            let mut seen = lock(&self.seen);
            seen.requests += 1;
            (seen.requests - 1, seen.announced.last().map(|last| last.0))
        };
        match self.answers.get(number) {
            Some(Answer::Dump) => {
                let last = announced.expect("a request without an announcement");
                let path = self
                    .folder
                    .join(stem("test", last.request_time, last.pid) + DUMP_SUFFIX);
                let file = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(&path)?;
                return Ok((file, path));
            }
            Some(Answer::NoDump) => {}
            Some(Answer::NoDumpAfter(time)) => thread::sleep(*time),
            Some(Answer::NoDumpOnce(told)) => {
                // A client waits for some seconds only.
                let begun = Instant::now();
                while !told.load(Ordering::Acquire) && begun.elapsed() < DEADLINE {
                    thread::sleep(Duration::from_millis(5));
                }
            }
            Some(Answer::Restart) => {
                // In the middle of its work, and not in the moment in which the client begins to wait: Windows now and
                // then does not wake a wait that began just then (docs/dev/crash-capture.md).
                thread::sleep(Duration::from_millis(20));
                resume_unwind(Box::new(Restarted));
            }
            None => panic!("request {number} was not foreseen"),
        }
        Err(io::Error::other("the test wants no dump"))
    }

    fn on_minidump_created(&self, result: Result<MinidumpBinary, Error>) -> LoopAction {
        let mut seen = lock(&self.seen);
        match result {
            Ok(dump) => seen.dumps.push(dump.path),
            Err(error) => seen.failed.push(error.to_string()),
        }
        LoopAction::Continue
    }

    fn on_message(&self, kind: u32, buffer: Vec<u8>) {
        assert_eq!(kind, ANNOUNCEMENT_MESSAGE_KIND);
        let announcement = Announcement::decode(&buffer).unwrap();
        lock(&self.seen).announced.push(announcement);
    }
}
