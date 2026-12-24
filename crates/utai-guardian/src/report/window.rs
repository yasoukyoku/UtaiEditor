// SPDX-License-Identifier: GPL-3.0-or-later
//! The report window: a plain window with standard controls (docs/dev/report-window.md). It makes itself active only where
//! [`Notice::to_the_front`] says so. Everything here belongs to the thread that made it.
use super::{
    state::{Attention, Button, Notice, Situation, State, Stop, View, could_be_read},
    texts::{Language, Words, words},
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    io, mem,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
    rc::Rc,
    time::Instant,
};
use utai_supervise::{Error, Result};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::*,
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            },
            LibraryLoader::{GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            StationsAndDesktops::{
                GetProcessWindowStation, GetThreadDesktop, GetUserObjectInformationW, UOI_FLAGS,
                UOI_IO, USEROBJECTFLAGS,
            },
            SystemServices::SS_ICON,
            Threading::GetCurrentThreadId,
            Variant::{VARIANT, VT_I4},
        },
        UI::{
            Accessibility::{CLSID_AccPropServices, LiveSetting_Property_GUID, NotifyWinEvent},
            Controls::LoadIconWithScaleDown,
            HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow, SystemParametersInfoForDpi},
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, IsWindowEnabled, SetFocus},
            Shell::{
                DefSubclassProc, QUNS_BUSY, QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE,
                QUNS_RUNNING_D3D_FULL_SCREEN, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
                SHELLEXECUTEINFOW, SHQueryUserNotificationState, SetWindowSubclass,
                ShellExecuteExW,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, GUID, HRESULT, PCWSTR},
};

/// The libraries of Windows that only the window needs, with a space between two. The linker makes the program load each
/// one at the first call into it, and a library that is missing then would end the program with an exception. build.rs
/// gives the names to the linker and to this file, so that both have the same.
const LIBRARIES: &str = env!("REPORT_LIBRARIES");
const TITLE: &str = "UtaiEditor";
const CLASS: &str = "UtaiEditorReport";
/// The number of the control with the text, by which a screen reader and the tests find it. Those of the buttons are in
/// [`id`].
const WORDS: i32 = 200;
const BUTTONS: [Button; 4] = [Button::Stop, Button::TryAgain, Button::Logs, Button::Exit];
const STYLE: WINDOW_STYLE = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
/// Comes once a second.
const SECOND: usize = 1;
const WAKE: u32 = WM_APP;
/// How often the taskbar button flashes.
const FLASHES: u32 = 3;
/// A long path has no place for a break, so the text breaks it anywhere, as an edit control does.
const WRAPPED: DRAW_TEXT_FORMAT = DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;

