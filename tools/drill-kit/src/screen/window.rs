// SPDX-License-Identifier: GPL-3.0-or-later
//! The window that is in front, and one of our own with an edit field, which counts what an input method tells it.
use crate::{Failure, guard::Permit, keys::Injected, typing::Target};
use std::{
    ptr,
    sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            Input::{
                Ime::{ImmGetContext, ImmGetConversionStatus, ImmGetOpenStatus, ImmReleaseContext},
                KeyboardAndMouse::{
                    GetFocus, GetKeyboardLayout, GetKeyboardLayoutList, HKL, SetFocus,
                    VK_PROCESSKEY,
                },
            },
            WindowsAndMessaging::*,
        },
    },
    w,
};

const WIDTH: i32 = 640;
const HEIGHT: i32 = 160;

static STARTED: AtomicU32 = AtomicU32::new(0);
static ENDED: AtomicU32 = AtomicU32::new(0);
static KEYS: AtomicU32 = AtomicU32::new(0);
static PROCESSED: AtomicU32 = AtomicU32::new(0);
/// Whether the field keeps a letter that comes with Alt.
static KEEPS_ALT: AtomicBool = AtomicBool::new(false);

/// What the field was told since the start of the program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Compositions that began and that ended.
    pub started: u32,
    pub ended: u32,
    /// Keys that went down, and those of them that the input method took for itself.
    pub keys: u32,
    pub processed: u32,
}
impl Counts {
    pub fn now() -> Self {
        Self {
            started: STARTED.load(Relaxed),
            ended: ENDED.load(Relaxed),
            keys: KEYS.load(Relaxed),
            processed: PROCESSED.load(Relaxed),
        }
    }
    pub fn since(self, before: Self) -> Self {
        Self {
            started: self.started - before.started,
            ended: self.ended - before.ended,
            keys: self.keys - before.keys,
            processed: self.processed - before.processed,
        }
    }
    pub fn composing(self) -> bool {
        self.started > self.ended
    }
}

/// Why no key can be sent to the field.
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    /// Another window is in front, of this class. Its title is not read, because it can hold what somebody works on.
    Behind(String),
    /// The right window is in front, but its field does not have the focus.
    NoFocus,
    /// The field still has the focus, although something else in the window should have it.
    KeptFocus,
    /// The right window is in front, but no key arrives in it.
    Deaf,
    Failed(Failure),
    /// The page of a shell could not be read.
    Page(String),
}

/// A window that has to be in front, because keys go to the one that is. It can belong to another program.
#[derive(Clone, Copy)]
pub struct Front(HWND);
impl Front {
    /// `handle` is the number of the window.
    pub fn new(_permit: &Permit, handle: isize) -> Self {
        Self(handle as HWND)
    }
    pub fn check(self) -> Result<(), Stop> {
        // SAFETY: Plain query.
        let front = unsafe { GetForegroundWindow() };
        if front == self.0 {
            Ok(())
        } else {
            Err(Stop::Behind(class(front)))
        }
    }
    /// Asks until `ready` agrees. Windows can keep another window in front, so this asks more than once.
    pub fn come(self, input: &Injected, ready: impl Fn() -> Result<(), Stop>) -> Result<(), Stop> {
        for _ in 0..3 {
            // SAFETY: Fails for a window that is gone.
            unsafe { SetForegroundWindow(self.0) };
            if pump(Duration::from_secs(1), || ready().is_ok()) {
                return Ok(());
            }
            input.touch().map_err(Stop::Failed)?;
        }
        ready()
    }

