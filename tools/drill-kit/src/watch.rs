// SPDX-License-Identifier: GPL-3.0-or-later
//! Folder-watch evidence and a pure atomic-export judge.
use crate::{Check, Error, Status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Added,
    Removed,
    Modified,
    RenamedFrom,
    RenamedTo,
}
#[derive(Clone, Debug)]
pub struct Event {
    pub action: Action,
    pub name: String,
}
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    pub ready_before_press: bool,
    pub overflow: bool,
    pub events: Vec<Event>,
    pub at_completed: Vec<String>,
    pub at_end: Vec<String>,
}

pub fn temporary_name(target: &str, task: &str) -> Result<String, Error> {
    let digits: String = task.chars().filter(|value| *value != '-').collect();
    if digits.len() != 32
        || !digits.bytes().all(|value| value.is_ascii_hexdigit())
        || target.is_empty()
        || target.contains(['/', '\\'])
    {
        return Err(Error::data(
            "export watch",
            "file basename and hexadecimal task id",
        ));
    }
    Ok(format!("{target}.{}.utai-partial", &digits[..8]))
}

pub fn judge(evidence: &Evidence, target: &str, task: &str) -> Result<Check, Error> {
    let temporary = temporary_name(target, task)?;
    if !evidence.ready_before_press {
        return Ok(Check::new(
            "WATCH_NOT_READY",
            Status::CouldNotJudge,
            "folder watch was not ready before the export press",
        ));
    }
    if evidence.overflow {
        return Ok(Check::new(
            "WATCH_OVERFLOW",
            Status::CouldNotJudge,
            "ReadDirectoryChangesW returned no bytes; event evidence is missing",
        ));
    }
    let fail = |code, detail| Ok(Check::new(code, Status::Finding, detail));
    let mut added = false;
    let mut from = false;
    let mut renamed = false;
    for event in &evidence.events {
        if event.name != target && event.name != temporary {
            return fail(
                "EXPORT_OTHER_NAME",
                "a folder event names neither the task temporary file nor the target",
            );
        }
        if event.name == temporary {
            match event.action {
                Action::Added if !renamed => added = true,
                Action::RenamedFrom if added && !renamed => from = true,
                Action::Modified if added && !renamed => {}
                _ => {
                    return fail(
                        "EXPORT_TEMP_ORDER",
                        "temporary file events do not describe an addition followed by rename",
                    );
                }
            }
        } else if event.action == Action::RenamedTo && from && !renamed {
            renamed = true;
            from = false;
        } else if renamed && event.action != Action::Modified {
            return fail(
                "EXPORT_TARGET_REWRITTEN",
                "target was removed, added or renamed again after publication",
            );
        } else if !renamed {
            return fail(
                "EXPORT_TARGET_EARLY",
                "target was named before the temporary-to-target rename",
            );
        }
    }
    if !added {
        return fail("EXPORT_TEMP_MISSING", "task temporary file was never added");
    }
    if !renamed || from {
        return fail(
            "EXPORT_RENAME_MISSING",
            "task temporary file was not renamed to target",
        );
    }
    if !evidence.at_completed.iter().any(|name| name == target)
        || evidence.at_completed.iter().any(|name| name == &temporary)
    {
        return fail(
            "EXPORT_COMPLETED_STATE",
            "at completed the target must exist and the temporary file must be gone",
        );
    }
    if evidence.at_end != [target] {
        return fail(
            "EXPORT_FINAL_STATE",
            "only the target must remain at the end",
        );
    }
    Ok(Check::new(
        "EXPORT_ATOMIC_RENAME",
        Status::Pass,
        "task temporary file was added then renamed to target before completed",
    ))
}