fn id(button: Button) -> i32 {
    match button {
        Button::Stop => 101,
        Button::TryAgain => 102,
        Button::Logs => 103,
        Button::Exit => 104,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn failed(call: &'static str) -> Error {
    Error {
        call,
        os_error: io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32,
        cleanup: vec![],
    }
}

/// Loads the libraries of the window from the folder of Windows. It has to come before the first call of anything else
/// in this file.
pub fn load() -> Result<()> {
    LIBRARIES.split(' ').try_for_each(load_one)
}

fn load_one(name: &str) -> Result<()> {
    let name = wide(name);
    // SAFETY: The name ends with a NUL. The library stays loaded.
    let library =
        unsafe { LoadLibraryExW(name.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if library.is_null() {
        return Err(failed("LoadLibraryExW report window"));
    }
    Ok(())
}

/// Makes this process one that has to do with windows, as an ordinary program is from its start on. Windows lets a program
/// put a window in front only if the program in front has started it or hands it that right, and a process without this
/// library has no part in that.
pub fn take_part() -> Result<()> {
    load_one("user32.dll")
}

/// Hands on to a process the right to put its window in front. This one has it for as long as the user has done nothing
/// else since the start of the program.
pub fn let_to_the_front(pid: u32) -> Result<()> {
    take_part()?;
    // SAFETY: Takes a number, and the library is loaded.
    match unsafe { AllowSetForegroundWindow(pid) } {
        0 => Err(failed("AllowSetForegroundWindow")),
        _ => Ok(()),
    }
}

/// Whether Windows signs the user out or shuts down. If the library that knows it cannot be loaded, this says no.
pub fn signs_out() -> bool {
    // SAFETY: The call has no conditions, and its library is loaded.
    take_part().is_ok() && unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0
}

/// Why nobody would see a window of this thread: a service has a window station without a screen, and the desktop gets no
/// input while the machine is locked, or if it is one that a program has made for itself. [`load`] has to come first.
pub fn unseen() -> Option<&'static str> {
    let mut station = USEROBJECTFLAGS::default();
    let mut gets_input: BOOL = 0;
    // SAFETY: The outputs are live and have the sizes that are given. Neither handle is this function's to close.
    let (asked_station, asked_desktop) = unsafe {
        (
            GetUserObjectInformationW(
                GetProcessWindowStation(),
                UOI_FLAGS,
                (&raw mut station).cast(),
                size_of::<USEROBJECTFLAGS>() as u32,
                ptr::null_mut(),
            ),
            GetUserObjectInformationW(
                GetThreadDesktop(GetCurrentThreadId()),
                UOI_IO,
                (&raw mut gets_input).cast(),
                size_of::<BOOL>() as u32,
                ptr::null_mut(),
            ),
        )
    };
    if asked_station == 0 || station.dwFlags & WSF_VISIBLE as u32 == 0 {
        return Some("windowStation");
    }
    (asked_desktop == 0 || gets_input == 0).then_some("desktop")
}

/// Opens a folder in Explorer and waits until it has taken the request.
pub fn open(folder: &Path) -> Result<()> {
    // With a separator at its end the name cannot mean a program beside the folder.
    let folder: Vec<_> = folder
        .join("")
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    // SAFETY: The structure and the name are live. Extensions of Explorer want COM on the thread, which is a new one.
    let opened = unsafe {
        CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
        ShellExecuteExW(&mut SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpFile: folder.as_ptr(),
            nShow: SW_SHOWNORMAL,
            ..mem::zeroed()
        })
    };
    if opened == 0 {
        return Err(failed("ShellExecuteExW log folder"));
    }
    Ok(())
}

/// What the owner of the window hears from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The user has pressed a button.
    Pressed(Button),
    /// The user has pressed the close box of a state that lasts, where it is an exit.
    Closed,
    /// Another second has passed, and this thread still comes round.
    Second,
    /// [`Waker::wake`] was called.
    Woken,
}
type Owner = Box<dyn Fn(&Window, Event)>;

/// Tells the thread of the window from another one that there is something to do.
pub struct Waker(isize);

impl Waker {
    pub fn wake(&self) {
        // SAFETY: A message without pointers. If the window is gone, the call fails, and nobody waits for it.
        unsafe { PostMessageW(self.0 as HWND, WAKE, 0, 0) };
    }
}

/// While this is there, no window of this thread becomes active. The flags against it do not suffice: now and then
/// `SW_SHOWNOACTIVATE` opens the window from its taskbar button and gives it the keyboard all the same.
struct Quiet(HHOOK);

impl Quiet {
    fn new() -> Self {
        // SAFETY: The procedure has the right form, and the hook is only for this thread. Without it the flags are left.
        Self(unsafe {
            SetWindowsHookExW(
                WH_CBT,
                Some(refuse_activation),
                ptr::null_mut(),
                GetCurrentThreadId(),
            )
        })
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        // SAFETY: The hook is this value's own, or null, which only fails.
        unsafe { UnhookWindowsHookEx(self.0) };
    }
}

unsafe extern "system" fn refuse_activation(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HCBT_ACTIVATE as i32 {
        return 1;
    }
    // SAFETY: These are the arguments that Windows gave.
    unsafe { CallNextHookEx(ptr::null_mut(), code, w, l) }
}

/// The fonts of one scaling.
struct Fonts {
    head: HFONT,
    text: HFONT,
}

impl Fonts {
    fn new(dpi: u32) -> Self {
        // SAFETY: Every field of the structure may be zero, and its size is in it. Fonts that could not be made are null,
        // and Windows then draws with its own one.
        unsafe {
            let mut metrics = NONCLIENTMETRICSW {
                cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
                ..mem::zeroed()
            };
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&raw mut metrics).cast(),
                0,
                dpi,
            );
            let text = CreateFontIndirectW(&metrics.lfMessageFont);
            let mut head = metrics.lfMessageFont;
            head.lfHeight = head.lfHeight * 4 / 3;
            head.lfWeight = FW_SEMIBOLD as i32;
            Self {
                head: CreateFontIndirectW(&head),
                text,
            }
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: Both are fonts of this structure, and no control has them any more.
        unsafe {
            DeleteObject(self.head);
            DeleteObject(self.text);
        }
    }
}

/// The size of a text in a font: wrapped at a width, or in one line with an access key.
fn measure(font: HFONT, text: &str, width: Option<i32>) -> SIZE {
    let text = wide(text);
    let mut area = RECT {
        right: width.unwrap_or(0),
        ..RECT::default()
    };
    let form = if width.is_some() {
        WRAPPED
    } else {
        DT_SINGLELINE
    };
    // SAFETY: The context is this function's own, and the font is taken out of it before it goes.
    unsafe {
        let context = CreateCompatibleDC(ptr::null_mut());
        let before = SelectObject(context, font);
        DrawTextW(context, text.as_ptr(), -1, &mut area, DT_CALCRECT | form);
        SelectObject(context, before);
        DeleteDC(context);
    }
    SIZE {
        cx: area.right,
        cy: area.bottom,
    }
}

