// SPDX-License-Identifier: GPL-3.0-or-later
//! The sounds that Windows plays by itself, such as the one for a key that means nothing to a window. Windows tells of each
//! one, also where nobody can hear it.
use crate::Failure;
use std::{cell::RefCell, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    System::Threading::{GetProcessIdOfThread, OpenThread, THREAD_QUERY_LIMITED_INFORMATION},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{EVENT_SYSTEM_SOUND, WINEVENT_OUTOFCONTEXT},
    },
};

thread_local! {
    /// Windows calls `heard` on the thread that listens.
    static HEARD: RefCell<Vec<Sound>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    /// The thread that caused it.
    pub thread: u32,
    /// The process of that thread, or `None` if the thread was gone before it could be asked.
    pub process: Option<u32>,
}

/// Notes every sound on the desktop of the calling thread, as long as it lives and this thread handles its messages.
pub struct Listener(HWINEVENTHOOK);
impl Listener {
    pub fn start() -> Result<Self, Failure> {
        // SAFETY: The function lives as long as the program; without a module it is called on this thread only.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_SOUND,
                EVENT_SYSTEM_SOUND,
                ptr::null_mut(),
                Some(heard),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_null() {
            return Err(Failure::last("SetWinEventHook"));
        }
        HEARD.take();
        Ok(Self(hook))
    }
    /// The sounds since the last question.
    pub fn take(&self) -> Vec<Sound> {
        HEARD.take()
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: The hook from `start`, on the same thread: a raw pointer keeps the listener there.
        unsafe { UnhookWinEvent(self.0) };
    }
}

unsafe extern "system" fn heard(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    thread: u32,
    _time: u32,
) {
    let process = process_of(thread);
    HEARD.with_borrow_mut(|sounds| sounds.push(Sound { thread, process }));
}

fn process_of(thread: u32) -> Option<u32> {
    // SAFETY: Opens a thread for queries only; the handle is closed below.
    let handle = unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, thread) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: The handle from above, which nobody uses afterwards.
    let process = unsafe {
        let process = GetProcessIdOfThread(handle);
        CloseHandle(handle);
        process
    };
    (process != 0).then_some(process)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::pump;
    use std::time::Duration;
    use windows_sys::{
        Win32::{
            System::Threading::GetCurrentThreadId,
            UI::{
                Accessibility::NotifyWinEvent,
                WindowsAndMessaging::{
                    CreateWindowExW, DestroyWindow, EVENT_SYSTEM_ALERT, HWND_MESSAGE, OBJID_SOUND,
                },
            },
        },
        w,
    };

    /// Tells of a sound without playing one. Other programs can play some meanwhile.
    #[test]
    fn a_sound_comes_with_its_thread_and_its_process_until_nobody_listens() {
        // SAFETY: A window of a class of Windows that is never shown, because its parent is the one for message-only
        // windows. This thread owns it to the end of the test.
        let window = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!window.is_null());
        // SAFETY: The window from above.
        let tell = |event| unsafe { NotifyWinEvent(event, window, OBJID_SOUND, 0) };
        // SAFETY: Takes nothing.
        let thread = unsafe { GetCurrentThreadId() };
        let own = |sound: &Sound| sound.thread == thread;
        let heard = || HEARD.with_borrow(|sounds| sounds.iter().any(own));

        let listener = Listener::start().unwrap();
        // The other event comes first, so it would be there too when the sound is.
        tell(EVENT_SYSTEM_ALERT);
        tell(EVENT_SYSTEM_SOUND);
        assert!(pump(Duration::from_secs(10), heard));
        let sounds: Vec<_> = listener.take().into_iter().filter(own).collect();
        let process = Some(std::process::id());
        assert_eq!(sounds, [Sound { thread, process }]);
        assert!(!heard(), "a sound came twice");

        drop(listener);
        tell(EVENT_SYSTEM_SOUND);
        assert!(!pump(Duration::from_millis(300), heard));
        // SAFETY: The window from above.
        unsafe { DestroyWindow(window) };
    }

    /// No thread has the number 0.
    #[test]
    fn a_thread_that_is_not_there_has_no_process() {
        assert_eq!(process_of(0), None);
    }
}
