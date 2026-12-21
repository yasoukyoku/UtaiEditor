// SPDX-License-Identifier: GPL-3.0-or-later
//! What keeps the main thread of a connected process from its next heartbeat. The other threads run on.
use crate::{crash::announce, idle};
use std::{fmt, hint, io, ptr};
use windows_sys::Win32::{Foundation::RtlNtStatusToDosError, System::Threading::Sleep};

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    /// `state` and `cookie` belong to the caller. Without a flag the call waits for the lock.
    fn LdrLockLoaderLock(flags: u32, state: *mut u32, cookie: *mut usize) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hang {
    /// Computes and never comes back.
    BusyLoop,
    /// Waits for ever with the loader lock, so that no thread of the process can start or end in order any more.
    HoldLock,
    /// Is in one call of Windows for this many milliseconds and then goes on.
    LongNativeCall(u32),
}

/// The words of the command line.
impl fmt::Display for Hang {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BusyLoop => f.write_str("busyLoop"),
            Self::HoldLock => f.write_str("holdLock"),
            Self::LongNativeCall(time) => write!(f, "longNativeCall {time}"),
        }
    }
}

impl Hang {
    /// Says which thread hangs, once it holds what it should hold.
    pub fn run(self) -> io::Result<()> {
        if self == Self::HoldLock {
            lock_loader()?;
        }
        announce(&self);
        match self {
            Self::BusyLoop => loop {
                hint::spin_loop();
            },
            Self::HoldLock => idle(),
            // SAFETY: The call has no conditions.
            Self::LongNativeCall(time) => unsafe { Sleep(time) },
        }
        Ok(())
    }
}

/// Takes the loader lock for this thread and gives what would release it.
fn lock_loader() -> io::Result<usize> {
    let mut cookie = 0;
    // SAFETY: Nobody asks for the state, which only a call with a flag needs, and the cookie is writable.
    let status = unsafe { LdrLockLoaderLock(0, ptr::null_mut(), &mut cookie) };
    if status < 0 {
        // SAFETY: The call has no conditions.
        let error = unsafe { RtlNtStatusToDosError(status) };
        return Err(io::Error::from_raw_os_error(error.cast_signed()));
    }
    Ok(cookie)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};

    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn LdrUnlockLoaderLock(flags: u32, cookie: usize) -> i32;
    }
    const TRY_ONLY: u32 = 2;
    const NOT_ACQUIRED: u32 = 2;

    #[test]
    fn nobody_else_gets_the_loader_lock() {
        let (runs, running) = mpsc::channel();
        let (locked, wait) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let other = thread::spawn(move || {
            runs.send(()).unwrap();
            wait.recv().unwrap();
            let (mut state, mut cookie) = (0, 0);
            // SAFETY: Both places are writable, and this thread releases what it got.
            let status = unsafe {
                let status = LdrLockLoaderLock(TRY_ONLY, &mut state, &mut cookie);
                if state != NOT_ACQUIRED {
                    LdrUnlockLoaderLock(0, cookie);
                }
                status
            };
            answer.send((status, state)).unwrap();
        });
        // A thread needs the lock itself to start.
        running.recv_timeout(Duration::from_secs(20)).unwrap();
        let cookie = lock_loader().unwrap();
        locked.send(()).unwrap();
        let other_got = answers.recv_timeout(Duration::from_secs(20));
        // SAFETY: This thread took the lock and got the cookie for it.
        assert_eq!(unsafe { LdrUnlockLoaderLock(0, cookie) }, 0);
        assert_eq!(other_got, Ok((0, NOT_ACQUIRED)));
        other.join().unwrap();
    }
}
