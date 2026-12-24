// SPDX-License-Identifier: GPL-3.0-or-later
//! The two diagnostic methods of the clock test page (docs/dev/shell.md). They compare the way of the records through
//! the shell with two others: the writer of a test writes into the shared buffer itself, and a page gets the records
//! over a channel of Tauri. hop.rs lets them through only with UTAI_DIAG=1.
use super::{AUDIO, BUFFER, slot};
use crate::views::{self, with_view};
use crate::{PAGE, SHELL};
use std::sync::mpsc::{self, RecvTimeoutError, TrySendError};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tauri::Manager;
use tauri::ipc::{Channel, InvokeResponseBody, JavaScriptChannelId};
use utai_ipc::{Envelope, Id, connection_failed, envelope, malformed, peer_gone};
use utai_protocol::clock::{ClockRecord, RECORD_BYTES};
use utai_protocol::constants::CLOCK_REPEAT_HZ;
use utai_protocol::methods::{DiagClockChannelMethod, DiagClockMappingMethod};
use utai_protocol::types::{ClockMapping, Empty, ErrorObject};
use windows::Win32::Foundation::{DUPLICATE_HANDLE_OPTIONS, DuplicateHandle, HANDLE, WIN32_ERROR};
use windows::Win32::System::Memory::{FILE_MAP_READ, FILE_MAP_WRITE};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};
use windows::core::{Error, Owned};

static STATE: Mutex<State> = Mutex::new(State {
    writer: None,
    channels: Vec::new(),
});
fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
struct State {
    /// The process that serves the pipe, as long as a connection brings records.
    writer: Option<u32>,
    /// Wakes the thread of each open channel.
    channels: Vec<mpsc::SyncSender<()>>,
}

pub fn writer(pid: Option<u32>) {
    state().writer = pid;
}
/// There is a new record.
pub fn changed() {
    let gone = Err(TrySendError::Disconnected(()));
    state().channels.retain(|wake| wake.try_send(()) != gone);
}

/// Carries out one of the two methods; `None` for any other.
pub fn serve(
    label: &str,
    page: &str,
    id: &Id,
    message: &Envelope,
) -> Option<Result<Envelope, ErrorObject>> {
    if envelope::typed_params::<DiagClockMappingMethod>(message, PAGE).is_ok() {
        return Some(mapping(label).and_then(|mapping| {
            envelope::response::<DiagClockMappingMethod>(id.clone(), &mapping, SHELL)
        }));
    }
    let asked = envelope::typed_params::<DiagClockChannelMethod>(message, PAGE).ok()?;
    Some(
        open_channel(label, page, &asked.channel).and_then(|()| {
            envelope::response::<DiagClockChannelMethod>(id.clone(), &Empty {}, SHELL)
        }),
    )
}

fn failed(call: &str, error: &Error) -> ErrorObject {
    let number = WIN32_ERROR::from_error(error).map_or(error.code().0 as u32, |error| error.0);
    connection_failed(AUDIO, number, format!("{call} failed"))
}

/// Gives the process that serves the pipe a handle to the section behind the buffer of this window's engine.
fn mapping(label: &str) -> Result<ClockMapping, ErrorObject> {
    let writer = state().writer;
    let writer_pid = writer.ok_or_else(|| peer_gone(AUDIO, "no clock record comes from audio"))?;
    let engine = views::engine_of(label);
    let section = BUFFER.with_borrow(|made| {
        let (_, buffer) = made
            .as_ref()
            .filter(|(of, _)| *of == engine)
            .ok_or_else(|| malformed(SHELL, "this engine has no shared buffer"))?;
        let mut section = HANDLE::default();
        // SAFETY: a live buffer of this thread and a valid out pointer. The handle stays the buffer's, so nobody closes it.
        unsafe { buffer.FileMappingHandle(&mut section) }
            .map_err(|e| failed("FileMappingHandle", &e))?;
        Ok(section)
    })?;
    let handle = duplicate(section, writer_pid)?;
    Ok(ClockMapping {
        handle: (handle.0 as usize).to_string(),
        writer_pid,
    })
}
/// The value is a handle of that process, which has to close it.
fn duplicate(section: HANDLE, pid: u32) -> Result<HANDLE, ErrorObject> {
    let mut handle = HANDLE::default();
    // SAFETY: the caller's section, the pseudo handle of this process, a handle that is closed here and a valid out
    // pointer.
    unsafe {
        let process = OpenProcess(PROCESS_DUP_HANDLE, false, pid);
        let process = Owned::new(process.map_err(|e| failed("OpenProcess", &e))?);
        let access = (FILE_MAP_READ | FILE_MAP_WRITE).0;
        let options = DUPLICATE_HANDLE_OPTIONS(0);
        let this = GetCurrentProcess();
        DuplicateHandle(this, section, *process, &mut handle, access, false, options)
            .map_err(|e| failed("DuplicateHandle", &e))?;
    }
    Ok(handle)
}

