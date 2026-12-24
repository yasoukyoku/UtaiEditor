// SPDX-License-Identifier: GPL-3.0-or-later
//! Desktop/window collection and pure window isolation checks.
use crate::{Check, Status};
#[derive(Clone, Debug)]
pub struct Window {
    pub desktop: String,
    pub class: String,
    pub title: String,
    pub pid: u32,
    pub visible: bool,
}
/// Persist only the run's members and the title needed by the product check.
/// Other desktop titles can contain unrelated private application content.
pub fn records(windows: &[Window], members: &[(u32, String)]) -> Vec<serde_json::Value> {
    windows.iter().filter(|window|members.iter().any(|member|member.0==window.pid)).map(|window|serde_json::json!({"desktop":window.desktop,"class":window.class,"title":if window.title=="UtaiEditor"{"UtaiEditor"}else{"<other-title>"},"pid":window.pid,"visible":window.visible})).collect()
}
pub fn judge(
    windows: &[Window],
    members: &[(u32, String)],
    shell: u32,
    expected: usize,
    hidden: &str,
    own: &str,
) -> Vec<Check> {
    if expected == 0 || hidden == own {
        return vec![Check::new(
            "WINDOW_SHELL_COUNT",
            Status::Finding,
            "a positive expected shell count and distinct desktop names are required",
        )];
    }
    let member = |pid| members.iter().any(|item| item.0 == pid);
    let console = members
        .iter()
        .any(|(_, name)| name.eq_ignore_ascii_case("OpenConsole.exe"))
        || windows.iter().any(|window| {
            member(window.pid)
                && matches!(
                    window.class.as_str(),
                    "ConsoleWindowClass" | "PseudoConsoleWindow" | "CASCADIA_HOSTING_WINDOW_CLASS"
                )
        });
    let visible = windows
        .iter()
        .any(|window| member(window.pid) && window.visible && window.desktop == own);
    let count = windows
        .iter()
        .filter(|window| {
            window.pid == shell
                && window.visible
                && window.title == "UtaiEditor"
                && window.desktop == hidden
        })
        .count();
    vec![
        Check::new(
            "WINDOW_CONSOLE",
            if console {
                Status::Finding
            } else {
                Status::Pass
            },
            "job members have no console class or OpenConsole executable",
        ),
        Check::new(
            "WINDOW_VISIBLE_DESKTOP",
            if visible {
                Status::Finding
            } else {
                Status::Pass
            },
            "job members have no visible window on the caller desktop",
        ),
        Check::new(
            "WINDOW_SHELL_COUNT",
            if count == expected && expected > 0 && hidden != own {
                Status::Pass
            } else {
                Status::Finding
            },
            format!("hidden shell windows {count}, expected {expected}; desktop names must differ"),
        ),
    ]
}

/// A visible top-level window. Its title is not read, because it can hold what somebody works on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub handle: isize,
    pub pid: u32,
    pub class: String,
}

/// Only a vanished handle with the specific stale-handle error is benign.
pub fn stale_window(number: Option<u32>, gone: bool) -> bool {
    number == Some(1400) && gone
}