/// Decode one native read without retaining a partial rename in the parser.
/// The ordered events from successive buffers are judged together.
pub fn parse_notifications(bytes: &[u8]) -> Result<Vec<Event>, Error> {
    let bad = || {
        Error::data(
            "folder watch",
            "complete FILE_NOTIFY_INFORMATION with a valid UTF-16 name",
        )
    };
    let word = |at: usize| -> Result<u32, Error> {
        let value: [u8; 4] = bytes
            .get(at..at + 4)
            .ok_or_else(bad)?
            .try_into()
            .map_err(|_| bad())?;
        Ok(u32::from_le_bytes(value))
    };
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut events = Vec::new();
    let mut at = 0;
    loop {
        let next = word(at)? as usize;
        let action = match word(at + 4)? {
            1 => Action::Added,
            2 => Action::Removed,
            3 => Action::Modified,
            4 => Action::RenamedFrom,
            5 => Action::RenamedTo,
            _ => return Err(bad()),
        };
        let length = word(at + 8)? as usize;
        if !length.is_multiple_of(2) {
            return Err(bad());
        }
        let name = bytes.get(at + 12..at + 12 + length).ok_or_else(bad)?;
        let wide: Vec<_> = name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let name = String::from_utf16(&wide).map_err(|_| bad())?;
        events.push(Event { action, name });
        if next == 0 {
            break;
        }
        if !next.is_multiple_of(4) || next < 12 + length || at + next >= bytes.len() {
            return Err(bad());
        }
        at += next;
    }
    Ok(events)
}
/// Both zero-byte completion and the native lost-notification code are overflow.
pub fn notification_overflow(bytes: usize, error: Option<u32>) -> bool {
    (error.is_none() && bytes == 0) || error == Some(1022)
}
pub fn not_ready(error: &Error) -> Check {
    let mut check = Check::new("WATCH_NOT_READY", Status::CouldNotJudge, error.to_string());
    check.numbers = serde_json::json!({"call":error.call,"number":error.number});
    check
}
#[cfg(windows)]
pub struct CompletionState {
    pub notice_qpc: i64,
    pub sampled_qpc: i64,
    pub snapshot_seconds: f64,
    pub names: Vec<String>,
}
#[cfg(windows)]
type CompletionQueue =
    std::sync::Arc<std::sync::Mutex<Vec<(String, utai_harness::Result<CompletionState>)>>>;

