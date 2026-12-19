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

/// Only a vanished handle with the specific stale-handle error is benign.
pub fn stale_window(number: Option<u32>, gone: bool) -> bool {
    number == Some(1400) && gone
}
#[cfg(windows)]
mod windows {
    use super::*;
    use crate::Error;
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::{GetLastError, HWND, LPARAM, SetLastError},
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::WindowsAndMessaging::{
            GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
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
        })
    }
}
#[cfg(windows)]
pub use windows::{Desktop, Enumeration};