/// Two top-level windows as one thread on their desktop read them: the upper one must cover the lower one exactly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    /// Whether the upper window was moved onto the lower one's rectangle before the read-back.
    pub moved: bool,
    /// Left, top, right and bottom, read by the same thread after any move.
    pub lower: Option<[i32; 4]>,
    pub upper: Option<[i32; 4]>,
    /// Whether walking up the z-order from the lower window met the upper one.
    pub upper_above: Option<bool>,
    /// The first call that failed, with its error number; 0 when the failure has none (a placement thread that
    /// ended without a result).
    pub failed: Option<(&'static str, u32)>,
}
impl Placement {
    /// Why the upper window does not cover the lower one, or `None` when it does.
    pub fn problem(&self) -> Option<String> {
        match self.failed {
            Some((call, 0)) => return Some(call.into()),
            Some((call, number)) => return Some(format!("{call}: Win32 {number}")),
            None => {}
        }
        match (self.lower, self.upper) {
            (Some(lower), Some(upper))
                if lower == upper && lower[2] > lower[0] && lower[3] > lower[1] => {}
            (lower, upper) => {
                return Some(format!(
                    "the rectangles differ or are empty: lower {lower:?}, upper {upper:?}"
                ));
            }
        }
        if self.upper_above != Some(true) {
            return Some("the upper window is not above the lower one in the z-order".into());
        }
        None
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"moved":self.moved,"lower":self.lower,"upper":self.upper,"upperAbove":self.upper_above,"failedCall":self.failed.map(|(call,_)|call),"errorNumber":self.failed.and_then(|(_,number)|(number != 0).then_some(number)),"holds":self.problem().is_none()})
    }
}
/// The placement thread's result as the caller receives it. No result within the limit fails with error 1460
/// (ERROR_TIMEOUT), and the thread may then stay attached to the hidden desktop until its call returns; a thread
/// that ended without a result (it panicked) is a failure of its own, without an error number.
pub fn placement_received(
    received: Result<Placement, std::sync::mpsc::RecvTimeoutError>,
    moved: bool,
) -> Placement {
    let failed = match received {
        Ok(placement) => return placement,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => ("placement thread result", 1460),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            ("placement thread ended without a result", 0)
        }
    };
    Placement {
        moved,
        failed: Some(failed),
        ..Placement::default()
    }
}
#[cfg(windows)]
mod windows {
    use super::*;
    use crate::Error;
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr, sync::mpsc, thread, time::Duration};
    use windows_sys::Win32::{
        Foundation::{GetLastError, HWND, LPARAM, RECT, SetLastError},
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::{
            BM_CLICK, EnumWindows, GUITHREADINFO, GW_HWNDPREV, GetClassNameW, GetDlgItem,
            GetGUIThreadInfo, GetWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
            HWND_TOP, IsWindow, IsWindowVisible, PostMessageW, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
            SWP_NOSIZE, SetWindowPos,
        },
    };
    fn last(call: &'static str) -> Error {
        // SAFETY: Read this thread's immediately preceding error.
        Error::os("desktop", call, unsafe { GetLastError() })
    }
    fn name(handle: HDESK) -> Result<String, Error> {
        let mut buffer = vec![0_u16; 1024];
        let mut needed = 0;
        // SAFETY: A live desktop handle and a writable UTF-16 buffer.
        if unsafe {
            GetUserObjectInformationW(
                handle,
                UOI_NAME,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 2) as u32,
                &mut needed,
            )
        } == 0
        {
            return Err(last("GetUserObjectInformationW UOI_NAME"));
        }
        let length = buffer
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(buffer.len());
        String::from_utf16(&buffer[..length])
            .map_err(|_| Error::data("desktop name", "valid UTF-16 UOI_NAME"))
    }
    pub struct Desktop {
        hidden: HDESK,
        own: HDESK,
        pub hidden_name: String,
        pub own_name: String,
        close_attempted: bool,
    }
    #[derive(Clone, Debug)]
    pub struct Enumeration {
        pub desktop: String,
        pub returned: i32,
        pub error: u32,
        pub callbacks: usize,
        pub stale_skipped: usize,
        pub windows: Vec<Window>,
        /// The top-level handle of each entry of `windows`, at the same index.
        pub handles: Vec<isize>,
    }
    impl Desktop {
        pub fn create(run: &str) -> Result<Self, Error> {
            if run.is_empty()
                || !run
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return Err(Error::data("desktop", "alphanumeric run id"));
            }
            // SAFETY: Read the id of this calling thread.
            let thread = unsafe { GetCurrentThreadId() };
            // SAFETY: Borrow the current thread's desktop before CreateDesktopW.
            let own = unsafe { GetThreadDesktop(thread) };
            if own.is_null() {
                return Err(last("GetThreadDesktop"));
            }
            let own_name = name(own)?;
            let desktop = format!("utai-drill-{run}");
            let wide: Vec<_> = OsStr::new(&desktop).encode_wide().chain(Some(0)).collect();
            // SAFETY: A terminated unique desktop name on this process's window station.
            let hidden = unsafe {
                CreateDesktopW(
                    wide.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    0,
                    DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS,
                    ptr::null(),
                )
            };
            if hidden.is_null() {
                return Err(last("CreateDesktopW"));
            }
            let mut result = Self {
                hidden,
                own,
                hidden_name: desktop,
                own_name,
                close_attempted: false,
            };
            // SAFETY: Restore this windowless thread's borrowed original desktop;
            // this changes thread association and never activates a desktop.
            if unsafe { SetThreadDesktop(own) } == 0 {
                return Err(last("SetThreadDesktop original"));
            }
            result.hidden_name = name(hidden)?;
            if result.hidden_name == result.own_name {
                return Err(Error::data(
                    "desktop",
                    "distinct hidden and caller desktop names",
                ));
            }
            Ok(result)
        }
        pub fn enumerate(&self) -> Result<Vec<Enumeration>, Error> {
            Ok(vec![
                enumerate(self.hidden, &self.hidden_name)?,
                enumerate(self.own, &self.own_name)?,
            ])
        }
        pub fn close(&mut self) -> Result<(), Error> {
            self.close_attempted = true;
            if !self.hidden.is_null() {
                // SAFETY: The caller has ended its run; this is the owned desktop handle.
                if unsafe { CloseDesktop(self.hidden) } == 0 {
                    return Err(last("CloseDesktop"));
                }
                self.hidden = ptr::null_mut();
            }
            Ok(())
        }
    }
    impl Drop for Desktop {
        fn drop(&mut self) {
            if !self.close_attempted {
                let _ = self.close();
            }
        }
    }
    struct Capture {
        name: String,
        windows: Vec<Window>,
        handles: Vec<isize>,
        error: Option<Error>,
        callbacks: usize,
        stale_skipped: usize,
    }
    unsafe extern "system" fn window(handle: HWND, parameter: LPARAM) -> i32 {
        // SAFETY: EnumDesktopWindows returns the live Capture pointer passed by enumerate.
        let capture = unsafe { &mut *(parameter as *mut Capture) };
        capture.callbacks += 1;
        let result = (|| {
            let mut pid = 0;
            // SAFETY: Valid callback window and writable pid scalar.
            if unsafe { GetWindowThreadProcessId(handle, &mut pid) } == 0 {
                return Err(last("GetWindowThreadProcessId"));
            }
            let mut class = vec![0_u16; 1024];
            // SAFETY: Valid callback window and writable class buffer.
            let length = unsafe { GetClassNameW(handle, class.as_mut_ptr(), class.len() as i32) };
            if length == 0 {
                return Err(last("GetClassNameW"));
            }
            let class = String::from_utf16_lossy(&class[..length as usize]);
            let mut title = vec![0_u16; 32768];
            // SAFETY: Reset the calling thread's last error for valid empty titles.
            unsafe { SetLastError(0) };
            // SAFETY: Valid callback window and writable title buffer.
            let length = unsafe { GetWindowTextW(handle, title.as_mut_ptr(), title.len() as i32) };
            if length == 0 {
                // SAFETY: The title call was the last call on this thread.
                let number = unsafe { GetLastError() };
                if number != 0 {
                    return Err(Error::os("window list", "GetWindowTextW", number));
                }
            }
            if length as usize >= title.len() - 1 {
                return Err(Error::data("window list", "untruncated window title"));
            }
            let title = String::from_utf16_lossy(&title[..length as usize]);
            // SAFETY: Query one callback window's visibility.
            let visible = unsafe { IsWindowVisible(handle) } != 0;
            Ok(Window {
                desktop: capture.name.clone(),
                class,
                title,
                pid,
                visible,
            })
        })();
        match result {
            Ok(window) => {
                capture.windows.push(window);
                capture.handles.push(handle as isize);
                1
            }
            Err(error) => {
                // SAFETY: IsWindow accepts a possibly stale handle and only queries it.
                let gone = unsafe { IsWindow(handle) } == 0;
                if stale_window(error.number, gone) {
                    capture.stale_skipped += 1;
                    1
                } else {
                    capture.error = Some(error);
                    0
                }
            }
        }
    }
    fn enumerate(handle: HDESK, name: &str) -> Result<Enumeration, Error> {
        let mut capture = Capture {
            name: name.into(),
            windows: Vec::new(),
            handles: Vec::new(),
            error: None,
            callbacks: 0,
            stale_skipped: 0,
        };
        // SAFETY: Reset last error to distinguish a documented empty enumeration.
        unsafe { SetLastError(0) };
        // SAFETY: The callback and its stack context live throughout synchronous enumeration.
        let returned = unsafe {
            EnumDesktopWindows(
                handle,
                Some(window),
                (&mut capture as *mut Capture) as LPARAM,
            )
        };
        // SAFETY: Read enumeration's error immediately, including zero on an empty desktop.
        let error = unsafe { GetLastError() };
        if let Some(error) = capture.error {
            return Err(error);
        }
        if returned == 0 && !(capture.callbacks == 0 && matches!(error, 0 | 6)) {
            return Err(Error::os("window list", "EnumDesktopWindows", error));
        }
        Ok(Enumeration {
            desktop: name.into(),
            returned,
            error,
            callbacks: capture.callbacks,
            stale_skipped: capture.stale_skipped,
            windows: capture.windows,
            handles: capture.handles,
        })
    }

    /// The visible top-level windows of this thread's desktop.
    pub fn shown() -> Result<Vec<Shown>, Error> {
        unsafe extern "system" fn window(handle: HWND, parameter: LPARAM) -> i32 {
            // SAFETY: A live callback window.
            if unsafe { IsWindowVisible(handle) } == 0 {
                return 1;
            }
            let mut pid = 0;
            // SAFETY: A live callback window and a writable pid. A window that is gone meanwhile leaves 0.
            unsafe { GetWindowThreadProcessId(handle, &mut pid) };
            let mut class = [0_u16; 256];
            // SAFETY: A live callback window and a writable buffer. The longest class name has 256 characters.
            let length = unsafe { GetClassNameW(handle, class.as_mut_ptr(), class.len() as i32) };
            // SAFETY: EnumWindows returns the live vector that `shown` passed.
            let windows = unsafe { &mut *(parameter as *mut Vec<Shown>) };
            windows.push(Shown {
                handle: handle as isize,
                pid,
                class: String::from_utf16_lossy(&class[..length.max(0) as usize]),
            });
            1
        }
        let mut windows: Vec<Shown> = Vec::new();
        // SAFETY: Reset the last error to tell an empty desktop from a failed call.
        unsafe { SetLastError(0) };
        // SAFETY: The callback and the vector live throughout the synchronous enumeration.
        let returned = unsafe { EnumWindows(Some(window), (&raw mut windows) as LPARAM) };
        // SAFETY: Read the enumeration's error immediately.
        let error = unsafe { GetLastError() };
        if returned == 0 && error != 0 {
            return Err(Error::os("window list", "EnumWindows", error));
        }
        windows.retain(|window| window.pid != 0);
        Ok(windows)
    }

    /// The visible top-level windows of the named desktop, each with its left, top, right and bottom. The handle of a
    /// window means nothing to a thread of another desktop, so it works on a thread of its own, as `place` does.
    pub fn shown_on(desktop: &str) -> Result<Vec<(Shown, [i32; 4])>, Error> {
        let name: Vec<u16> = OsStr::new(desktop).encode_wide().chain(Some(0)).collect();
        on_thread("window list", move || {
            let mut found = Ok(Vec::new());
            let failed = attached(&name, || {
                found = shown().map(|windows| {
                    // One that has gone meanwhile has no place.
                    let place = |window: Shown| {
                        let rect = rectangle(window.handle as HWND, "GetWindowRect").ok()?;
                        Some((window, rect))
                    };
                    windows.into_iter().filter_map(place).collect()
                });
            });
            let failed = failed.map(|(call, number)| Error::os("window list", call, number));
            failed.map_or(found, Err)
        })
    }

    /// Clicks the button with this number in a window of the named desktop. For the page driver such a button of Windows
    /// has no action. It works on a thread of its own, as `place` does.
    pub fn click(desktop: &str, window: isize, button: i32) -> Result<(), Error> {
        let name: Vec<u16> = OsStr::new(desktop).encode_wide().chain(Some(0)).collect();
        on_thread("button click", move || {
            let mut clicked = Ok(());
            let failed = attached(&name, || {
                // SAFETY: Windows checks both handles. The message has no pointers, and nobody waits for it.
                clicked = unsafe {
                    let button = GetDlgItem(window as HWND, button);
                    if button.is_null() {
                        Err(("GetDlgItem", last_number()))
                    } else if IsWindowVisible(button) == 0 {
                        Err(("IsWindowVisible button", 0))
                    } else if PostMessageW(button, BM_CLICK, 0, 0) == 0 {
                        Err(("PostMessageW BM_CLICK", last_number()))
                    } else {
                        Ok(())
                    }
                };
            });
            failed
                .map_or(clicked, Err)
                .map_err(|(call, number)| Error::os("button click", call, number))
        })
    }
    /// The active window of the thread that owns this window of the named desktop, if it has one. That one gets the
    /// keyboard when the program is in front. Which program is in front cannot be seen on a desktop that nobody looks at.
    /// It works on a thread of its own, as `place` does.
    pub fn active(desktop: &str, window: isize) -> Result<Option<isize>, Error> {
        let name: Vec<u16> = OsStr::new(desktop).encode_wide().chain(Some(0)).collect();
        on_thread("active window", move || {
            let mut active = Ok(None);
            let failed = attached(&name, || {
                let mut info = GUITHREADINFO {
                    cbSize: size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                // SAFETY: Both calls only ask, and the structure is writable and says its size. A window that has gone has
                // no thread.
                active = unsafe {
                    let owner = GetWindowThreadProcessId(window as HWND, ptr::null_mut());
                    if owner == 0 {
                        Err(("GetWindowThreadProcessId", last_number()))
                    } else if GetGUIThreadInfo(owner, &mut info) == 0 {
                        Err(("GetGUIThreadInfo", last_number()))
                    } else {
                        Ok((!info.hwndActive.is_null()).then_some(info.hwndActive as isize))
                    }
                };
            });
            failed
                .map_or(active, Err)
                .map_err(|(call, number)| Error::os("active window", call, number))
        })
    }
    /// Does short work that waits for no window on a new thread.
    fn on_thread<T: Send + 'static>(
        step: &'static str,
        work: impl FnOnce() -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let thread = thread::Builder::new().name(step.into()).spawn(work);
        let thread = thread.map_err(|error| {
            let number = error.raw_os_error().unwrap_or(0) as u32;
            Error::os(step, "CreateThread", number)
        })?;
        let ended = thread.join();
        ended.unwrap_or_else(|_| Err(Error::data(step, "a thread that does not panic")))
    }

    /// Covers `lower` with `upper` (when `move_upper`) and reads both back, on a short-lived thread of its own that
    /// attaches itself to the named desktop: window messages do not cross desktops, and the kit's other threads stay on
    /// the caller's desktop. The thread returns to its own desktop and closes the opened handle before it ends. If
    /// that return fails, the thread ends while still attached and the opened handle stays open until the kit's
    /// process ends; the failed call is recorded. It never switches the visible desktop and never activates a window.
    /// Without a result within `limit` the placement fails with error 1460 (ERROR_TIMEOUT), and the round goes on
    /// while the thread may stay attached until its call returns; a thread that ended without a result (it panicked)
    /// is recorded as such (`placement_received`).
    pub fn place(
        desktop: &str,
        lower: isize,
        upper: isize,
        move_upper: bool,
        limit: Duration,
    ) -> Placement {
        let name: Vec<u16> = OsStr::new(desktop).encode_wide().chain(Some(0)).collect();
        let failed = |call, number| Placement {
            moved: move_upper,
            failed: Some((call, number)),
            ..Placement::default()
        };
        let (send, receive) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("stacked-placement".into())
            .spawn(move || {
                let _ = send.send(place_here(&name, lower, upper, move_upper));
            });
        if let Err(error) = spawned {
            return failed(
                "CreateThread placement",
                error.raw_os_error().unwrap_or(0) as u32,
            );
        }
        placement_received(receive.recv_timeout(limit), move_upper)
    }
    /// Puts top-level windows of the named desktop 100 pixels apart, each above the one before, so that none is fully
    /// covered. Their sizes stay. It works on a thread of its own, as `place` does.
    pub fn spread(desktop: &str, windows: &[isize], limit: Duration) -> Result<(), Error> {
        let name: Vec<u16> = OsStr::new(desktop).encode_wide().chain(Some(0)).collect();
        let windows = windows.to_vec();
        let (send, receive) = mpsc::channel();
        thread::Builder::new()
            .name("spread-placement".into())
            .spawn(move || {
                let mut moved = Ok(());
                let failed = attached(&name, || {
                    moved = windows
                        .iter()
                        .zip((0..).step_by(100))
                        .try_for_each(|(window, at)| {
                            let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSIZE;
                            // SAFETY: Moves a top-level window of this desktop without activating it; a stale handle
                            // fails with its error number.
                            let moved = unsafe {
                                SetWindowPos(*window as HWND, HWND_TOP, at, at, 0, 0, flags)
                            };
                            if moved == 0 {
                                return Err(("SetWindowPos", last_number()));
                            }
                            Ok(())
                        });
                });
                let _ = send.send(moved.and(failed.map_or(Ok(()), Err)));
            })
            .map_err(|error| {
                let number = error.raw_os_error().unwrap_or(0) as u32;
                Error::os("window placement", "CreateThread", number)
            })?;
        receive
            .recv_timeout(limit)
            .map_err(|_| {
                let limit = limit.as_millis() as u64;
                Error::timeout("window placement", "the moved windows", limit)
            })?
            .map_err(|(call, number)| Error::os("window placement", call, number))
    }
    fn last_number() -> u32 {
        // SAFETY: Read this thread's immediately preceding error.
        unsafe { GetLastError() }
    }
    fn place_here(name: &[u16], lower: isize, upper: isize, move_upper: bool) -> Placement {
        let mut placement = Placement {
            moved: move_upper,
            ..Placement::default()
        };
        let failed = attached(name, || {
            read_placement(&mut placement, lower as HWND, upper as HWND, move_upper);
        });
        placement.failed = placement.failed.or(failed);
        placement
    }
    /// Does `work` while this new, windowless thread is attached to the named desktop, and gives the first call of the
    /// attachment that failed.
    fn attached(name: &[u16], work: impl FnOnce()) -> Option<(&'static str, u32)> {
        // SAFETY: Read the id of this new, windowless thread.
        let thread = unsafe { GetCurrentThreadId() };
        // SAFETY: Borrow this thread's own desktop before attaching it to another one.
        let own = unsafe { GetThreadDesktop(thread) };
        if own.is_null() {
            return Some(("GetThreadDesktop", last_number()));
        }
        // SAFETY: A terminated desktop name on this process's window station; the rights are named, not generic.
        let hidden = unsafe {
            OpenDesktopW(
                name.as_ptr(),
                0,
                0,
                DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            )
        };
        if hidden.is_null() {
            return Some(("OpenDesktopW", last_number()));
        }
        let mut failed = None;
        // SAFETY: This thread owns no window and no hook, so it may change its desktop; no desktop is activated.
        if unsafe { SetThreadDesktop(hidden) } == 0 {
            failed = Some(("SetThreadDesktop hidden", last_number()));
        } else {
            work();
            // SAFETY: Return to the borrowed original desktop; the thread still owns no window.
            if unsafe { SetThreadDesktop(own) } == 0 {
                // The thread still uses the opened handle, so it cannot be closed here. The handle belongs to the
                // process, not to the thread: it stays open until the kit's process ends.
                return Some(("SetThreadDesktop original", last_number()));
            }
        }
        // SAFETY: The handle opened above, which no thread uses any longer.
        if unsafe { CloseDesktop(hidden) } == 0 {
            failed.get_or_insert(("CloseDesktop opened", last_number()));
        }
        failed
    }
    fn rectangle(window: HWND, call: &'static str) -> Result<[i32; 4], (&'static str, u32)> {
        let mut rect = RECT::default();
        // SAFETY: A window handle and a writable rectangle; a stale handle fails with its error number.
        if unsafe { GetWindowRect(window, &mut rect) } == 0 {
            return Err((call, last_number()));
        }
        Ok([rect.left, rect.top, rect.right, rect.bottom])
    }
    fn read_placement(placement: &mut Placement, lower: HWND, upper: HWND, move_upper: bool) {
        let result = (|| {
            if move_upper {
                let [left, top, right, bottom] = rectangle(lower, "GetWindowRect lower")?;
                // SAFETY: Moves a top-level window of this desktop to the top of the z-order without activating it.
                if unsafe {
                    SetWindowPos(
                        upper,
                        HWND_TOP,
                        left,
                        top,
                        right - left,
                        bottom - top,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    )
                } == 0
                {
                    return Err(("SetWindowPos", last_number()));
                }
            }
            placement.lower = Some(rectangle(lower, "GetWindowRect lower")?);
            placement.upper = Some(rectangle(upper, "GetWindowRect upper")?);
            let mut current = lower;
            let mut above = false;
            for _ in 0..4096 {
                // SAFETY: Clear this thread's error so that a null answer tells the top from a failure.
                unsafe { SetLastError(0) };
                // SAFETY: A window handle; the answer is the window above it, or null at the top.
                let previous = unsafe { GetWindow(current, GW_HWNDPREV) };
                if previous.is_null() {
                    let number = last_number();
                    if number != 0 {
                        return Err(("GetWindow GW_HWNDPREV", number));
                    }
                    break;
                }
                if previous == upper {
                    above = true;
                    break;
                }
                current = previous;
            }
            placement.upper_above = Some(above);
            Ok(())
        })();
        if let Err(failed) = result {
            placement.failed = Some(failed);
        }
    }
}
#[cfg(windows)]
pub use windows::{Desktop, Enumeration, active, click, place, shown, shown_on, spread};
