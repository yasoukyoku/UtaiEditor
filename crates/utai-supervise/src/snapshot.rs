// SPDX-License-Identifier: GPL-3.0-or-later
//! What Windows notes of a process at one instant, and the dump that is made of it.
use crate::{Error, Result};
use std::{
    ffi::c_void,
    fs::File,
    io, mem,
    os::windows::io::{AsRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_NO_MORE_ITEMS, S_FALSE},
        System::{
            Diagnostics::{Debug::*, ProcessSnapshotting::*},
            Threading::GetCurrentProcess,
        },
    },
    core::BOOL,
};

/// The memory as a clone, the threads with their registers, and the handles with their names, which show who holds a lock.
const FOR_A_DUMP: PSS_CAPTURE_FLAGS = PSS_CAPTURE_VA_CLONE
    | PSS_CAPTURE_THREADS
    | PSS_CAPTURE_THREAD_CONTEXT
    | PSS_CAPTURE_HANDLES
    | PSS_CAPTURE_HANDLE_NAME_INFORMATION
    | PSS_CAPTURE_HANDLE_BASIC_INFORMATION
    | PSS_CAPTURE_HANDLE_TYPE_SPECIFIC_INFORMATION;
/// The stacks and what the snapshot has beside them. The rest of the memory is left out, also the data of the process
/// and its threads (`MiniDumpWithProcessThreadData`), which holds the command line: a dump that a user may send must not
/// carry what the process was started with.
const DUMP: MINIDUMP_TYPE =
    MiniDumpWithHandleData | MiniDumpWithUnloadedModules | MiniDumpWithThreadInfo;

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
    /// Everything for a dump. Until it is dropped, the clone is one more process in the job of this one.
    fn for_a_dump(process: &OwnedHandle) -> Result<Self> {
        let mut snapshot = ptr::null_mut();
        // SAFETY: The process handle is held, the contexts are those of this processor, and the output is live.
        let code = unsafe {
            PssCaptureSnapshot(
                process.as_raw_handle(),
                FOR_A_DUMP,
                CONTEXT_ALL_AMD64,
                &mut snapshot,
            )
        };
        done(code, "PssCaptureSnapshot dump")?;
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

/// What a dump was written from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DumpSource {
    /// A snapshot, while the process ran on.
    Snapshot,
    /// The process itself, which stood still until its dump was written, because Windows gave no snapshot for this reason.
    Process(Error),
}
/// A dump that was not written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpError {
    pub error: Error,
    /// Why there was no snapshot, if the dump was to be that of the process itself.
    pub without_snapshot: Option<Error>,
}
impl From<Error> for DumpError {
    fn from(error: Error) -> Self {
        Self {
            error,
            without_snapshot: None,
        }
    }
}
/// What `MiniDumpWriteDump` asks while it writes.
struct Answers<'a> {
    of_a_snapshot: bool,
    is_cancelled: &'a dyn Fn() -> bool,
}
/// Writes a dump of the process, see `Process::write_dump`.
pub fn write_dump(
    process: &OwnedHandle,
    pid: u32,
    file: &File,
    is_cancelled: &dyn Fn() -> bool,
) -> std::result::Result<DumpSource, DumpError> {
    // Without a snapshot the same call dumps the process itself, whose threads then all wait for it.
    let (snapshot, without) = match Snapshot::for_a_dump(process) {
        Ok(snapshot) => (Some(snapshot), None),
        Err(error) => (None, Some(error)),
    };
    let source = snapshot
        .as_ref()
        .map_or(process.as_raw_handle(), |snapshot| snapshot.0);
    let answers = Answers {
        of_a_snapshot: snapshot.is_some(),
        is_cancelled,
    };
    let callback = MINIDUMP_CALLBACK_INFORMATION {
        CallbackRoutine: Some(answer),
        CallbackParam: (&raw const answers).cast_mut().cast(),
    };
    // SAFETY: The process or its snapshot and the file are held, and the answers outlive the call that asks for them.
    let written = unsafe {
        MiniDumpWriteDump(
            source,
            pid,
            file.as_raw_handle(),
            DUMP,
            ptr::null(),
            ptr::null(),
            &callback,
        )
    };
    if written == 0 {
        return Err(DumpError {
            error: Error::last("MiniDumpWriteDump"),
            without_snapshot: without,
        });
    }
    Ok(without.map_or(DumpSource::Snapshot, DumpSource::Process))
}
/// Says that the source is a snapshot, and stops the dump when it is cancelled. Everything else stays as Windows has it.
unsafe extern "system" fn answer(
    answers: *mut c_void,
    question: *const MINIDUMP_CALLBACK_INPUT,
    answer: *mut MINIDUMP_CALLBACK_OUTPUT,
) -> BOOL {
    // SAFETY: `write_dump` passes its answers, and Windows a live question and room for an answer. Neither has to be aligned,
    // so there is no reference to them.
    unsafe {
        let answers = &*answers.cast::<Answers<'_>>();
        let kind = (&raw const (*question).CallbackType).read_unaligned() as MINIDUMP_CALLBACK_TYPE;
        if kind == IsProcessSnapshotCallback && answers.of_a_snapshot {
            (&raw mut (*answer).Anonymous.Status).write_unaligned(S_FALSE);
        } else if kind == CancelCallback {
            let cancel = MINIDUMP_CALLBACK_OUTPUT_0_1 {
                CheckCancel: 1,
                Cancel: (answers.is_cancelled)().into(),
            };
            (&raw mut (*answer).Anonymous.Anonymous2).write_unaligned(cancel);
        }
    }
    1
}