#[derive(Clone, Copy)]
struct Area {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

/// Where everything stands in the window, in pixels.
struct Layout {
    size: SIZE,
    icon: Area,
    words: Area,
    buttons: Vec<(Button, Area)>,
}

fn pixels(length: i32, dpi: u32) -> i32 {
    length * dpi as i32 / 96
}

/// The parts of the text from the top down: the font, the words and the gap above them.
fn parts<'a>(words: &'a Words, fonts: &Fonts) -> impl Iterator<Item = (HFONT, &'a str, i32)> {
    let all = [
        (fonts.head, words.head, 0),
        (fonts.text, words.body.as_str(), 8),
        (fonts.text, words.note.unwrap_or_default(), 12),
    ];
    all.into_iter().filter(|(_, part, _)| !part.is_empty())
}

/// The row of buttons decides the width, but it is not less than 420; the texts wrap in it. `room` is the greatest width
/// that the screen has for it. Where the row is wider, the buttons go on in a further one.
fn layout(
    view: &View,
    words: &Words,
    language: Language,
    fonts: &Fonts,
    dpi: u32,
    room: i32,
) -> Layout {
    let px = |length| pixels(length, dpi);
    let (margin, gap, icon) = (px(20), px(8), px(32));
    let widths: Vec<_> = view
        .buttons()
        .into_iter()
        .map(|button| {
            let width = |label| measure(fonts.text, label, None).cx;
            let label = width(language.label(button));
            // Its label changes when the playback stops, and the row stays as it is.
            let label = match button {
                Button::Stop => label.max(width(language.stopped())),
                _ => label,
            };
            (button, (label + px(28)).max(px(88)))
        })
        .collect();
    let length =
        |row: &[(Button, i32)]| row.iter().map(|(_, width)| width + gap).sum::<i32>() - gap;
    let widest = widths.iter().map(|(_, width)| *width).max().unwrap_or(0);
    let inner = length(&widths).max(px(420)).min(room - 2 * margin);
    let inner = inner.max(widest);
    let mut rows: Vec<Vec<(Button, i32)>> = vec![vec![]];
    for (button, width) in widths {
        let last = rows.last_mut().expect("there is always one");
        if last.is_empty() || length(last) + gap + width <= inner {
            last.push((button, width));
        } else {
            rows.push(vec![(button, width)]);
        }
    }
    let left = margin + icon + px(14);
    let width = margin + inner - left;
    let height = parts(words, fonts)
        .map(|(font, part, above)| px(above) + measure(font, part, Some(width)).cy)
        .sum();
    let below = margin + icon.max(height);
    let area = |left, top, width, height| Area {
        left,
        top,
        width,
        height,
    };
    // Windows can make its texts larger without the rest.
    let button_height = px(28).max(measure(fonts.text, "X", None).cy + px(12));
    let mut buttons = vec![];
    let mut top = below + px(20);
    for row in rows {
        let mut left = margin + inner - length(&row);
        for (button, width) in row {
            buttons.push((button, area(left, top, width, button_height)));
            left += width + gap;
        }
        top += button_height + gap;
    }
    let end = buttons
        .last()
        .map_or(below, |(_, place)| place.top + place.height);
    Layout {
        size: SIZE {
            cx: inner + 2 * margin,
            cy: end + margin,
        },
        icon: area(margin, margin, icon, icon),
        words: area(left, margin, width, height),
        buttons,
    }
}

/// The picture of a state: an error where the user has to do something, a warning where the window is gone.
fn icon(state: State) -> PCWSTR {
    match state {
        State::Away | State::Hung => IDI_WARNING,
        State::Slow | State::Ending => IDI_INFORMATION,
        _ => IDI_ERROR,
    }
}

/// What is on the screen.
struct Shown {
    view: View,
    words: Words,
    since: Instant,
}

pub struct Window {
    frame: HWND,
    picture: HWND,
    words: HWND,
    language: Language,
    owner: Owner,
    situation: fn() -> Situation,
    dpi: Cell<u32>,
    fonts: RefCell<Fonts>,
    icon: Cell<HICON>,
    shown: RefCell<Option<Shown>>,
    /// Nothing is left to say, and the window goes when it was there long enough.
    going: Cell<bool>,
    attention: RefCell<Attention>,
    ended: Cell<bool>,
    /// Screen readers are told of each new text.
    pub announced: bool,
}

