// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Error, Result};
use std::{
    io, mem,
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::ERROR_NO_MORE_ITEMS,
    System::{Diagnostics::ProcessSnapshotting::*, Threading::GetCurrentProcess},
};

/// These calls return their error instead of leaving it for `GetLastError`.
fn done(code: u32, call: &'static str) -> Result<()> {
    match code {
        0 => Ok(()),
        code => Err(Error::io(call, io::Error::from_raw_os_error(code as i32))),
    }
}
/// What Windows noted of a process at one instant.
pub struct Snapshot(HPSS);
impl Snapshot {
    /// Its threads and nothing else, which takes less than a millisecond.
    pub fn of_the_threads(process: &OwnedHandle) -> Result<Self> {
        let mut snapshot = ptr::null_mut();
        // SAFETY: The process handle is held, no contexts are asked for, and the output is live.
        let code = unsafe {
            PssCaptureSnapshot(
                process.as_raw_handle(),
                PSS_CAPTURE_THREADS,
                0,
                &mut snapshot,
            )
        };
        done(code, "PssCaptureSnapshot threads")?;
        Ok(Self(snapshot))
    }
    /// Whether the process has threads and somebody holds each of them.
    pub fn is_suspended(&self) -> Result<bool> {
        /// Only a marker that Windows has created.
        struct Marker(HPSSWALK);
        impl Drop for Marker {
            fn drop(&mut self) {
                // SAFETY: This marker was created once and is freed once.
                unsafe { PssWalkMarkerFree(self.0) };
            }
        }
        let mut created = ptr::null_mut();
        // SAFETY: Without an allocator Windows uses its own, and the output is live.
        done(
            unsafe { PssWalkMarkerCreate(ptr::null(), &mut created) },
            "PssWalkMarkerCreate",
        )?;
        let marker = Marker(created);
        let mut suspended = false;
        loop {
            let mut thread = PSS_THREAD_ENTRY::default();
            // SAFETY: Snapshot and marker are live, and the buffer has the type of this kind of walk.
            let code = unsafe {
                PssWalkSnapshot(
                    self.0,
                    PSS_WALK_THREADS,
                    marker.0,
                    (&raw mut thread).cast(),
                    mem::size_of_val(&thread) as u32,
                )
            };
            if code == ERROR_NO_MORE_ITEMS {
                return Ok(suspended);
            }
            done(code, "PssWalkSnapshot threads")?;
            if thread.Flags & PSS_THREAD_FLAGS_TERMINATED != 0 {
                continue;
            }
            if thread.SuspendCount == 0 {
                return Ok(false);
            }
            suspended = true;
        }
    }
}
impl Drop for Snapshot {
    fn drop(&mut self) {
        // SAFETY: This process made the snapshot and frees it once.
        unsafe { PssFreeSnapshot(GetCurrentProcess(), self.0) };
    }
}