/// Snapshot on the eager notice reader, even while a page invocation blocks its caller.
#[cfg(windows)]
pub struct CompletionCapture {
    queue: CompletionQueue,
}
#[cfg(windows)]
impl CompletionCapture {
    pub fn attach(
        client: &mut utai_harness::client::Client,
        folder: &std::path::Path,
        wait: &utai_harness::Deadline,
    ) -> utai_harness::Result<Self> {
        use utai_protocol::{methods::TaskUpdatedMethod, types::TaskState};
        let queue: CompletionQueue = Default::default();
        let receiving = queue.clone();
        let folder = folder.to_owned();
        let lifetime = wait.clone();
        client.set_notice_observer(
            Some(std::sync::Arc::new(move |notice| {
                let Ok(update) =
                    utai_ipc::envelope::typed_params::<TaskUpdatedMethod>(&notice.value, "core")
                else {
                    return;
                };
                if update.task.state != TaskState::Completed {
                    return;
                }
                let state = (|| {
                    let began = std::time::Instant::now();
                    let names = Watch::snapshot(&folder)
                        .map_err(|error| lifetime.fail(error.to_string()))?;
                    let sampled_qpc = utai_harness::client::qpc(&lifetime)?;
                    Ok(CompletionState {
                        notice_qpc: notice.qpc,
                        sampled_qpc,
                        snapshot_seconds: began.elapsed().as_secs_f64(),
                        names,
                    })
                })();
                if let Ok(mut queue) = receiving.lock() {
                    queue.push((update.task.task_id, state));
                }
            })),
            wait,
        )?;
        Ok(Self { queue })
    }
    pub fn take(
        &self,
        task: &str,
        notice_qpc: Option<i64>,
        wait: &utai_harness::Deadline,
    ) -> utai_harness::Result<CompletionState> {
        wait.check()?;
        let mut queue = self
            .queue
            .lock()
            .map_err(|_| wait.fail("completed-folder evidence lock poisoned"))?;
        let index = queue
            .iter()
            .position(|(id, state)| {
                id == task
                    && notice_qpc.is_none_or(|qpc| {
                        state.as_ref().is_ok_and(|state| state.notice_qpc == qpc) || state.is_err()
                    })
            })
            .ok_or_else(|| wait.fail("folder snapshot from completed notice arrival is missing"))?;
        queue.remove(index).1
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        ffi::c_void,
        fs,
        mem::size_of,
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::Path,
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_IO_PENDING, ERROR_OPERATION_ABORTED, GetLastError, INVALID_HANDLE_VALUE,
            WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            ReadDirectoryChangesW,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, ResetEvent, WaitForSingleObject},
        },
    };

    fn last(call: &'static str) -> Error {
        // SAFETY: Read the immediately preceding failed call's thread error.
        Error::os("folder watch", call, unsafe { GetLastError() })
    }
    pub struct Watch {
        folder: OwnedHandle,
        event: OwnedHandle,
        overlap: Box<OVERLAPPED>,
        buffer: Box<[u32; 16384]>,
        outstanding: bool,
        stop_attempted: bool,
        pub evidence: Evidence,
    }
    impl Watch {
        pub fn start(path: &Path) -> Result<Self, Error> {
            let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: Live UTF-16 path; no security descriptor or template handle.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(last("CreateFileW directory"));
            }
            // SAFETY: The successful call returned a new owned handle.
            let folder = unsafe { OwnedHandle::from_raw_handle(handle) };
            // SAFETY: Unnamed manual-reset event, initially not signaled.
            let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if handle.is_null() {
                return Err(last("CreateEventW"));
            }
            // SAFETY: The successful call returned a new owned handle.
            let event = unsafe { OwnedHandle::from_raw_handle(handle) };
            // SAFETY: OVERLAPPED is a plain Windows record whose initial fields are zero.
            let mut overlap: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
            overlap.hEvent = event.as_raw_handle();
            let mut watch = Self {
                folder,
                event,
                overlap,
                buffer: Box::new([0; 16384]),
                outstanding: false,
                stop_attempted: false,
                evidence: Evidence::default(),
            };
            watch.arm()?;
            watch.evidence.ready_before_press = true;
            Ok(watch)
        }
        fn arm(&mut self) -> Result<(), Error> {
            // SAFETY: Live event handle used by this watch alone.
            if unsafe { ResetEvent(self.event.as_raw_handle()) } == 0 {
                return Err(last("ResetEvent"));
            }
            // SAFETY: The owned buffer and boxed OVERLAPPED stay pinned until completion or cancellation.
            let accepted = unsafe {
                ReadDirectoryChangesW(
                    self.folder.as_raw_handle(),
                    self.buffer.as_mut_ptr().cast::<c_void>(),
                    size_of::<[u32; 16384]>() as u32,
                    0,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_SIZE
                        | FILE_NOTIFY_CHANGE_LAST_WRITE,
                    std::ptr::null_mut(),
                    &mut *self.overlap,
                    None,
                )
            };
            if accepted == 0 {
                // SAFETY: Read the preceding call's error before another call.
                let number = unsafe { GetLastError() };
                if number != ERROR_IO_PENDING {
                    return Err(Error::os("folder watch", "ReadDirectoryChangesW", number));
                }
            }
            self.outstanding = true;
            Ok(())
        }
        /// A bounded drain; a call remains outstanding after each completed read.
        pub fn poll(&mut self, milliseconds: u32) -> Result<bool, Error> {
            if milliseconds == u32::MAX {
                return Err(Error::data("folder watch", "finite poll deadline"));
            }
            if !self.outstanding {
                match self.arm() {
                    Ok(()) => {}
                    Err(error) if notification_overflow(0, error.number) => {
                        self.evidence.overflow = true;
                        return Ok(false);
                    }
                    Err(error) => return Err(error),
                }
            }
            // SAFETY: The watch owns this event throughout the wait.
            let result = unsafe { WaitForSingleObject(self.event.as_raw_handle(), milliseconds) };
            if result == WAIT_TIMEOUT {
                return Ok(false);
            }
            if result != WAIT_OBJECT_0 {
                return Err(last("WaitForSingleObject directory"));
            }
            let mut bytes = 0;
            // SAFETY: The outstanding operation owns the pinned record and buffer; event is signaled.
            if unsafe {
                GetOverlappedResult(self.folder.as_raw_handle(), &*self.overlap, &mut bytes, 0)
            } == 0
            {
                let error = last("GetOverlappedResult directory");
                if !notification_overflow(0, error.number) {
                    return Err(error);
                }
                bytes = 0;
            }
            self.outstanding = false;
            let buffer = std::mem::replace(&mut self.buffer, Box::new([0; 16384]));
            if let Err(error) = self.arm() {
                if notification_overflow(0, error.number) {
                    self.evidence.overflow = true;
                } else {
                    return Err(error);
                }
            }
            self.parse(bytes as usize, &buffer[..])?;
            Ok(true)
        }
        fn parse(&mut self, bytes: usize, words: &[u32]) -> Result<(), Error> {
            if notification_overflow(bytes, None) {
                self.evidence.overflow = true;
                return Ok(());
            }
            if bytes > std::mem::size_of_val(words) {
                return Err(Error::data("folder watch", "notification fits buffer"));
            }
            let data: Vec<_> = words
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .take(bytes)
                .collect();
            self.evidence.events.extend(parse_notifications(&data)?);
            Ok(())
        }
        pub fn snapshot(path: &Path) -> Result<Vec<String>, Error> {
            let mut names = Vec::new();
            for entry in fs::read_dir(path).map_err(|error| {
                Error::os(
                    "folder state",
                    "FindFirstFileW",
                    error.raw_os_error().unwrap_or(0) as u32,
                )
            })? {
                let entry = entry.map_err(|error| {
                    Error::os(
                        "folder state",
                        "FindNextFileW",
                        error.raw_os_error().unwrap_or(0) as u32,
                    )
                })?;
                names.push(entry.file_name().into_string().map_err(|_| {
                    Error::data("folder state", "UTF-16 filename convertible to text")
                })?);
            }
            names.sort();
            Ok(names)
        }
        pub fn stop(&mut self) -> Result<(), Error> {
            self.stop_attempted = true;
            if !self.outstanding {
                return Ok(());
            }
            // SAFETY: Cancel only this watch's own outstanding operation.
            let cancelled = unsafe { CancelIoEx(self.folder.as_raw_handle(), &*self.overlap) };
            if cancelled == 0 {
                // SAFETY: Read this thread's last call error.
                let number = unsafe { GetLastError() };
                if number != 1168 {
                    return Err(Error::os("folder watch", "CancelIoEx", number));
                }
            }
            // SAFETY: The owned event stays alive until the cancelled operation completes.
            let result = unsafe { WaitForSingleObject(self.event.as_raw_handle(), 2000) };
            if result == WAIT_TIMEOUT {
                return Err(Error::timeout(
                    "folder watch end",
                    "cancelled directory read",
                    2000,
                ));
            }
            if result != WAIT_OBJECT_0 {
                return Err(last("WaitForSingleObject cancellation"));
            }
            let mut bytes = 0;
            // SAFETY: Completion has been signaled; all storage remains live.
            let result = unsafe {
                GetOverlappedResult(self.folder.as_raw_handle(), &*self.overlap, &mut bytes, 0)
            };
            self.outstanding = false;
            if result == 0 {
                // SAFETY: Read the failed completion's error on this thread.
                let number = unsafe { GetLastError() };
                if number == 1022 {
                    self.evidence.overflow = true;
                } else if number != ERROR_OPERATION_ABORTED {
                    return Err(Error::os(
                        "folder watch",
                        "GetOverlappedResult cancellation",
                        number,
                    ));
                }
            } else {
                let buffer = std::mem::replace(&mut self.buffer, Box::new([0; 16384]));
                self.parse(bytes as usize, &buffer[..])?;
            }
            Ok(())
        }
    }
    impl Drop for Watch {
        fn drop(&mut self) {
            if !self.stop_attempted {
                let _ = self.stop();
            }
            if self.outstanding {
                // The kernel may still own these addresses. Leak the pinned operation
                // storage rather than freeing memory an unfinished call can write.
                let buffer = std::mem::replace(&mut self.buffer, Box::new([0; 16384]));
                std::mem::forget(buffer);
                // SAFETY: A zeroed replacement is never submitted to the kernel.
                let overlap =
                    std::mem::replace(&mut self.overlap, Box::new(unsafe { std::mem::zeroed() }));
                std::mem::forget(overlap);
            }
        }
    }
}
#[cfg(windows)]
pub use windows::Watch;