/// Sends the records to the page over the channel that it has made, until the page ends.
fn open_channel(label: &str, page: &str, channel: &str) -> Result<(), ErrorObject> {
    let id: JavaScriptChannelId = channel
        .parse()
        .map_err(|error| malformed(PAGE, format!("channel: {error}")))?;
    let window =
        views::window(label).ok_or_else(|| malformed(SHELL, "the window is not there any more"))?;
    let channel: Channel<InvokeResponseBody> = id.channel_on(window.as_ref().clone());
    let app = window.app_handle().clone();
    let (label, page) = (label.to_string(), page.to_string());
    let send = move |record: Option<[u8; RECORD_BYTES]>| {
        let (label, page, channel) = (label.clone(), page.clone(), channel.clone());
        let (over, sent) = mpsc::channel();
        let posted = app.run_on_main_thread(move || {
            let there = with_view(&label, |view| view.pages.page(&page).is_some());
            let there = there.unwrap_or(false);
            if let Some(record) = record.filter(|_| there) {
                let _ = channel.send(InvokeResponseBody::Raw(record.to_vec()));
            }
            let _ = over.send(there);
        });
        // The next record waits for this one, so that they cannot pile up at the main thread.
        posted.is_ok() && sent.recv() == Ok(true)
    };
    let (wake, woken) = mpsc::sync_channel(1);
    let pause = Duration::from_millis(1000 / CLOCK_REPEAT_HZ);
    let thread = std::thread::Builder::new().name("clock-channel".into());
    thread
        .spawn(move || pump(&woken, pause, newest, send))
        .map_err(|error| {
            let number = error.raw_os_error().unwrap_or(0) as u32;
            connection_failed(SHELL, number, "the thread of the channel did not start")
        })?;
    state().channels.push(wake);
    Ok(())
}
fn newest() -> Option<[u8; RECORD_BYTES]> {
    slot().last.as_ref().map(ClockRecord::encode)
}
/// Sends the newest record at once, on each change and after each pause without one, until `send` says no.
fn pump<T>(
    woken: &mpsc::Receiver<()>,
    pause: Duration,
    newest: impl Fn() -> T,
    mut send: impl FnMut(T) -> bool,
) {
    while send(newest()) {
        if woken.recv_timeout(pause) == Err(RecvTimeoutError::Disconnected) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::System::Memory::{MapViewOfFile, UnmapViewOfFile};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Memory::{CreateFileMappingW, PAGE_READWRITE};

    const LIMIT: Duration = Duration::from_secs(10);

    /// Writes a number into the section through this handle, or reads the one that is there.
    fn number(section: HANDLE, written: Option<u32>) -> u32 {
        // SAFETY: a section of this process, whose first bytes are mapped for as long as they are used.
        unsafe {
            let view = MapViewOfFile(section, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, 4);
            assert!(!view.Value.is_null(), "{}", Error::from_thread());
            let first = AtomicU32::from_ptr(view.Value.cast());
            if let Some(written) = written {
                first.store(written, Ordering::Relaxed);
            }
            let found = first.load(Ordering::Relaxed);
            UnmapViewOfFile(view).unwrap();
            found
        }
    }

    #[test]
    fn a_writer_gets_a_handle_of_its_own_with_which_it_can_write() {
        let (own, no_name) = (std::ptr::null(), std::ptr::null());
        // SAFETY: a new section without a name, whose handle is closed at the end of the test.
        let section = unsafe {
            CreateFileMappingW(INVALID_HANDLE_VALUE, own, PAGE_READWRITE, 0, 256, no_name)
        };
        assert!(!section.is_null(), "{}", Error::from_thread());
        // SAFETY: the handle that was just made.
        let section = unsafe { Owned::new(HANDLE(section)) };
        let handle = duplicate(*section, std::process::id()).unwrap();
        assert_ne!(handle, *section);
        assert_eq!(number(handle, Some(7)), 7);
        // SAFETY: the test is the process that got the handle.
        drop(unsafe { Owned::new(handle) });
        assert_eq!(number(*section, None), 7);
    }

    #[test]
    fn a_failure_has_the_number_of_windows() {
        // No process can be opened under this id.
        let error = duplicate(HANDLE::default(), 0).unwrap_err();
        assert_eq!(error, connection_failed(AUDIO, 87, "OpenProcess failed"));
        let error = duplicate(HANDLE::default(), std::process::id()).unwrap_err();
        assert_eq!(error, connection_failed(AUDIO, 6, "DuplicateHandle failed"));
    }

    #[test]
    fn a_channel_gets_the_newest_record_at_once_after_each_pause_and_on_each_change() {
        let started = |pause| {
            let (wake, woken) = mpsc::sync_channel(1);
            let (told, heard) = mpsc::channel();
            let record = std::sync::Arc::new(AtomicU32::new(1));
            let newest = record.clone();
            let thread = std::thread::spawn(move || {
                let send = |number| {
                    told.send(number).unwrap();
                    number != 3
                };
                pump(&woken, pause, || newest.load(Ordering::Relaxed), send);
            });
            (wake, heard, record, thread)
        };
        // Nobody wakes this one.
        let (_wake, heard, record, thread) = started(Duration::from_millis(1));
        for _ in 0..3 {
            assert_eq!(heard.recv_timeout(LIMIT), Ok(1));
        }
        record.store(3, Ordering::Relaxed);
        thread.join().unwrap();
        // And here no pause ends.
        let (wake, heard, record, thread) = started(10 * LIMIT);
        assert_eq!(heard.recv_timeout(LIMIT), Ok(1));
        for number in [2, 3] {
            record.store(number, Ordering::Relaxed);
            wake.try_send(()).unwrap();
            assert_eq!(heard.recv_timeout(LIMIT), Ok(number));
        }
        // The page has ended, and so has the thread, which `changed` finds out.
        thread.join().unwrap();
        assert_eq!(wake.try_send(()), Err(TrySendError::Disconnected(())));
    }
}
