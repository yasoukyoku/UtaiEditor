// SPDX-License-Identifier: GPL-3.0-or-later
//! The client end of the guardian's dump server, an AF_UNIX socket.
//!
//! minidumper has a client of its own, which waits for an answer without a limit, also when it is dropped. A server that
//! hangs would keep a crashed process for ever, so this one speaks the few bytes itself (`utai_crash_format`). The tests
//! run it against minidumper's server.
use std::{ffi::OsStr, ptr::null_mut, sync::OnceLock};
use utai_crash_format::{ACKNOWLEDGEMENT_BYTES, SOCKET_PATH_MAX_BYTES, is_acknowledgement};
use windows_sys::Win32::{
    Foundation::{GetLastError, HANDLE_FLAG_INHERIT, SetHandleInformation},
    Networking::WinSock::{
        AF_UNIX, FD_SET, INVALID_SOCKET, SOCK_STREAM, SOCKADDR_UN, SOCKET, TIMEVAL, WSADATA,
        WSAECONNREFUSED, WSAEINVAL, WSAENAMETOOLONG, WSAGetLastError, WSAStartup, closesocket,
        connect, recv, select, send, socket,
    },
    System::SystemInformation::GetTickCount64,
};

/// What became of a request for a dump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DumpOutcome {
    /// The server dealt with the request. That is no proof of a dump: it answers in the same way when the dump failed.
    Acknowledged,
    /// No answer came in time. The server may still write the dump.
    TimedOut,
    /// Nobody listens, or the connection broke, also a second time.
    ConnectionLost,
    /// This process has no dump server.
    NoChannel,
}

impl DumpOutcome {
    /// The name in the log.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Acknowledged => "acknowledged",
            Self::TimedOut => "timedOut",
            Self::ConnectionLost => "connectionLost",
            Self::NoChannel => "noChannel",
        }
    }
}

/// What stands behind the path of a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    /// A server listens there.
    Live,
    /// Nobody listens: there is no file, or a server that ended left it.
    Refused,
    /// Another error of Winsock.
    Other(i32),
}

/// A call of Windows that failed on the way to the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Failed {
    pub(crate) call: &'static str,
    pub(crate) os_error: i32,
}

impl Failed {
    /// For a call of Winsock that failed just now.
    fn now(call: &'static str) -> Self {
        Self {
            call,
            os_error: last_error(),
        }
    }
}

/// A connection to the dump server, for one request: the server closes it after its answer, and an answer that came too
/// late for one request would be taken for that of the next.
#[derive(Debug)]
pub struct Connection(SOCKET);

impl Connection {
    /// Connects to the server at `path`. The error is one of Winsock.
    pub fn connect(path: &OsStr) -> Result<Self, i32> {
        let address = Address::new(path).map_err(|bytes| {
            if bytes > SOCKET_PATH_MAX_BYTES {
                WSAENAMETOOLONG
            } else {
                WSAEINVAL
            }
        })?;
        start_winsock()
            .and_then(|()| Self::open(&address))
            .map_err(|failed| failed.os_error)
    }

    /// Sends the frame and waits at most `wait_ms` for the answer.
    pub fn request(self, frame: &[u8], wait_ms: u32) -> DumpOutcome {
        self.exchange(frame, &Deadline::new(wait_ms))
    }

    /// Whether a server listens at `path`. It takes the connection and sees it close.
    pub fn probe(path: &OsStr) -> Probe {
        match Self::connect(path) {
            Ok(_) => Probe::Live,
            Err(WSAECONNREFUSED) => Probe::Refused,
            Err(error) => Probe::Other(error),
        }
    }

