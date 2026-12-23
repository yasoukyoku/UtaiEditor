// SPDX-License-Identifier: GPL-3.0-or-later
//! Which processes of the shell own an audio session (ADR-0015 item 11 gate 11). Windows lists the sessions of every
//! program; of the others nothing leaves this module.
use crate::{
    Error,
    processes::{self, CallError, Identity, Process},
    recorder::MtaGuard,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Duration,
};
use wasapi::{DeviceEnumerator, Direction, SessionState, WasapiError};

/// The pause between two looks.
const INTERVAL: Duration = Duration::from_millis(50);
/// How long one look may take.
const ANSWER: Duration = Duration::from_secs(5);

/// One session of one playback device.
#[derive(Clone, Copy, Debug)]
pub struct Session {
    /// Zero for the sounds of the system.
    pub pid: u32,
    /// Whether one of its streams runs.
    pub active: bool,
}

/// What the looks have shown.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub looks: u32,
    /// The looks that failed or could not say of an owner whether it is the shell's, and why the last of them did.
    pub failed: u32,
    pub error: Option<Error>,
    /// The processes of the shell that owned a session, and whether one of their sessions was active.
    pub owners: BTreeMap<Identity, bool>,
    /// Owners that had ended before anyone could say whose they were.
    pub unknown: u32,
    /// The owners in the last look: which process of the shell it is, or `None` for any other.
    known: BTreeMap<u32, Option<Identity>>,
}
impl Seen {
    /// Whether the shell has had a session in which a stream ran.
    pub fn heard(&self) -> bool {
        self.owners.values().any(|active| *active)
    }
    /// Adds one look. `list` gives the processes; it is asked only when a new pid owns a session.
    pub fn add(
        &mut self,
        shell: Identity,
        look: Result<Vec<Session>, Error>,
        list: impl FnOnce() -> Result<Vec<Process>, Error>,
    ) {
        match look.and_then(|sessions| self.sort(shell, &sessions, list)) {
            Ok(()) => self.looks += 1,
            Err(error) => {
                self.failed += 1;
                self.error = Some(error);
            }
        }
    }
    fn sort(
        &mut self,
        shell: Identity,
        sessions: &[Session],
        list: impl FnOnce() -> Result<Vec<Process>, Error>,
    ) -> Result<(), Error> {
        let pids: BTreeSet<u32> = sessions
            .iter()
            .map(|session| session.pid)
            .filter(|pid| *pid != 0)
            .collect();
        // Windows may give the pid of an owner that is gone to another process.
        self.known.retain(|pid, _| pids.contains(pid));
        let new: Vec<u32> = pids
            .into_iter()
            .filter(|pid| !self.known.contains_key(pid))
            .collect();
        let placed = if new.is_empty() {
            Ok(())
        } else {
            list().and_then(|list| self.place(shell, &new, &list))
        };
        // The owners that are known count in a look that fails for another one too.
        for session in sessions {
            if let Some(Some(owner)) = self.known.get(&session.pid) {
                *self.owners.entry(*owner).or_default() |= session.active;
            }
        }
        placed
    }
    /// Finds out whose the new owners are. One that cannot be placed now is asked for again by the next look.
    fn place(&mut self, shell: Identity, new: &[u32], list: &[Process]) -> Result<(), Error> {
        let tree = processes::tree(list, shell);
        let mut placed = Ok(());
        for pid in new {
            if let Some(error) = unread(list, &tree, *pid) {
                placed = Err(Error::os("audio sessions", error.call, error.number));
                continue;
            }
            if !list.iter().any(|process| process.pid == *pid) {
                self.unknown += 1;
            }
            let own = tree.iter().find(|process| process.pid == *pid).copied();
            self.known.insert(*pid, own);
        }
        placed
    }
}
/// Why nobody can say whether a process belongs to the shell: the chain of its parents leads to the shell over a process
/// whose start time was not read.
fn unread(list: &[Process], tree: &BTreeSet<Identity>, pid: u32) -> Option<CallError> {
    let mut error = None;
    let mut at = pid;
    // A chain has no more members than the list; pids that were used again could lead round in a circle.
    for _ in 0..=list.len() {
        if tree.iter().any(|process| process.pid == at) {
            return error;
        }
        let process = list.iter().find(|process| process.pid == at)?;
        error = error.or(process.start.err());
        at = process.parent;
    }
    None
}