    /// The window with the focus and its thread, which can be one of the web engine, or else the window itself.
    fn focus(self) -> (HWND, u32) {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: A writable record with its size; the other calls are plain queries.
        unsafe {
            let own = GetWindowThreadProcessId(self.0, ptr::null_mut());
            let known = GetGUIThreadInfo(own, &mut info) != 0 && !info.hwndFocus.is_null();
            let focus = if known { info.hwndFocus } else { self.0 };
            (focus, GetWindowThreadProcessId(focus, ptr::null_mut()))
        }
    }
    /// Asks as the language bar of Windows does. The answer shows in `language`.
    pub fn request_language(self, language: u16) -> Result<(), String> {
        let layouts = layouts().map_err(|failure| failure.to_string())?;
        let layout = of_language(&layouts, language)
            .ok_or("Windows has loaded no keyboard layout of the language")?;
        // SAFETY: Fails for a window that is gone; the message carries a layout by value.
        let posted = unsafe {
            PostMessageW(
                self.focus().0,
                WM_INPUTLANGCHANGEREQUEST,
                0,
                layout as LPARAM,
            )
        };
        if posted == 0 {
            return Err(Failure::last("PostMessageW").to_string());
        }
        Ok(())
    }
    /// The input language of the thread that gets the keys.
    pub fn language(self) -> u16 {
        // SAFETY: Plain query.
        language_of(unsafe { GetKeyboardLayout(self.focus().1) })
    }
}

/// What the input method says of itself: whether it is on, and its conversion mode (`IME_CMODE_NATIVE` and the others), if
/// it gives one.
#[derive(Clone, Copy, Debug)]
pub struct Mode {
    pub open: bool,
    pub conversion: Option<u32>,
}

pub struct Field {
    window: HWND,
    edit: HWND,
}
impl Field {
    /// Shows the window above all others. The calling thread owns it and has to call `pump`.
    pub fn show(_permit: &Permit) -> Result<Self, Failure> {
        // SAFETY: Set before the first window of the program. A failure leaves only the size of the window different.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_procedure),
            // SAFETY: The handle of the program itself.
            hInstance: unsafe { GetModuleHandleW(ptr::null()) },
            lpszClassName: w!("utai-shell-screen"),
            ..Default::default()
        };
        // SAFETY: A complete class whose names live as long as the program.
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err(Failure::last("RegisterClassW"));
        }
        // SAFETY: The class registered above; the window belongs to this thread and is destroyed by `drop`.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                class.lpszClassName,
                w!("shell-screen"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                WIDTH,
                HEIGHT,
                ptr::null_mut(),
                ptr::null_mut(),
                class.hInstance,
                ptr::null(),
            )
        };
        if window.is_null() {
            return Err(Failure::last("CreateWindowExW"));
        }
        let mut field = Self {
            window,
            edit: ptr::null_mut(),
        };
        field.edit = edit(window)?;
        // SAFETY: A live window of this thread.
        unsafe { ShowWindow(window, SW_SHOWNORMAL) };
        Ok(field)
    }

    /// A field that is never shown, because its parent is the one for message-only windows.
    #[cfg(test)]
    pub fn unseen() -> Self {
        let edit = edit(HWND_MESSAGE).unwrap();
        Self { window: edit, edit }
    }

    pub fn front(&self, permit: &Permit) -> Front {
        Front::new(permit, self.window as isize)
    }
    pub fn mode(&self) -> Mode {
        let (mut conversion, mut sentence) = (0, 0);
        // SAFETY: A live window of this thread and writable numbers; the context is given back. Without one the calls fail.
        unsafe {
            let context = ImmGetContext(self.edit);
            let open = ImmGetOpenStatus(context) != 0;
            let given = ImmGetConversionStatus(context, &mut conversion, &mut sentence) != 0;
            ImmReleaseContext(self.edit, context);
            Mode {
                open,
                conversion: given.then_some(conversion),
            }
        }
    }
    pub fn text(&self) -> String {
        text(self.edit)
    }
    /// Whether a letter with Alt stays in the field. Otherwise the field hands it to Windows, as a window does with a key
    /// that means nothing to it, and Windows plays a sound.
    pub fn keep_alt(&self, keep: bool) {
        KEEPS_ALT.store(keep, Relaxed);
    }
    pub fn clear(&self) {
        // SAFETY: A live window and a terminated text.
        unsafe { SetWindowTextW(self.edit, w!("")) };
    }
}
impl Target for Field {
    const ARRIVAL: Duration = Duration::from_secs(1);
    fn ready(&self) -> Result<(), Stop> {
        Front(self.window).check()?;
        // SAFETY: Plain query.
        if unsafe { GetFocus() } == self.edit {
            Ok(())
        } else {
            Err(Stop::NoFocus)
        }
    }
    fn counts(&mut self) -> Result<Counts, Stop> {
        Ok(Counts::now())
    }
    fn rest(&mut self) {
        let before = Counts::now();
        pump(Duration::from_millis(20), || Counts::now() != before);
    }
}
impl Drop for Field {
    fn drop(&mut self) {
        // SAFETY: The window of this thread, made by `show`; its field goes with it.
        unsafe { DestroyWindow(self.window) };
    }
}