    /// One try to connect. Runs inside a crash, so it does not start Winsock. A server that is busy does not hold it up.
    pub(crate) fn open(address: &Address) -> Result<Self, Failed> {
        // SAFETY: The call takes no pointer.
        let raw = unsafe { socket(AF_UNIX.into(), SOCK_STREAM, 0) };
        if raw == INVALID_SOCKET {
            return Err(Failed::now("socket"));
        }
        let connection = Self(raw);
        // A child that inherited the socket would keep the connection open after the end of this process.
        // SAFETY: A socket is a handle, and this one is open.
        if unsafe { SetHandleInformation(raw as _, HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(Failed {
                call: "SetHandleInformation",
                // SAFETY: The call has no conditions.
                os_error: unsafe { GetLastError() } as i32,
            });
        }
        // SAFETY: The address is a whole SOCKADDR_UN, whose size is passed.
        let failed = unsafe {
            connect(
                raw,
                (&raw const address.0).cast(),
                size_of::<SOCKADDR_UN>() as i32,
            )
        };
        if failed != 0 {
            return Err(Failed::now("connect"));
        }
        Ok(connection)
    }

    /// Runs inside a crash. Sending does not wait: the socket is new and has room for the largest frame.
    pub(crate) fn exchange(&self, frame: &[u8], limit: &Deadline) -> DumpOutcome {
        let Ok(length) = i32::try_from(frame.len()) else {
            return DumpOutcome::ConnectionLost;
        };
        // SAFETY: The pointer and the length are those of the slice.
        if unsafe { send(self.0, frame.as_ptr(), length, 0) } != length {
            return DumpOutcome::ConnectionLost;
        }
        let mut answer = [0; ACKNOWLEDGEMENT_BYTES];
        let mut filled = 0;
        while let Some(room) = answer.get_mut(filled..).filter(|room| !room.is_empty()) {
            // Every wait gets what is left.
            match self.wait(limit.left_ms()) {
                1 => {}
                0 => return DumpOutcome::TimedOut,
                _ => return DumpOutcome::ConnectionLost,
            }
            // SAFETY: The pointer and the length are those of the slice.
            let got = unsafe { recv(self.0, room.as_mut_ptr(), room.len() as i32, 0) };
            match usize::try_from(got) {
                Ok(0) | Err(_) => return DumpOutcome::ConnectionLost,
                Ok(bytes) => filled += bytes,
            }
        }
        if is_acknowledgement(&answer) {
            DumpOutcome::Acknowledged
        } else {
            DumpOutcome::ConnectionLost
        }
    }

    /// Waits until `recv` has something to give, which can also be the end of the connection. As `select`: 0 when the time
    /// is over, 1 when there is something, negative for an error.
    ///
    /// It must not be `recv` that waits. Windows now and then does not wake a `recv` that began in the moment in which the
    /// other end closed, and it would wait for its whole limit. This happened in 5 of 19,018 runs, and in none of 19,017
    /// with `select`. The limit of a `recv` is also set with `setsockopt`, which uses the heap of the process.
    fn wait(&self, ms: u32) -> i32 {
        let mut ready = FD_SET {
            fd_count: 1,
            fd_array: [self.0; 64],
        };
        let time = TIMEVAL {
            tv_sec: (ms / 1000).cast_signed(),
            tv_usec: (ms % 1000 * 1000).cast_signed(),
        };
        // SAFETY: The set and the time are live, and the set has as many sockets as it says.
        unsafe { select(0, &mut ready, null_mut(), null_mut(), &time) }
    }

    /// Hands the socket over. Whoever takes it closes it, or leaves that to the end of the process.
    pub(crate) fn into_raw(self) -> SOCKET {
        let raw = self.0;
        std::mem::forget(self);
        raw
    }

    /// Takes a socket back that [`Connection::into_raw`] gave out.
    pub(crate) fn from_raw(raw: SOCKET) -> Option<Self> {
        (raw != INVALID_SOCKET).then_some(Self(raw))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: The socket is open and belongs to this value.
        unsafe { closesocket(self.0) };
    }
}

/// The path of a socket as Winsock takes it.
pub(crate) struct Address(SOCKADDR_UN);

impl Address {
    /// The error is the length in bytes of a path that cannot name the server's socket: longer than minidumper takes,
    /// empty, not Unicode or with a NUL.
    pub(crate) fn new(path: &OsStr) -> Result<Self, usize> {
        let bytes = path.as_encoded_bytes();
        let fits = (1..=SOCKET_PATH_MAX_BYTES).contains(&bytes.len());
        if !fits || bytes.contains(&0) || path.to_str().is_none() {
            return Err(bytes.len());
        }
        let mut address = SOCKADDR_UN {
            sun_family: AF_UNIX,
            ..Default::default()
        };
        for (place, byte) in address.sun_path.iter_mut().zip(bytes) {
            *place = byte.cast_signed();
        }
        Ok(Self(address))
    }
}

/// A limit for several waits together. Its clock takes no system call and moves in steps of up to 16 ms.
pub(crate) struct Deadline {
    begin: u64,
    limit_ms: u32,
}

impl Deadline {
    pub(crate) fn new(limit_ms: u32) -> Self {
        Self {
            begin: ticks(),
            limit_ms,
        }
    }

    pub(crate) fn left_ms(&self) -> u32 {
        let gone = u32::try_from(ticks().saturating_sub(self.begin)).unwrap_or(u32::MAX);
        self.limit_ms.saturating_sub(gone)
    }
}

fn ticks() -> u64 {
    // SAFETY: The call has no conditions.
    unsafe { GetTickCount64() }
}

fn last_error() -> i32 {
    // SAFETY: The call has no conditions.
    unsafe { WSAGetLastError() }
}

/// Starts Winsock once for the process and leaves it running, as the standard library does for its own sockets.
pub(crate) fn start_winsock() -> Result<(), Failed> {
    static STARTED: OnceLock<i32> = OnceLock::new();
    let os_error = *STARTED.get_or_init(|| {
        let mut data = WSADATA::default();
        // SAFETY: The structure is live and writable.
        unsafe { WSAStartup(0x0202, &mut data) }
    });
    if os_error == 0 {
        Ok(())
    } else {
        Err(Failed {
            call: "WSAStartup",
            os_error,
        })
    }
}

#[cfg(test)]
mod tests;