/// The sessions of every active playback device. The calling thread must have joined COM.
fn look() -> Result<Vec<Session>, Error> {
    let failed = |call: &'static str| {
        move |error: WasapiError| match error {
            WasapiError::Windows(error) => Error::os("audio sessions", call, error.code().0 as u32),
            _ => Error::data("audio sessions", "an answer that the WASAPI wrapper knows"),
        }
    };
    let devices = DeviceEnumerator::new()
        .and_then(|all| all.get_device_collection(Direction::Render))
        .map_err(failed("IMMDeviceEnumerator"))?;
    let mut sessions = Vec::new();
    for device in &devices {
        let list = device
            .and_then(|device| device.get_iaudiosessionmanager())
            .and_then(|manager| manager.get_audiosessionenumerator())
            .map_err(failed("IAudioSessionManager2"))?;
        for session in &list {
            let read = session.and_then(|session| {
                Ok(Session {
                    pid: session.get_process_id()?,
                    active: session.get_state()? == SessionState::Active,
                })
            });
            sessions.push(read.map_err(failed("IAudioSessionControl2"))?);
        }
    }
    Ok(sessions)
}

/// Looks at the sessions from a thread of its own until it is finished or dropped.
pub struct Watch {
    stop: mpsc::Sender<()>,
    heard: Arc<AtomicBool>,
    seen: mpsc::Receiver<Seen>,
}
impl Watch {
    /// Gives the watch when its first look is over.
    pub fn start(shell: Identity) -> Result<Self, Error> {
        Self::with(shell, look, processes::snapshot)
    }
    /// A watch that gets the sessions from `look` and the processes from `list`, both called in its own thread.
    pub fn with(
        shell: Identity,
        mut look: impl FnMut() -> Result<Vec<Session>, Error> + Send + 'static,
        mut list: impl FnMut() -> Result<Vec<Process>, Error> + Send + 'static,
    ) -> Result<Self, Error> {
        let (stop, stopped) = mpsc::channel();
        let (first, looked) = mpsc::channel();
        let (send, seen) = mpsc::channel();
        let heard = Arc::new(AtomicBool::new(false));
        let tell = heard.clone();
        thread::Builder::new()
            .name("audio sessions".into())
            .spawn(move || {
                // Without it every look fails, and says so.
                let _mta = MtaGuard::join();
                let mut all = Seen::default();
                loop {
                    all.add(shell, look(), &mut list);
                    tell.store(all.heard(), Ordering::SeqCst);
                    let _ = first.send(());
                    if stopped.recv_timeout(INTERVAL) != Err(RecvTimeoutError::Timeout) {
                        break;
                    }
                }
                let _ = send.send(all);
            })
            .map_err(|error| {
                let number = error.raw_os_error().unwrap_or(0) as u32;
                Error::os("audio sessions", "CreateThread", number)
            })?;
        looked
            .recv_timeout(ANSWER)
            .map_err(|_| late("the first look"))?;
        Ok(Self { stop, heard, seen })
    }
    /// Whether a look so far has shown a session of the shell in which a stream ran.
    pub fn heard(&self) -> bool {
        self.heard.load(Ordering::SeqCst)
    }
    pub fn finish(self) -> Result<Seen, Error> {
        let _ = self.stop.send(());
        self.seen
            .recv_timeout(ANSWER)
            .map_err(|_| late("the end of the last look"))
    }
}
fn late(expected: &'static str) -> Error {
    Error::timeout("audio sessions", expected, ANSWER.as_millis() as u64)
}