impl Window {
    /// Makes the window, which stays hidden until it has something to show. [`load`] has to come first.
    pub fn new(language: Language, owner: Owner) -> Result<Rc<Self>> {
        Self::with_situation(language, owner, situation)
    }

    fn with_situation(
        language: Language,
        owner: Owner,
        situation: fn() -> Situation,
    ) -> Result<Rc<Self>> {
        let class = wide(CLASS);
        // SAFETY: The strings and the structure outlive the calls, and the procedure has the right form.
        let (frame, instance) = unsafe {
            let instance = GetModuleHandleW(ptr::null());
            // It fails if this process already has the class, which is then the same.
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
                hIcon: LoadIconW(ptr::null_mut(), IDI_APPLICATION),
                hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
                lpszClassName: class.as_ptr(),
                ..mem::zeroed()
            });
            let frame = CreateWindowExW(
                0,
                class.as_ptr(),
                wide(TITLE).as_ptr(),
                STYLE,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            (frame, instance)
        };
        if frame.is_null() {
            return Err(failed("CreateWindowExW report window"));
        }
        let child = |class: &str, style: WINDOW_STYLE, id: i32| {
            // SAFETY: The strings outlive the call, and the parent belongs to this thread.
            unsafe {
                CreateWindowExW(
                    0,
                    wide(class).as_ptr(),
                    ptr::null(),
                    WS_CHILD | style,
                    0,
                    0,
                    0,
                    0,
                    frame,
                    id as isize as HMENU,
                    instance,
                    ptr::null(),
                )
            }
        };
        let picture = child("STATIC", WS_VISIBLE | SS_ICON, 0);
        // Everything that is said is one text for a screen reader, in two fonts.
        let words = child("STATIC", WS_VISIBLE, WORDS);
        // SAFETY: The procedure has the right form and lives as long as the program.
        unsafe { SetWindowSubclass(words, Some(words_procedure), 0, 0) };
        let buttons = BUTTONS.map(|button| {
            child(
                "BUTTON",
                WS_TABSTOP | BS_PUSHBUTTON as WINDOW_STYLE,
                id(button),
            )
        });
        // SAFETY: The window is there.
        let dpi = unsafe { GetDpiForWindow(frame) };
        let window = Rc::new(Self {
            frame,
            picture,
            words,
            language,
            owner,
            situation,
            dpi: Cell::new(dpi),
            fonts: RefCell::new(Fonts::new(dpi)),
            icon: Cell::new(ptr::null_mut()),
            shown: RefCell::default(),
            going: Cell::new(false),
            attention: RefCell::default(),
            ended: Cell::new(false),
            announced: make_live(words),
        });
        if [picture, words]
            .iter()
            .chain(&buttons)
            .any(|control| control.is_null())
        {
            return Err(failed("CreateWindowExW report control"));
        }
        // SAFETY: The value does not move in its `Rc`. Its `drop` takes the pointer away again before the value goes.
        unsafe { SetWindowLongPtrW(frame, GWLP_USERDATA, Rc::as_ptr(&window) as isize) };
        // SAFETY: The window is there, and its procedure gets the timer.
        if unsafe { SetTimer(frame, SECOND, 1000, None) } == 0 {
            return Err(failed("SetTimer report window"));
        }
        Ok(window)
    }

    pub fn waker(&self) -> Waker {
        Waker(self.frame as isize)
    }

    /// Serves the window until [`Self::end`] and returns its code.
    pub fn run(&self) -> i32 {
        // SAFETY: The structure is live, and the windows belong to this thread.
        unsafe {
            let mut message = mem::zeroed::<MSG>();
            loop {
                match GetMessageW(&mut message, ptr::null_mut(), 0, 0) {
                    0 => return message.wParam as i32,
                    // Only a wrong argument does this.
                    -1 => return 1,
                    _ => self.handle(&message),
                }
            }
        }
    }

    fn handle(&self, message: &MSG) {
        let mut message = *message;
        // Without this bit Alt is not down: a letter comes so too when nothing has the keyboard, as in the taskbar.
        let with_alt = message.message == WM_SYSCHAR && message.lParam & 1 << 29 != 0;
        // A dialog looks for the button of an access key from a control on. From the window itself it finds none.
        if with_alt && message.hwnd == self.frame {
            message.hwnd = self.words;
        }
        // SAFETY: The message is one of this thread. The first call sees to the keys of a dialog.
        unsafe {
            // For a dialog a letter alone is an access key too. Somebody who types would press a button with it.
            if message.message == WM_CHAR || IsDialogMessageW(self.frame, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// Lets [`Self::run`] return with this code. Only the first call counts.
    pub fn end(&self, code: i32) {
        if !self.ended.replace(true) {
            // SAFETY: Takes a number.
            unsafe { PostQuitMessage(code) };
        }
    }

    fn control(&self, id: i32) -> HWND {
        // SAFETY: The window belongs to this thread.
        unsafe { GetDlgItem(self.frame, id) }
    }

    /// Shows a report, or changes the one that is there. The window becomes active only for a start that failed at once.
    pub fn show(&self, view: View) {
        let quiet = Quiet::new();
        self.going.set(false);
        let words = words(&view, self.language);
        let before = self.shown.take();
        let comes_up = before.is_none();
        let is_new = (before.as_ref()).is_none_or(|before| before.view.state != view.state);
        let says_new = (before.as_ref()).is_none_or(|before| before.words != words);
        let place = view.place.clone();
        // A button that goes, or takes no more keys, gives the keyboard to the window itself and not to the next button:
        // the second press of an impatient user would otherwise be an exit.
        let had_focus = self.has_focus();
        self.set_icon(view.state);
        self.set_buttons(&view);
        // SAFETY: The string outlives the call, and the controls belong to this thread.
        unsafe {
            if says_new {
                // Only screen readers get this text, and they take a single `&`, as a path can have one, for the mark of
                // an access key. What is on the screen is drawn.
                let fonts = self.fonts.borrow();
                let text: Vec<_> = parts(&words, &fonts).map(|(_, part, _)| part).collect();
                let text = text.join("\n").replace('&', "&&");
                SetWindowTextW(self.words, wide(&text).as_ptr());
                InvalidateRect(self.words, ptr::null(), 0);
            }
            if had_focus && !(self.has_focus() && IsWindowEnabled(GetFocus()) != 0) {
                SetFocus(self.frame);
            }
        }
        let since = before.map_or_else(Instant::now, |before| before.since);
        self.shown.replace(Some(Shown { view, words, since }));
        let mut notice = Notice::default();
        if is_new {
            let shown = self.shown.borrow();
            let view = &shown.as_ref().expect("it was just put there").view;
            let now = (self.situation)();
            notice = self.attention.borrow_mut().shown(view, comes_up, now);
        }
        if comes_up {
            self.come_up(place.map(|place| RECT {
                left: place.x,
                top: place.y,
                right: place.x.saturating_add_unsigned(place.width),
                bottom: place.y.saturating_add_unsigned(place.height),
            }));
            // SAFETY: The window belongs to this thread. Neither way makes it active; the first call of `ShowWindow`
            // in a process may do something else than it is told, so the usual way is another call.
            unsafe {
                if notice.minimised {
                    ShowWindow(self.frame, SW_SHOWMINNOACTIVE);
                } else {
                    // It is still in the taskbar if the last report went while it was there.
                    if IsIconic(self.frame) != 0 {
                        ShowWindow(self.frame, SW_SHOWNOACTIVATE);
                    }
                    let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
                    SetWindowPos(self.frame, HWND_TOP, 0, 0, 0, 0, still);
                }
            }
        } else {
            self.resize(None);
        }
        self.act(notice);
        if says_new {
            // SAFETY: The control is there. Without a listener the call does nothing.
            unsafe { NotifyWinEvent(EVENT_OBJECT_LIVEREGIONCHANGED, self.words, OBJID_CLIENT, 0) };
        }
        drop(quiet);
        if notice.to_the_front {
            // SAFETY: The window belongs to this thread. If Windows refuses it, the taskbar button flashes.
            unsafe { SetForegroundWindow(self.frame) };
        }
    }

    /// Nothing is left to say. The window goes, but not before it could be read.
    pub fn go(&self) {
        self.going.set(true);
        self.leave();
    }

    fn leave(&self) {
        let was_read = (self.shown.borrow().as_ref())
            .is_some_and(|shown| could_be_read(shown.since.elapsed()));
        if self.going.get() && was_read {
            self.shown.take();
            self.attention.borrow_mut().gone();
            // SAFETY: The window belongs to this thread.
            unsafe { ShowWindow(self.frame, SW_HIDE) };
        }
    }

    fn act(&self, notice: Notice) {
        // SAFETY: The window belongs to this thread, and the structure is live.
        unsafe {
            if notice.opens {
                ShowWindow(self.frame, SW_SHOWNOACTIVATE);
            }
            if notice.flashes {
                FlashWindowEx(&FLASHWINFO {
                    cbSize: size_of::<FLASHWINFO>() as u32,
                    hwnd: self.frame,
                    dwFlags: FLASHW_TRAY,
                    uCount: FLASHES,
                    dwTimeout: 0,
                });
            }
        }
    }

    fn second(&self) {
        if self.attention.borrow().waits() {
            let _quiet = Quiet::new();
            let notice = self.attention.borrow_mut().looked((self.situation)());
            self.act(notice);
        }
        self.leave();
        (self.owner)(self, Event::Second);
    }

    fn close(&self) {
        let lasts = (self.shown.borrow().as_ref()).is_some_and(|shown| shown.view.state.lasts());
        if lasts {
            (self.owner)(self, Event::Closed);
        } else {
            // Its taskbar button stays until there is nothing left to say.
            // SAFETY: The window belongs to this thread.
            unsafe { ShowWindow(self.frame, SW_MINIMIZE) };
        }
    }

    fn set_icon(&self, state: State) {
        let size = pixels(32, self.dpi.get());
        let mut new = ptr::null_mut();
        // SAFETY: The output is live. The control gets the new icon before the old one, which is this window's, goes.
        unsafe {
            LoadIconWithScaleDown(ptr::null_mut(), icon(state), size, size, &mut new);
            SendMessageW(self.picture, STM_SETICON, new as WPARAM, 0);
            let before = self.icon.replace(new);
            if !before.is_null() {
                DestroyIcon(before);
            }
        }
    }

    fn set_buttons(&self, view: &View) {
        let buttons = view.buttons();
        for button in BUTTONS {
            let is_there = buttons.contains(&button);
            let label = match (button, view.stop) {
                (Button::Stop, Stop::Stopped) => self.language.stopped(),
                _ => self.language.label(button),
            };
            let waits = button == Button::Stop && matches!(view.stop, Stop::Asked | Stop::Stopped);
            let control = self.control(id(button));
            // SAFETY: The string outlives the call, and the control belongs to this thread.
            unsafe {
                SetWindowTextW(control, wide(label).as_ptr());
                // A button that is only hidden would still answer to its access key.
                EnableWindow(control, i32::from(is_there && !waits));
                ShowWindow(control, if is_there { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }

    /// Puts the hidden window in the middle of the screen that has this area, else of the first one.
    fn come_up(&self, area: Option<RECT>) {
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        // SAFETY: The structures are live, and the window belongs to this thread.
        let dpi = unsafe {
            let monitor = match area {
                Some(area) => MonitorFromRect(&area, MONITOR_DEFAULTTOPRIMARY),
                None => MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
            };
            GetMonitorInfoW(monitor, &mut screen);
            // One that is in the taskbar hears of another scaling when it opens there.
            if IsIconic(self.frame) == 0 {
                let still = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                let (left, top) = (screen.rcWork.left, screen.rcWork.top);
                SetWindowPos(self.frame, ptr::null_mut(), left, top, 0, 0, still);
            }
            GetDpiForWindow(self.frame)
        };
        self.scale(dpi);
        self.resize(Some(&screen));
    }

    fn scale(&self, dpi: u32) {
        if self.dpi.replace(dpi) != dpi {
            // The controls get the new fonts before the old ones go.
            let before = self.fonts.replace(Fonts::new(dpi));
            self.set_fonts();
            drop(before);
            let state = self.shown.borrow().as_ref().map(|shown| shown.view.state);
            if let Some(state) = state {
                self.set_icon(state);
            }
        }
    }

    fn set_fonts(&self) {
        let font = self.fonts.borrow().text;
        for button in BUTTONS {
            // SAFETY: The font lives as long as the control has it.
            unsafe { SendMessageW(self.control(id(button)), WM_SETFONT, font as WPARAM, 1) };
        }
    }

    /// Gives the window the size that its content needs, in the middle of a screen or where it is.
    fn resize(&self, middle_of: Option<&MONITORINFO>) {
        self.set_fonts();
        let dpi = self.dpi.get();
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        let mut frame = RECT::default();
        // SAFETY: The structures are live, and the window belongs to this thread.
        let is_known = unsafe {
            AdjustWindowRectExForDpi(&mut frame, STYLE, 0, 0, dpi);
            match middle_of {
                Some(middle_of) => {
                    screen = *middle_of;
                    true
                }
                None => {
                    let monitor = MonitorFromWindow(self.frame, MONITOR_DEFAULTTONEAREST);
                    GetMonitorInfoW(monitor, &mut screen) != 0
                }
            }
        };
        let work = screen.rcWork;
        let room = match is_known && work.right > work.left {
            true => work.right - work.left - (frame.right - frame.left),
            false => i32::MAX,
        };
        let layout = match self.shown.borrow().as_ref() {
            Some(shown) => layout(
                &shown.view,
                &shown.words,
                self.language,
                &self.fonts.borrow(),
                dpi,
                room,
            ),
            None => return,
        };
        let put = |control: HWND, area: Area| {
            let still = SWP_NOZORDER | SWP_NOACTIVATE;
            // SAFETY: The control belongs to this thread.
            unsafe {
                SetWindowPos(
                    control,
                    ptr::null_mut(),
                    area.left,
                    area.top,
                    area.width,
                    area.height,
                    still,
                )
            };
        };
        put(self.picture, layout.icon);
        put(self.words, layout.words);
        for (button, area) in layout.buttons {
            put(self.control(id(button)), area);
        }
        let mut outer = RECT {
            right: layout.size.cx,
            bottom: layout.size.cy,
            ..RECT::default()
        };
        // SAFETY: The structures are live, and the window belongs to this thread.
        unsafe {
            AdjustWindowRectExForDpi(&mut outer, STYLE, 0, 0, dpi);
            let (width, height) = (outer.right - outer.left, outer.bottom - outer.top);
            let middle = middle_of.map(|MONITORINFO { rcWork: work, .. }| {
                let centre =
                    |low: i32, high: i32, length: i32| low + ((high - low - length) / 2).max(0);
                let left = centre(work.left, work.right, width);
                (left, centre(work.top, work.bottom, height))
            });
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..mem::zeroed()
            };
            if IsIconic(self.frame) != 0 && GetWindowPlacement(self.frame, &mut placement) != 0 {
                // In the taskbar it has another place and size; these are the ones that it opens with.
                let normal = &mut placement.rcNormalPosition;
                if let (Some((left, top)), Some(screen)) = (middle, middle_of) {
                    // They count from the area without the taskbar.
                    normal.left = left - (screen.rcWork.left - screen.rcMonitor.left);
                    normal.top = top - (screen.rcWork.top - screen.rcMonitor.top);
                }
                normal.right = normal.left + width;
                normal.bottom = normal.top + height;
                let is_visible = IsWindowVisible(self.frame) != 0;
                let stays = if is_visible {
                    SW_SHOWMINNOACTIVE
                } else {
                    SW_HIDE
                };
                placement.showCmd = stays as u32;
                SetWindowPlacement(self.frame, &placement);
            } else {
                let still = SWP_NOZORDER | SWP_NOACTIVATE;
                let still = still | if middle.is_none() { SWP_NOMOVE } else { 0 };
                let (left, top) = middle.unwrap_or_default();
                SetWindowPos(self.frame, ptr::null_mut(), left, top, width, height, still);
            }
        }
    }

    fn has_focus(&self) -> bool {
        // SAFETY: Both calls only ask.
        unsafe { IsChild(self.frame, GetFocus()) != 0 }
    }

    fn message(&self, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match message {
            WM_COMMAND if (w >> 16) as u32 == BN_CLICKED => {
                // Esc comes as another number, and means nothing here.
                let pressed = BUTTONS
                    .into_iter()
                    .find(|button| id(*button) == (w & 0xFFFF) as i32);
                if let Some(button) = pressed {
                    (self.owner)(self, Event::Pressed(button));
                }
            }
            WM_CLOSE => self.close(),
            WM_TIMER if w == SECOND => self.second(),
            WAKE => (self.owner)(self, Event::Woken),
            // Enter presses the button that has the keyboard. When the window becomes active it has the keyboard itself,
            // and no button has it before the user goes to one: Windows may choose this window when the one in front goes,
            // and the user then still types.
            // SAFETY: Both calls only ask.
            DM_GETDEFID => unsafe {
                let focus = GetFocus();
                if IsChild(self.frame, focus) == 0 {
                    return Some(0);
                }
                return Some((DC_HASDEFID << 16 | GetDlgCtrlID(focus) as u32) as LRESULT);
            },
            WM_DPICHANGED => {
                self.scale((w & 0xFFFF) as u32);
                // SAFETY: With this message Windows gives a rectangle.
                let new = unsafe { *(l as *const RECT) };
                let still = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                // SAFETY: The window belongs to this thread.
                unsafe {
                    SetWindowPos(self.frame, ptr::null_mut(), new.left, new.top, 0, 0, still)
                };
                self.resize(None);
            }
            // For what is behind the icon.
            // SAFETY: With this message the control gives its context.
            WM_CTLCOLORSTATIC => unsafe {
                SetBkColor(w as HDC, GetSysColor(COLOR_WINDOW));
                return Some(GetSysColorBrush(COLOR_WINDOW) as LRESULT);
            },
            _ => return None,
        }
        Some(0)
    }

    /// Draws the text into the control of the words.
    fn draw(&self, context: HDC) {
        let shown = self.shown.borrow();
        let Some(Shown { words, .. }) = shown.as_ref() else {
            return;
        };
        let fonts = self.fonts.borrow();
        let mut area = RECT::default();
        // SAFETY: The context is that of the control and gets its own font back.
        unsafe {
            GetClientRect(self.words, &mut area);
            FillRect(context, &area, GetSysColorBrush(COLOR_WINDOW));
            SetBkMode(context, TRANSPARENT as i32);
            SetTextColor(context, GetSysColor(COLOR_WINDOWTEXT));
            let before = SelectObject(context, fonts.text);
            for (font, part, above) in parts(words, &fonts) {
                area.top += pixels(above, self.dpi.get());
                SelectObject(context, font);
                area.top += DrawTextW(context, wide(part).as_ptr(), -1, &mut area, WRAPPED);
            }
            SelectObject(context, before);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: The window belongs to this thread. Its procedure must not find this value any more.
        unsafe {
            SetWindowLongPtrW(self.frame, GWLP_USERDATA, 0);
            DestroyWindow(self.frame);
            if !self.icon.get().is_null() {
                DestroyIcon(self.icon.get());
            }
        }
    }
}

/// The window that this frame belongs to, except while it is made or goes.
fn window_of<'a>(frame: HWND) -> Option<&'a Window> {
    // SAFETY: The pointer is null or that of a live window, which `Window::new` puts there and its `drop` takes away. Only
    // the procedures below use it, each for one message, and the window outlives that.
    unsafe { (GetWindowLongPtrW(frame, GWLP_USERDATA) as *const Window).as_ref() }
}

unsafe extern "system" fn procedure(frame: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let answer = window_of(frame).and_then(|window| window.message(message, w, l));
    // SAFETY: These are the arguments that Windows gave.
    answer.unwrap_or_else(|| unsafe { DefWindowProcW(frame, message, w, l) })
}

/// Stands before the procedure of the words, which knows only one font. The control itself stays an ordinary text: one
/// that its owner draws counts as a picture for screen readers.
unsafe extern "system" fn words_procedure(
    control: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: These are the arguments that Windows gave, the control is live, and each painting that begins also ends.
    unsafe {
        let draw = |context| {
            if let Some(window) = window_of(GetParent(control)) {
                window.draw(context);
            }
            0
        };
        match message {
            WM_PAINT => {
                let mut paint = mem::zeroed();
                draw(BeginPaint(control, &mut paint));
                EndPaint(control, &paint);
                0
            }
            WM_PRINTCLIENT => draw(w as HDC),
            // The drawing covers everything.
            WM_ERASEBKGND => 1,
            // Without the control, which would draw the text at once.
            WM_SETTEXT => DefWindowProcW(control, message, w, l),
            _ => DefSubclassProc(control, message, w, l),
        }
    }
}

/// What the user does. If Windows does not say, the window comes up as usual.
fn situation() -> Situation {
    let mut state = 0;
    // SAFETY: The output is live.
    unsafe { SHQueryUserNotificationState(&mut state) };
    match state {
        QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE => Situation::FullScreen,
        QUNS_NOT_PRESENT => Situation::Away,
        _ => Situation::AtWork,
    }
}

/// The part of `IAccPropServices` that is used, by its place in oleacc.h.
#[repr(C)]
struct PropServices {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    set_prop_value: *const c_void,
    set_prop_server: *const c_void,
    clear_props: *const c_void,
    set_hwnd_prop: unsafe extern "system" fn(*mut c_void, HWND, u32, u32, GUID, VARIANT) -> HRESULT,
}
const IID_PROP_SERVICES: GUID = GUID::from_u128(0x6e26e776_04f0_495d_80e4_3330352e3169);
/// `LiveSetting::Assertive`: a screen reader says the new text at once.
const ASSERTIVE: i32 = 2;

/// Makes the text of a control one that screen readers tell when it changes. Returns whether Windows took it.
fn make_live(control: HWND) -> bool {
    let mut services: *mut c_void = ptr::null_mut();
    let mut value = VARIANT::default();
    // SAFETY: The object is used through its own table and released once. The value is a number and says so.
    unsafe {
        // It fails if the thread already has another kind of COM, which serves as well.
        CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32);
        CoCreateInstance(
            &CLSID_AccPropServices,
            ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_PROP_SERVICES,
            &mut services,
        );
        if services.is_null() {
            return false;
        }
        value.Anonymous.Anonymous.vt = VT_I4;
        value.Anonymous.Anonymous.Anonymous.lVal = ASSERTIVE;
        let table = &**services.cast::<*const PropServices>();
        let set = (table.set_hwnd_prop)(
            services,
            control,
            OBJID_CLIENT as u32,
            0,
            LiveSetting_Property_GUID,
            value,
        );
        (table.release)(services);
        set >= 0
    }
}

#[cfg(test)]
mod tests;
