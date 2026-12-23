// SPDX-License-Identifier: GPL-3.0-or-later
//! What runs inside a crash. The process is damaged, and it may have only a few KB of stack left.
//!
//! The callback allocates nothing, takes no lock of ours, formats nothing and writes no log. It keeps the crashed thread
//! waiting while the guardian writes the dump. These are the functions of Windows that it calls:
//!
//! - always `SetErrorMode`, which waits neither for the heap of the process nor for the lock of the loader (measured);
//! - always `GetSystemTimeAsFileTime`, and with a dump server `GetTickCount64`, which read memory that Windows shares with
//!   every process;
//! - with a connection `send`, and `setsockopt` and `recv` for each part of the answer, as a rule once;
//! - without a connection, or when it broke, `socket`, `SetHandleInformation` and `connect` for each try, between tries
//!   `Sleep`;
//! - `closesocket` for each connection that was refused, broke or timed out;
//! - after a call that failed `WSAGetLastError`, or `GetLastError`, which read memory of the thread.
//!
//! Winsock itself uses the heap of the process in `socket`, `connect`, `setsockopt` and `closesocket` (measured), and that
//! heap may be what is damaged. With the waiting connection only `setsockopt` is left of the four.
//!
//! crash-handler holds a lock of its own while the callback runs. Except for `abort` it also takes its handlers away
//! before. Two limits follow:
//!
//! - A second thread that crashes meanwhile does not wait for the first one. Windows ends the process at once, with the
//!   code of the second crash, and the request of the first one gets no answer.
//! - For `abort` the handlers stay. A second thread waits then, but so does a fault in the callback itself, and for ever:
//!   its own thread holds the lock. Only something outside can end such a process.
use crate::{
    ERROR_MODE,
    channel::{DUMP_WAIT_MS, Link},
    connection::DumpOutcome,
};
use crash_handler::{CrashContext, CrashEventResult, CrashHandler, make_crash_event};
use std::{
    ffi::c_void,
    sync::atomic::{AtomicU64, Ordering},
};
use utai_crash_format::{Announcement, Trigger, crash_frame};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        Diagnostics::Debug::SetErrorMode,
        SystemInformation::GetSystemTimeAsFileTime,
        SystemServices::DLL_THREAD_ATTACH,
        Threading::{GetCurrentProcess, GetProcessTimes, SetThreadStackGuarantee},
    },
};

/// This process's way to the dump server.
pub(crate) static LINK: Link = Link::new();
/// When the process started, as a FILETIME. With the pid it names the process for the guardian.
static PROCESS_START: AtomicU64 = AtomicU64::new(0);

/// What a thread keeps back for the callback when its stack overflows. The standard library keeps the same for the main
/// thread and for the threads that it makes.
const STACK_RESERVE: u32 = 20 * 1024;

/// Windows calls this on a new thread before the thread's own function, so one that native code makes has the reserve too.
/// Without it only a few KB are left there, and on some processors that is too little for the callback.
unsafe extern "system" fn on_thread(_module: *mut c_void, reason: u32, _reserved: *mut c_void) {
    if reason == DLL_THREAD_ATTACH {
        let mut bytes = STACK_RESERVE;
        // SAFETY: The number is live and writable. The call takes no lock, which matters here. It takes about 12 KB of the
        // stack, also of the smallest one, which has 64 KB. When there is no memory for it, the thread goes on without.
        unsafe { SetThreadStackGuarantee(&mut bytes) };
    }
}

/// The C runtime hands Windows the functions in the sections `.CRT$XL*` as the thread callbacks of the program. The linker
/// takes that part of the C runtime for the thread-local variables, which the standard library and this crate have.
#[used]
#[unsafe(link_section = ".CRT$XLU")]
static ON_THREAD: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) = on_thread;

/// Attaches the callback for the rest of the process.
pub(crate) fn attach() -> Result<(), String> {
    PROCESS_START.store(process_start_time(), Ordering::Relaxed);
    // SAFETY: The callback keeps to what the head of this file says.
    let event = unsafe { make_crash_event(on_crash) };
    let handler = CrashHandler::attach(event).map_err(|error| error.to_string())?;
    // Dropping it would detach the callback.
    std::mem::forget(handler);
    Ok(())
}

/// Asks for a dump and leaves the crash to Windows, whatever became of the request: Windows then ends the process with
/// the code of its crash. This is the one place that decides how the callback ends.
fn on_crash(crash: &CrashContext) -> CrashEventResult {
    report_crash(&LINK, crash);
    CrashEventResult::Handled(false)
}

fn report_crash(link: &Link, crash: &CrashContext) -> DumpOutcome {
    // First, because a library may have changed the mode since the start (ADR-0027 item 1).
    // SAFETY: The call has no conditions.
    unsafe { SetErrorMode(ERROR_MODE) };
    let announcement = announcement(
        Trigger::CrashHandler,
        crash.process_id,
        crash.thread_id,
        crash.exception_code.cast_unsigned(),
    );
    let frame = crash_frame(
        &announcement,
        crash.exception_pointers.expose_provenance() as u64,
    );
    link.request(&frame, DUMP_WAIT_MS)
}

/// The announcement of a request that this process makes now.
pub(crate) fn announcement(
    trigger: Trigger,
    pid: u32,
    thread_id: u32,
    exception_code: u32,
) -> Announcement {
    Announcement {
        trigger,
        pid,
        thread_id,
        process_start_time: PROCESS_START.load(Ordering::Relaxed),
        request_time: now(),
        exception_code,
    }
}

/// The time as a FILETIME.
fn now() -> u64 {
    let mut time = FILETIME::default();
    // SAFETY: The structure is live and writable.
    unsafe { GetSystemTimeAsFileTime(&mut time) };
    number(time)
}

fn process_start_time() -> u64 {
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: The four structures are live and writable, and the handle of the own process is always valid. Then the
    // call cannot fail.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        );
    }
    number(created)
}

fn number(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

#[cfg(test)]
mod tests;
