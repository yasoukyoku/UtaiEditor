// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the windows are, and what the guardian hears of them, so that the next start of the shell can open them again
//! (docs/dev/shell.md). A place is in pixels of the whole desktop, with the frame of the window.
use serde_json::json;
use utai_protocol::constants::MAX_MESSAGE_BYTES;
use utai_protocol::types::{ShellWindows, WindowPlace};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

/// The rest of a message beside the windows in it is far shorter.
const ROOM_FOR_WINDOWS: usize = MAX_MESSAGE_BYTES as usize - 1024;

/// Where this window is or, while it fills the screen or is in the taskbar, where it goes back to.
pub fn of(window: HWND) -> windows::core::Result<WindowPlace> {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let mut rect = RECT::default();
    // SAFETY: valid out pointers, the first with its size. A window that is gone is an error.
    unsafe {
        GetWindowPlacement(window, &mut placement)?;
        GetWindowRect(window, &mut rect)?;
    }
    let in_taskbar = placement.showCmd == SW_SHOWMINIMIZED.0 as u32;
    let fills = placement.showCmd == SW_SHOWMAXIMIZED.0 as u32;
    if in_taskbar || fills {
        rect = placement.rcNormalPosition;
        // These numbers count from the corner of the work area, which is not that of the screen beside a taskbar at its
        // left or upper edge.
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: valid pointers, the second with its size.
        unsafe {
            let monitor = MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, &mut screen).ok()?;
        }
        let (right, down) = (
            screen.rcWork.left - screen.rcMonitor.left,
            screen.rcWork.top - screen.rcMonitor.top,
        );
        rect.left += right;
        rect.right += right;
        rect.top += down;
        rect.bottom += down;
    }
    Ok(WindowPlace {
        x: rect.left,
        y: rect.top,
        width: (rect.right - rect.left).max(0) as u32,
        height: (rect.bottom - rect.top).max(0) as u32,
        maximized: fills || in_taskbar && placement.flags.contains(WPF_RESTORETOMAXIMIZED),
    })
}

/// Whether a window at this place would be on a screen. One of the screens may be gone since it was there.
pub fn is_on_a_screen(place: &WindowPlace) -> bool {
    let rect = RECT {
        left: place.x,
        top: place.y,
        right: place.x.saturating_add_unsigned(place.width),
        bottom: place.y.saturating_add_unsigned(place.height),
    };
    // SAFETY: a valid pointer.
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) };
    !monitor.is_invalid()
}

/// Puts a window that does not fill the screen there. It stays hidden if it is.
pub fn put(window: HWND, place: &WindowPlace) -> windows::core::Result<()> {
    let quiet = SWP_NOZORDER | SWP_NOACTIVATE;
    let (width, height) = (place.width as i32, place.height as i32);
    // SAFETY: calls with a window of this thread and numbers.
    unsafe {
        // On a screen with another scale the window changes its size by itself as soon as it is there.
        SetWindowPos(window, None, place.x, place.y, 0, 0, quiet | SWP_NOSIZE)?;
        SetWindowPos(window, None, place.x, place.y, width, height, quiet)
    }
}

/// What fits into one message: from the last window on they lose their parameters until it does. The number of those that
/// have lost some.
pub fn fitting(mut windows: ShellWindows) -> (ShellWindows, usize) {
    let mut size = json!(windows).to_string().len();
    let mut without = 0;
    for window in windows.windows.iter_mut().rev() {
        if size <= ROOM_FOR_WINDOWS {
            break;
        }
        if !window.params.is_empty() {
            size -= json!(window.params).to_string().len() - "{}".len();
            window.params.clear();
            without += 1;
        }
    }
    (windows, without)
}

#[cfg(test)]
mod tests {
    use super::*;
    use utai_protocol::types::ShellWindowState;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::w;

    #[test]
    fn a_window_goes_back_to_where_it_was() {
        // Hidden, as a window is before its page has loaded, so nobody sees it.
        // SAFETY: a class of the system and a window of this thread, which is destroyed below.
        let window = unsafe {
            let (class, style) = (w!("STATIC"), WS_OVERLAPPEDWINDOW);
            let none = WINDOW_EX_STYLE::default();
            CreateWindowExW(
                none, class, None, style, 0, 0, 300, 200, None, None, None, None,
            )
        }
        .unwrap();
        let place = WindowPlace {
            x: 40,
            y: 60,
            width: 640,
            height: 480,
            maximized: false,
        };
        put(window, &place).unwrap();
        assert_eq!(of(window).unwrap(), place);
        // SAFETY: the window from above.
        unsafe { DestroyWindow(window) }.unwrap();
        assert!(of(window).is_err());
    }

    #[test]
    fn a_place_beside_every_screen_is_on_none() {
        let place = |x| WindowPlace {
            x,
            y: 10,
            width: 800,
            height: 600,
            maximized: false,
        };
        assert!(is_on_a_screen(&place(10)));
        assert!(!is_on_a_screen(&place(1_000_000)));
        assert!(!is_on_a_screen(&place(i32::MAX)));
    }

    #[test]
    fn windows_that_do_not_fit_lose_their_parameters_from_the_last_one_on() {
        let window = |number, bytes| ShellWindowState {
            number,
            kind: "main".into(),
            params: [("text".to_string(), json!("x".repeat(bytes)))].into(),
            place: None,
        };
        let told = |count| ShellWindows {
            windows: (1..=count).map(|number| window(number, 16_000)).collect(),
            next: count + 1,
        };
        let few = told(60);
        assert_eq!(fitting(few.clone()), (few, 0));
        let (many, without) = fitting(told(80));
        assert!(json!(many).to_string().len() <= ROOM_FOR_WINDOWS);
        let kept: Vec<_> = many
            .windows
            .iter()
            .map(|each| each.params.is_empty())
            .collect();
        let expected: Vec<_> = (0..80).map(|at| at >= 80 - without).collect();
        assert_eq!(kept, expected);
        // The windows themselves are all there, and no more than needed has lost its parameters.
        assert_eq!((many.windows.len(), many.next), (80, 81));
        assert!((14..20).contains(&without), "{without}");
    }
}
