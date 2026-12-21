// SPDX-License-Identifier: GPL-3.0-or-later
//! The way of this process to the dump server: the address, a connection that is made at the start so that a crash finds
//! it open, and the rule for a server that restarts or hangs.
use crate::Channel;
use crate::connection::{Address, Connection, Deadline, DumpOutcome, Failed, start_winsock};
use std::ffi::OsStr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows_sys::Win32::{Networking::WinSock::INVALID_SOCKET, System::Threading::Sleep};

/// How long a crash or a panic waits for its dump, with every new try (provisional). A dump took 21 to 105 ms where it was
/// measured, and the server writes one after the other. A process that crashes must be gone before the guardian takes it
/// for one that hangs.
pub const DUMP_WAIT_MS: u32 = 5000;
/// How long a refused connection is tried again. The guardian makes a new server within this time after one that failed.
pub(crate) const CONNECT_WAIT_MS: u32 = 250;
const CONNECT_PAUSE_MS: u32 = 10;

pub(crate) struct Link {
    address: OnceLock<Address>,
    /// The connection that waits for a request, `INVALID_SOCKET` for none.
    waiting: AtomicUsize,
}

impl Link {
    pub(crate) const fn new() -> Self {
        Self {
            address: OnceLock::new(),
            waiting: AtomicUsize::new(INVALID_SOCKET),
        }
    }

    /// Keeps the path and connects. When nobody listens, a crash tries again. The first path of a process stays.
    pub(crate) fn open(&self, path: &OsStr) -> Channel {
        let address = match Address::new(path) {
            Ok(address) => address,
            Err(bytes) => {
                let path = path.to_string_lossy().into_owned();
                return Channel::BadPath { path, bytes };
            }
        };
        let connection = start_winsock().and_then(|()| {
            // From here on a crash can ask for its dump.
            Connection::open(self.address.get_or_init(|| address))
        });
        match connection {
            Ok(connection) => {
                self.put(connection);
                Channel::Connected
            }
            Err(Failed { call, os_error }) => Channel::Refused { call, os_error },
        }
    }

    /// Where the server is, for a request over another connection. `None`: this process has no server.
    pub(crate) fn address(&self) -> Option<&Address> {
        self.address.get()
    }

    /// Asks for a dump over the waiting connection. Runs inside a crash: no allocation, no lock, no text.
    pub(crate) fn request(&self, frame: &[u8], wait_ms: u32) -> DumpOutcome {
        let Some(address) = self.address() else {
            return DumpOutcome::NoChannel;
        };
        let waiting = Connection::from_raw(self.waiting.swap(INVALID_SOCKET, Ordering::AcqRel));
        // After an answer the socket stays open: the process ends now, and closing goes through the heap, which may be
        // what is damaged.
        ask(address, waiting, frame, wait_ms, |connection| {
            connection.into_raw();
        })
    }

    fn put(&self, connection: Connection) {
        let raw = connection.into_raw();
        drop(Connection::from_raw(
            self.waiting.swap(raw, Ordering::AcqRel),
        ));
    }
}

/// Sends the frame and waits for the answer, at most `wait_ms` for everything.
///
/// A connection that breaks is replaced once, and the frame is sent again: the server restarted. After a time limit there
/// is no second try, because the server has the request. Every connection serves one request: one that broke or timed out
/// is closed, so that no later request reads the answer of an earlier one, and `answered` gets one that did its work.
pub(crate) fn ask(
    address: &Address,
    mut waiting: Option<Connection>,
    frame: &[u8],
    wait_ms: u32,
    answered: impl FnOnce(Connection),
) -> DumpOutcome {
    let limit = Deadline::new(wait_ms);
    for again in [false, true] {
        if again {
            // The server that ends closes its connections first and listens for a moment more. A connection made in that
            // moment would end with it.
            pause();
        }
        let Some(connection) = waiting
            .take()
            .or_else(|| connect(address, &limit, CONNECT_WAIT_MS))
        else {
            return DumpOutcome::ConnectionLost;
        };
        match connection.exchange(frame, &limit) {
            DumpOutcome::Acknowledged => {
                answered(connection);
                return DumpOutcome::Acknowledged;
            }
            DumpOutcome::ConnectionLost => {}
            outcome => return outcome,
        }
    }
    DumpOutcome::ConnectionLost
}

/// Connects, and tries a refused connection again for `patience_ms`, but never beyond `limit`.
fn connect(address: &Address, limit: &Deadline, patience_ms: u32) -> Option<Connection> {
    repeat(limit, patience_ms, || Connection::open(address).ok())
}

/// Tries until it works, with a pause after each try, for `patience_ms`, but never beyond `limit`.
fn repeat<T>(
    limit: &Deadline,
    patience_ms: u32,
    mut attempt: impl FnMut() -> Option<T>,
) -> Option<T> {
    let patience = Deadline::new(patience_ms);
    loop {
        if let Some(done) = attempt() {
            return Some(done);
        }
        if patience.left_ms().min(limit.left_ms()) <= CONNECT_PAUSE_MS {
            return None;
        }
        pause();
    }
}

fn pause() {
    // SAFETY: The call has no conditions.
    unsafe { Sleep(CONNECT_PAUSE_MS) };
}

#[cfg(test)]
mod tests;
