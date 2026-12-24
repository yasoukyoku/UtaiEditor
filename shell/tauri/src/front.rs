// SPDX-License-Identifier: GPL-3.0-or-later
//! Which window of ours gets the keyboard when it comes on the screen (docs/dev/shell.md, "Which window is in front").
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HCBT_ACTIVATE, SetForegroundWindow, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_CBT,
};

/// Puts the first window of the program in front of all others. Windows allows it if the guardian has handed on its right
/// and the user has done nothing else since; else it flashes the taskbar button. Tauri's own way sends a key.
pub fn take(window: HWND) {
    // SAFETY: a window of this thread.
    let _ = unsafe { SetForegroundWindow(window) };
}

/// Shows a window, and no window of this thread becomes active meanwhile. Tauri can show one only with commands that make
/// it active.
pub fn without_keyboard<T>(show: impl FnOnce() -> T) -> T {
    // SAFETY: the procedure has the right form, and the hook is for this thread only. Without the hook the window still
    // comes up, and Windows decides who has the keyboard.
    let hook = unsafe {
        SetWindowsHookExW(WH_CBT, Some(refuse_activation), None, GetCurrentThreadId()).ok()
    };
    let shown = show();
    if let Some(hook) = hook {
        // SAFETY: the hook from above.
        let _ = unsafe { UnhookWindowsHookEx(hook) };
    }
    shown
}

unsafe extern "system" fn refuse_activation(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HCBT_ACTIVATE as i32 {
        return LRESULT(1);
    }
    // SAFETY: these are the arguments that Windows gave.
    unsafe { CallNextHookEx(None, code, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;
    use std::{ptr, thread};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, GUITHREADINFO, GetGUIThreadInfo, IsWindowVisible, IsZoomed, SW_HIDE,
        SW_MAXIMIZE, SW_SHOW, ShowWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::w;
    use windows_sys::Win32::Foundation::GENERIC_ALL;
    use windows_sys::Win32::System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop};

    /// Whether a window of this thread is active, and whether this window is on the screen and fills it.
    fn found(window: HWND) -> (bool, bool, bool) {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: calls that only ask, and a valid out pointer with its size.
        unsafe {
            GetGUIThreadInfo(GetCurrentThreadId(), &mut info).unwrap();
            (
                !info.hwndActive.is_invalid(),
                IsWindowVisible(window).as_bool(),
                IsZoomed(window).as_bool(),
            )
        }
    }

    #[test]
    fn a_window_that_comes_back_takes_no_keyboard() {
        let (tell, told) = mpsc::channel();
        // The thread stays until the process ends: the end of one with an active window can wait for ever for the text
        // services of Windows.
        thread::spawn(move || {
            // A desktop that nobody sees.
            let name: Vec<_> = format!("utai-front-{}\0", std::process::id())
                .encode_utf16()
                .collect();
            // SAFETY: the name is live and ends with NUL, the thread has no window yet, and the class is one of the system.
            let window = unsafe {
                let none = ptr::null();
                let desktop = CreateDesktopW(
                    name.as_ptr(),
                    none,
                    none.cast(),
                    0,
                    GENERIC_ALL,
                    none.cast(),
                );
                assert!(!desktop.is_null());
                assert_ne!(SetThreadDesktop(desktop), 0);
                let (class, style) = (w!("STATIC"), WS_OVERLAPPEDWINDOW);
                let none = WINDOW_EX_STYLE::default();
                CreateWindowExW(
                    none, class, None, style, 0, 0, 300, 200, None, None, None, None,
                )
            }
            .unwrap();
            let show = |command| {
                // SAFETY: the window from above.
                let _ = unsafe { ShowWindow(window, command) };
            };
            let mut all = vec![];
            for command in [SW_SHOW, SW_MAXIMIZE] {
                without_keyboard(|| show(command));
                all.push(found(window));
                show(SW_HIDE);
            }
            show(SW_SHOW);
            all.push(found(window));
            tell.send(all).unwrap();
            loop {
                thread::park();
            }
        });
        let found = told.recv_timeout(Duration::from_secs(20)).unwrap();
        // The last one is a window that the user opens.
        let expected = [
            (false, true, false),
            (false, true, true),
            (true, true, true),
        ];
        assert_eq!(found, expected);
    }
}