fn class(window: HWND) -> String {
    let mut class = [0_u16; 256];
    // SAFETY: A writable buffer with its length; without a window the call fails and leaves it empty.
    unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) };
    crate::text(&class)
}

/// The keyboard layouts that Windows has loaded for the languages of the user.
fn layouts() -> Result<Vec<HKL>, Failure> {
    let mut layouts = [ptr::null_mut(); 64];
    // SAFETY: A writable array with its length.
    let count = unsafe { GetKeyboardLayoutList(layouts.len() as i32, layouts.as_mut_ptr()) };
    if count <= 0 {
        return Err(Failure::last("GetKeyboardLayoutList"));
    }
    Ok(layouts.into_iter().take(count as usize).collect())
}
/// The lower half of a layout names its language.
fn language_of(layout: HKL) -> u16 {
    layout as usize as u16
}
fn of_language(layouts: &[HKL], language: u16) -> Option<HKL> {
    layouts
        .iter()
        .copied()
        .find(|layout| language_of(*layout) == language)
}

/// Handles messages until `done` holds, and says whether it did within the limit.
pub fn pump(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + limit;
    loop {
        let mut message = MSG::default();
        // SAFETY: A writable message; it is handled on the thread that got it.
        let got = unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0;
        if got {
            // SAFETY: The message from above.
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if done() {
            return true;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        if !got {
            // Not all that `done` can look at comes with a message, so the wait is short.
            let wait = left.min(Duration::from_millis(20)).as_millis() as u32;
            // SAFETY: Waits for input only, without a handle.
            unsafe {
                MsgWaitForMultipleObjectsEx(0, ptr::null(), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            };
        }
    }
}

fn edit(parent: HWND) -> Result<HWND, Failure> {
    // SAFETY: A class of Windows and a live parent of this thread, which destroys the field with itself.
    let edit = unsafe {
        CreateWindowExW(
            0,
            w!("EDIT"),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL as u32,
            0,
            0,
            WIDTH / 2,
            HEIGHT / 4,
            parent,
            ptr::null_mut(),
            GetModuleHandleW(ptr::null()),
            ptr::null(),
        )
    };
    if edit.is_null() {
        return Err(Failure::last("CreateWindowExW EDIT"));
    }
    // SAFETY: The new window of this thread, before it gets a message: its own procedure is kept where ours finds it.
    unsafe {
        SetWindowLongPtrW(edit, GWLP_USERDATA, GetWindowLongPtrW(edit, GWLP_WNDPROC));
        SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_procedure as *const () as isize);
    }
    Ok(edit)
}

fn text(edit: HWND) -> String {
    let mut text = [0_u16; 1024];
    // SAFETY: A live window and a writable buffer with its length.
    unsafe { GetWindowTextW(edit, text.as_mut_ptr(), text.len() as i32) };
    crate::text(&text)
}

unsafe extern "system" fn window_procedure(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    if message == WM_SETFOCUS {
        // SAFETY: The only child of the window is the field.
        unsafe { SetFocus(GetWindow(window, GW_CHILD)) };
        return 0;
    }
    // SAFETY: Passes on what Windows gave.
    unsafe { DefWindowProcW(window, message, w, l) }
}

unsafe extern "system" fn edit_procedure(
    edit: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    count(message, w);
    if keeps(message) {
        return 0;
    }
    // SAFETY: `edit` keeps the procedure of the class here before this one can be called.
    unsafe {
        let own = std::mem::transmute::<isize, WNDPROC>(GetWindowLongPtrW(edit, GWLP_USERDATA));
        CallWindowProcW(own, edit, message, w, l)
    }
}

/// The letter comes as this message after the one of its key.
fn keeps(message: u32) -> bool {
    message == WM_SYSCHAR && KEEPS_ALT.load(Relaxed)
}

fn count(message: u32, w: WPARAM) {
    match message {
        WM_IME_STARTCOMPOSITION => {
            STARTED.fetch_add(1, Relaxed);
        }
        WM_IME_ENDCOMPOSITION => {
            ENDED.fetch_add(1, Relaxed);
        }
        // Alt, and a key that comes with it, have a message of their own.
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            KEYS.fetch_add(1, Relaxed);
            if w == WPARAM::from(VK_PROCESSKEY) {
                PROCESSED.fetch_add(1, Relaxed);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;

    /// The messages of a composition do not go to the field, because Windows could show a window for them.
    #[test]
    fn the_field_counts_compositions_and_keys_and_keeps_its_text() {
        let field = Field::unseen();
        let edit = field.edit;
        // SAFETY: The window from above, on its own thread.
        let tell = |message, key: u16| unsafe {
            SendMessageW(edit, message, WPARAM::from(key), 0);
        };
        let before = Counts::now();
        tell(WM_KEYDOWN, VK_PROCESSKEY);
        count(WM_IME_STARTCOMPOSITION, 0);
        assert!(Counts::now().since(before).composing());
        tell(WM_KEYDOWN, u16::from(b'K'));
        tell(WM_CHAR, 0x304B);
        count(WM_IME_ENDCOMPOSITION, 0);
        // A key with Alt. It does not go to the field, because Windows could play a sound for it.
        count(WM_SYSKEYDOWN, b'Q'.into());
        let counts = Counts::now().since(before);
        let expected = Counts {
            started: 1,
            ended: 1,
            keys: 3,
            processed: 1,
        };
        assert_eq!(counts, expected);
        assert!(!counts.composing());
        assert_eq!(field.text(), "\u{304B}");
    }

    /// Only the decision: a letter that the field does not keep would play a sound.
    #[test]
    fn a_field_keeps_a_letter_with_alt_only_when_it_is_told_to() {
        let field = Field::unseen();
        assert!(!keeps(WM_SYSCHAR));
        field.keep_alt(true);
        assert!(keeps(WM_SYSCHAR));
        assert!(
            ![WM_CHAR, WM_KEYDOWN, WM_SYSKEYDOWN, WM_SYSCOMMAND]
                .map(keeps)
                .contains(&true)
        );
        field.keep_alt(false);
        assert!(!keeps(WM_SYSCHAR));
    }

    /// `request_language` is not called, because it would change the language of this thread.
    #[test]
    fn a_window_that_never_had_the_focus_stands_for_itself() {
        let field = Field::unseen();
        let front = Front(field.window);
        assert!(matches!(front.check(), Err(Stop::Behind(_))));
        // SAFETY: Plain queries of this thread.
        let (thread, layout) = unsafe { (GetCurrentThreadId(), GetKeyboardLayout(0)) };
        assert_eq!(front.focus(), (field.window, thread));
        assert_eq!(front.language(), language_of(layout));
    }

    #[test]
    fn a_layout_is_found_by_its_language() {
        let layouts = [0x0409_0409, 0xE001_0411_usize, 0x0804_0804].map(|it| it as HKL);
        assert_eq!(of_language(&layouts, 0x0411), Some(layouts[1]));
        assert_eq!(of_language(&layouts, 0x0804), Some(layouts[2]));
        assert_eq!(of_language(&layouts, 0x0412), None);
        assert!(!super::layouts().unwrap().is_empty());
    }

    #[test]
    fn a_pump_ends_with_its_limit_or_with_the_condition() {
        let start = Instant::now();
        assert!(!pump(Duration::from_millis(50), || false));
        assert!(start.elapsed() >= Duration::from_millis(50));
        assert!(pump(Duration::from_secs(5), || true));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
