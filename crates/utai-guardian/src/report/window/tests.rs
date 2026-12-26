// SPDX-License-Identifier: GPL-3.0-or-later
//! Every window of these tests is on a desktop that the test makes and never switches to, so no user sees one and none
//! takes the keyboard of a user. Keys are messages that a test hands to its own window.
use super::*;
use crate::report::{
    state::{Facts, state, tests::fullest},
    texts::tests::LANGUAGES,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    process, slice,
    sync::{
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use utai_protocol::types::WindowPlace;
use windows_sys::Win32::{
    Foundation::GENERIC_ALL,
    System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop},
    UI::{
        Controls::BCM_GETIDEALSIZE,
        Input::KeyboardAndMouse::{
            GetActiveWindow, SetActiveWindow, VK_ESCAPE, VK_RETURN, VK_SPACE, VK_TAB,
        },
    },
};

/// After so long without a step a test does not come back any more. Most have no steps and take some seconds, also on a
/// machine that is busy.
const LIMIT: Duration = Duration::from_secs(120);

/// What the thread of a test tells.
enum Told {
    Step,
    Ended(thread::Result<()>),
}
thread_local! {
    static TELL: RefCell<Option<mpsc::Sender<Told>>> = const { RefCell::new(None) };
}
/// Says that a long test goes on. Windows takes over 10 ms to measure a Japanese or Chinese text that wraps, and a test
/// that does this a thousand times can need minutes on a slow machine.
fn step() {
    TELL.with_borrow(|tell| tell.as_ref().unwrap().send(Told::Step).unwrap());
}

/// Runs a test on a thread and a desktop of its own. Both stay until the process ends, as the thread of the window does in
/// the program: on such a desktop the text services of Windows start a thread, and now and then the end of a thread with
/// an active window waits for that one for ever.
fn on_desktop(test: impl FnOnce() + Send + 'static) {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    load().unwrap();
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let name = wide(&format!("utai-report-{}-{number}", process::id()));
    let (tell, told) = mpsc::channel();
    thread::spawn(move || {
        TELL.set(Some(tell.clone()));
        let ended = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: The name is live, and the thread has no window yet.
            unsafe {
                let none = ptr::null();
                let desktop = CreateDesktopW(
                    name.as_ptr(),
                    none,
                    ptr::null(),
                    0,
                    GENERIC_ALL,
                    ptr::null(),
                );
                assert!(!desktop.is_null(), "{}", io::Error::last_os_error());
                assert_ne!(SetThreadDesktop(desktop), 0);
            }
            test();
        }));
        tell.send(Told::Ended(ended)).unwrap();
        loop {
            thread::park();
        }
    });
    loop {
        let told = told.recv_timeout(LIMIT);
        match told.expect("the test does not come back") {
            Told::Step => {}
            Told::Ended(Ok(())) => return,
            Told::Ended(Err(panic)) => resume_unwind(panic),
        }
    }
}

type Heard = Rc<RefCell<Vec<Event>>>;
fn window_in(language: Language, now: fn() -> Situation) -> (Rc<Window>, Heard) {
    let heard = Heard::default();
    let hears = heard.clone();
    let owner = Box::new(move |_: &Window, event| hears.borrow_mut().push(event));
    (Window::with_situation(language, owner, now).unwrap(), heard)
}
fn window() -> (Rc<Window>, Heard) {
    window_in(Language::English, || Situation::AtWork)
}
fn view(facts: Facts) -> View {
    state(&facts).unwrap()
}
/// The view of a state with all that it can have.
fn full(id: &str) -> View {
    let mut views = fullest().into_iter().map(view);
    views.find(|view| view.state.id() == id).unwrap()
}
fn heard(events: &Heard) -> Vec<Event> {
    events.take()
}
fn send(control: HWND, message: u32, w: usize, l: isize) -> isize {
    // SAFETY: The control belongs to this thread, and what `l` may point to is live.
    unsafe { SendMessageW(control, message, w, l) }
}
/// Hands a key to the window as if it came from the keyboard.
fn key(window: &Window, message: u32, key: usize) {
    window.handle(&MSG {
        hwnd: focus(),
        message,
        wParam: key,
        ..MSG::default()
    });
}
fn press_with_alt(window: &Window, letter: char) {
    window.handle(&MSG {
        hwnd: focus(),
        message: WM_SYSCHAR,
        wParam: letter as usize,
        // Alt is down.
        lParam: 1 << 29,
        ..MSG::default()
    });
}
fn press(window: &Window, named: u16) {
    key(window, WM_KEYDOWN, named.into());
}
fn is_visible(window: HWND) -> bool {
    // SAFETY: The call only asks.
    unsafe { IsWindowVisible(window) != 0 }
}
fn is_minimised(window: &Window) -> bool {
    // SAFETY: The call only asks.
    unsafe { IsIconic(window.frame) != 0 }
}
/// The place of a window on the desktop.
fn place(window: HWND) -> RECT {
    let mut area = RECT::default();
    // SAFETY: The output is live.
    assert_ne!(unsafe { GetWindowRect(window, &mut area) }, 0);
    area
}
fn text(control: HWND) -> String {
    let mut text = [0; 2000];
    // SAFETY: The buffer has the length that is given.
    let length = unsafe { GetWindowTextW(control, text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16(&text[..length as usize]).unwrap()
}
fn focus() -> HWND {
    // SAFETY: The call only asks.
    unsafe { GetFocus() }
}
/// Makes the window active, as the user does, or Windows when the window in front goes.
fn activate(window: &Window) {
    // SAFETY: The window belongs to this thread, on a desktop of its own.
    unsafe { SetActiveWindow(window.frame) };
}
/// Lets the second pass in which the window looks after itself.
fn look(window: &Window) {
    send(window.frame, WM_TIMER, SECOND, 0);
}
/// Says since when the report is on the screen, so that no test waits and none has to be fast.
fn is_shown_since(window: &Window, since: Instant) {
    window.shown.borrow_mut().as_mut().unwrap().since = since;
}
fn long_ago() -> Instant {
    Instant::now().checked_sub(Duration::from_secs(60)).unwrap()
}
/// Lets a report go that was there long enough.
fn let_go(window: &Window) {
    is_shown_since(window, long_ago());
    window.go();
    assert!(!is_visible(window.frame), "it stayed");
}
fn assert_in_the_middle(window: &Window) {
    let mut screen = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: The output is live.
    unsafe {
        let first = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        assert_ne!(GetMonitorInfoW(first, &mut screen), 0);
    }
    let (area, work) = (place(window.frame), screen.rcWork);
    // Half a pixel is lost at most.
    assert!((area.left + area.right - work.left - work.right).abs() <= 1);
    assert!((area.top + area.bottom - work.top - work.bottom).abs() <= 1);
}

/// Another window of this thread, which is where the user types.
struct Other(HWND);
impl Other {
    fn new() -> Self {
        // SAFETY: The strings are live, and the window belongs to this thread.
        unsafe {
            let class = wide("EDIT");
            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
            let none = ptr::null_mut();
            let edit = CreateWindowExW(
                0,
                class.as_ptr(),
                ptr::null(),
                style,
                0,
                0,
                200,
                100,
                none,
                none,
                none,
                ptr::null(),
            );
            assert!(!edit.is_null());
            let other = Self(edit);
            other.take_keyboard();
            other
        }
    }
    fn take_keyboard(&self) {
        // SAFETY: The window belongs to this thread.
        unsafe {
            SetActiveWindow(self.0);
            SetFocus(self.0);
        }
        assert!(self.has_keyboard());
    }
    fn has_keyboard(&self) -> bool {
        // SAFETY: Both calls only ask.
        unsafe { GetActiveWindow() == self.0 && GetFocus() == self.0 }
    }
    /// Whether Windows lets a plain window of this thread come to the front now. It refuses every one while the user's
    /// desktop does not have the input, as behind the lock screen.
    fn another_may_come_to_the_front(&self) -> bool {
        let plain = Self::new();
        self.take_keyboard();
        // SAFETY: The window belongs to this thread, and the second call only asks.
        let came = unsafe {
            SetForegroundWindow(plain.0);
            GetActiveWindow() == plain.0
        };
        self.take_keyboard();
        came
    }
}

#[test]
fn no_report_takes_the_keyboard_but_that_of_a_guardian_that_could_not_start() {
    on_desktop(|| {
        let other = Other::new();
        let views = || fullest().into_iter().map(view);
        let (first, later): (Vec<_>, Vec<_>) =
            views().partition(|view| matches!(view.state, State::NotStarted { .. }));
        for view in later {
            let (window, _) = window();
            assert!(!is_visible(window.frame), "it was visible without a report");
            window.show(view);
            assert!(is_visible(window.frame) && !is_minimised(&window));
            assert!(other.has_keyboard(), "it came up with the keyboard");
            for next in views().filter(|next| !matches!(next.state, State::NotStarted { .. })) {
                window.show(next);
                assert!(other.has_keyboard(), "it took the keyboard with a new text");
            }
        }
        assert!(!first.is_empty());
        for view in first {
            let (window, _) = window();
            let may_come = other.another_may_come_to_the_front();
            window.show(view);
            assert!(is_visible(window.frame) && !is_minimised(&window));
            if may_come {
                // The window itself and no button, so an Enter from before does nothing.
                assert_eq!(focus(), window.frame, "it came up without the keyboard");
            } else {
                assert!(other.has_keyboard());
                eprintln!("Not judged: Windows lets no window come to the front now.");
            }
            other.take_keyboard();
        }
    });
}

#[test]
fn a_full_screen_program_is_not_covered() {
    static NOW: AtomicU32 = AtomicU32::new(0);
    fn now() -> Situation {
        [Situation::FullScreen, Situation::AtWork][NOW.load(Ordering::Relaxed) as usize]
    }
    on_desktop(|| {
        let other = Other::new();
        let (window, events) = window_in(Language::English, now);
        window.show(full("slow"));
        assert!(is_visible(window.frame) && is_minimised(&window));
        look(&window);
        window.show(full("off"));
        assert!(is_minimised(&window) && other.has_keyboard());
        NOW.store(1, Ordering::Relaxed);
        look(&window);
        assert!(!is_minimised(&window), "it stayed in the taskbar");
        assert!(other.has_keyboard(), "it opened with the keyboard");
        // It opened with the size of the state that it has by now.
        has_room(&window, "after the full screen");
        // The user puts it away, and it stays there.
        send(window.frame, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        look(&window);
        assert!(is_minimised(&window));
        assert_eq!(heard(&events), [Event::Second; 3]);
    });
}

/// The user has put a report away and the interface came back, or a program had the whole screen all the time.
#[test]
fn a_report_after_one_that_went_in_the_taskbar_comes_up_whole() {
    static IS_FULL: AtomicBool = AtomicBool::new(false);
    fn now() -> Situation {
        match IS_FULL.load(Ordering::Relaxed) {
            true => Situation::FullScreen,
            false => Situation::AtWork,
        }
    }
    on_desktop(|| {
        let other = Other::new();
        let (window, _) = window_in(Language::English, now);
        let came_up = |case: &str| {
            assert!(is_visible(window.frame), "{case}");
            assert!(!is_minimised(&window), "{case}: it is in the taskbar");
            has_room(&window, case);
            assert_in_the_middle(&window);
            assert!(other.has_keyboard(), "{case}");
        };
        for (first, next) in [
            ("away", "off"),
            ("hung", "keeps-closing"),
            ("slow", "ending"),
        ] {
            window.show(full(first));
            send(window.frame, WM_CLOSE, 0, 0);
            assert!(is_minimised(&window));
            // The user went back to work.
            // SAFETY: The window belongs to this thread, on a desktop of its own.
            unsafe { SetActiveWindow(other.0) };
            let_go(&window);
            window.show(full(next));
            came_up(next);
            let_go(&window);
        }
        for ends_first in [true, false] {
            IS_FULL.store(true, Ordering::Relaxed);
            window.show(full("slow"));
            assert!(is_minimised(&window));
            let_go(&window);
            if ends_first {
                IS_FULL.store(false, Ordering::Relaxed);
                look(&window);
                assert!(!is_visible(window.frame), "it came up with nothing to say");
                window.show(full("off"));
            } else {
                window.show(full("off"));
                assert!(is_visible(window.frame) && is_minimised(&window));
                IS_FULL.store(false, Ordering::Relaxed);
                look(&window);
            }
            came_up("after the full screen");
            let_go(&window);
        }
    });
}

/// `SW_SHOWNOACTIVATE` keeps this promise nearly always. So the window also refuses, whatever Windows makes of its calls.
#[test]
fn a_window_that_changes_by_itself_refuses_to_become_active() {
    static FRAME: AtomicIsize = AtomicIsize::new(0);
    static IS_FULL: AtomicBool = AtomicBool::new(true);
    // The window asks this in the middle of each change, and each time something wants to make it active.
    fn now() -> Situation {
        // SAFETY: The window belongs to this thread, on a desktop of its own.
        unsafe { SetActiveWindow(FRAME.load(Ordering::Relaxed) as HWND) };
        match IS_FULL.load(Ordering::Relaxed) {
            true => Situation::FullScreen,
            false => Situation::AtWork,
        }
    }
    on_desktop(|| {
        let other = Other::new();
        let (window, _) = window_in(Language::English, now);
        window.show(full("slow"));
        FRAME.store(window.frame as isize, Ordering::Relaxed);
        window.show(full("off"));
        assert!(other.has_keyboard(), "with a new state");
        look(&window);
        assert!(other.has_keyboard(), "in a look");
        IS_FULL.store(false, Ordering::Relaxed);
        look(&window);
        assert!(!is_minimised(&window) && other.has_keyboard());
        window.show(full("away"));
        assert!(other.has_keyboard(), "with a new state while it is open");
        now();
        assert!(!other.has_keyboard(), "the user cannot use the window");
    });
}

static FLASHES: AtomicU32 = AtomicU32::new(0);
/// Counts how often Windows tells the taskbar that a button of this thread flashes. The first time is in the call that
/// asks for it.
unsafe extern "system" fn count_flashes(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HSHELL_REDRAW as i32 && l != 0 {
        FLASHES.fetch_add(1, Ordering::Relaxed);
    }
    // SAFETY: These are the arguments that Windows gave.
    unsafe { CallNextHookEx(ptr::null_mut(), code, w, l) }
}

#[test]
fn the_taskbar_button_flashes_where_the_state_asks_for_it() {
    on_desktop(|| {
        // SAFETY: The procedure has the right form, and the hook is only for this thread.
        let hook = unsafe {
            let (none, thread) = (ptr::null_mut(), GetCurrentThreadId());
            SetWindowsHookExW(WH_SHELL, Some(count_flashes), none, thread)
        };
        assert!(!hook.is_null());
        for (id, goes_on, flashes) in [
            ("off", false, true),
            ("away", true, true),
            ("away", false, false),
            ("slow", true, false),
        ] {
            let (window, _) = window();
            window.show(View {
                goes_on,
                ..full(id)
            });
            let has_flashed = FLASHES.swap(0, Ordering::Relaxed) > 0;
            assert_eq!(has_flashed, flashes, "{id}, goes on: {goes_on}");
        }
    });
}

/// Checks with the fonts that the controls have that each one shows all its text, and that none covers another.
fn has_room(window: &Window, case: &str) {
    step();
    let shown = window.shown.borrow();
    let Shown { view, words, .. } = shown.as_ref().unwrap();
    let size = |control| {
        let area = place(control);
        (area.right - area.left, area.bottom - area.top)
    };
    let mut areas = vec![];
    for button in view.buttons() {
        let control = window.control(id(button));
        assert!(is_visible(control), "{case}: {button:?} is hidden");
        let mut ideal = SIZE::default();
        assert_ne!(
            send(control, BCM_GETIDEALSIZE, 0, (&raw mut ideal) as isize),
            0,
            "the controls are not those of version 6"
        );
        let (width, height) = size(control);
        assert!(
            ideal.cx <= width && ideal.cy <= height,
            "{case}: {button:?} needs {}x{}, has {width}x{height}",
            ideal.cx,
            ideal.cy
        );
        areas.push(place(control));
    }
    let (width, height) = size(window.words);
    let mut needed = 0;
    for (font, part, above) in parts(words, &window.fonts.borrow()) {
        let size = measure(font, part, Some(width));
        assert!(size.cx <= width, "{case}: {part}");
        needed += pixels(above, window.dpi.get()) + size.cy;
    }
    assert!(needed <= height, "{case}: needs {needed}, has {height}");
    areas.push(place(window.words));
    areas.push(place(window.picture));
    let mut frame = RECT::default();
    let mut corner = POINT::default();
    // SAFETY: The outputs are live.
    unsafe {
        AdjustWindowRectExForDpi(&mut frame, STYLE, 0, 0, window.dpi.get());
        ClientToScreen(window.frame, &mut corner);
    }
    // Windows draws the frame in the scaling of the screen, also when a test has told the window another one. The room is
    // what a frame of the scaling that the window knows would leave.
    let (width, height) = size(window.frame);
    let right = corner.x + width - (frame.right - frame.left);
    let bottom = corner.y + height - (frame.bottom - frame.top);
    for (at, area) in areas.iter().enumerate() {
        assert!(
            area.left >= corner.x
                && area.top >= corner.y
                && area.right <= right
                && area.bottom <= bottom,
            "{case}: a control reaches out of the window"
        );
        for other in &areas[..at] {
            assert!(
                area.right <= other.left
                    || other.right <= area.left
                    || area.bottom <= other.top
                    || other.bottom <= area.top,
                "{case}: a control covers another"
            );
        }
    }
}

/// Every report that says something else than the ones before it.
fn every_view() -> Vec<View> {
    let mut views = vec![];
    for facts in fullest() {
        for stop in [Stop::Offered, Stop::Asked, Stop::Stopped, Stop::Failed] {
            let view = view(Facts {
                stop,
                ..facts.clone()
            });
            if !views.contains(&view) {
                views.push(view);
            }
        }
    }
    views
}

fn every_text_has_the_room_that_it_needs_in_every_scaling(language: Language) {
    on_desktop(move || {
        // A path that is as long as an app root can make one, without a place for a break.
        let mut long = full("not-started");
        let path = format!(r"{}\config\plan.json", "utaieditor".repeat(20));
        let error = long.error.as_mut().unwrap();
        error.code = "STORAGE_CORRUPT".into();
        error.params.insert("path".into(), path.into());
        let (window, _) = window_in(language, || Situation::AtWork);
        for view in every_view() {
            window.show(view.clone());
            for dpi in [96, 120, 144, 192] {
                scale_to(&window, dpi);
                has_room(&window, &format!("{language:?} {view:?} {dpi}"));
            }
        }
        window.show(long);
        has_room(&window, "a long path");
    });
}
#[test]
fn every_english_text_has_the_room_that_it_needs() {
    every_text_has_the_room_that_it_needs_in_every_scaling(Language::English);
}
#[test]
fn every_japanese_text_has_the_room_that_it_needs() {
    every_text_has_the_room_that_it_needs_in_every_scaling(Language::Japanese);
}
#[test]
fn every_chinese_text_has_the_room_that_it_needs() {
    every_text_has_the_room_that_it_needs_in_every_scaling(Language::Chinese);
}

#[test]
fn buttons_that_have_no_room_beside_each_other_go_into_a_further_row() {
    on_desktop(|| {
        for language in LANGUAGES {
            let (window, _) = window_in(language, || Situation::AtWork);
            // Only the buttons decide where a row ends.
            let mut seen = vec![];
            for view in every_view() {
                if seen.contains(&view.buttons()) {
                    continue;
                }
                seen.push(view.buttons());
                window.show(view);
                let shown = window.shown.borrow();
                let Shown { view, words, .. } = shown.as_ref().unwrap();
                let fonts = window.fonts.borrow();
                let laid_out = |room| layout(view, words, language, &fonts, 96, room);
                let rows = |layout: &Layout| {
                    let mut tops: Vec<_> = layout.buttons.iter().map(|(_, at)| at.top).collect();
                    tops.dedup();
                    tops.len()
                };
                let whole = laid_out(i32::MAX);
                assert!(rows(&whole) <= 1);
                let exact = laid_out(whole.size.cx);
                assert_eq!((rows(&exact), exact.size.cx), (rows(&whole), whole.size.cx));
                let mut before = rows(&whole);
                for room in (120..whole.size.cx).rev().step_by(25) {
                    step();
                    let small = laid_out(room);
                    let order: Vec<_> = small.buttons.iter().map(|(button, _)| *button).collect();
                    assert_eq!(order, view.buttons(), "{language:?} {room}");
                    let widest = small
                        .buttons
                        .iter()
                        .map(|(_, at)| at.width)
                        .max()
                        .unwrap_or(0);
                    assert!(
                        small.size.cx <= room.max(widest + 40),
                        "{language:?} {room}"
                    );
                    for (at, (_, area)) in small.buttons.iter().enumerate() {
                        let (right, bottom) = (area.left + area.width, area.top + area.height);
                        assert!(area.left >= 20 && right <= small.size.cx - 20);
                        assert!(area.top >= small.words.top + small.words.height);
                        assert!(bottom <= small.size.cy - 20);
                        for (_, other) in &small.buttons[..at] {
                            let is_beside =
                                area.top == other.top && area.left >= other.left + other.width;
                            assert!(is_beside || area.top >= other.top + other.height);
                        }
                    }
                    let now = rows(&small);
                    assert!(now >= before, "fewer rows with less room");
                    before = now;
                }
                assert!(before > 1 || view.buttons().len() < 2);
            }
        }
    });
}

#[test]
fn the_window_is_not_wider_than_its_screen() {
    on_desktop(|| {
        let (window, _) = window_in(Language::Japanese, || Situation::AtWork);
        window.show(view(fullest().remove(3)));
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        // SAFETY: The output is live.
        unsafe {
            let monitor = MonitorFromWindow(window.frame, MONITOR_DEFAULTTONEAREST);
            assert_ne!(GetMonitorInfoW(monitor, &mut screen), 0);
        }
        let work = screen.rcWork.right - screen.rcWork.left;
        // A row of four Japanese buttons needs more than 500 at a scaling of 100 %.
        scale_to(&window, (work * 96 / 500) as usize);
        let area = place(window.frame);
        assert!(area.right - area.left <= work);
        let shown = window.shown.borrow();
        let buttons = shown.as_ref().unwrap().view.buttons();
        assert_eq!(buttons.len(), 4);
        let mut tops = vec![];
        for button in buttons {
            let button = place(window.control(id(button)));
            assert!(button.left >= area.left && button.right <= area.right);
            tops.push(button.top);
        }
        tops.dedup();
        assert!(tops.len() > 1);
    });
}

/// Tells the window that it is on a screen with this scaling now.
fn scale_to(window: &Window, dpi: usize) {
    let area = place(window.frame);
    let there = (&raw const area) as isize;
    send(window.frame, WM_DPICHANGED, dpi << 16 | dpi, there);
}

#[test]
fn the_controls_say_what_the_report_says() {
    on_desktop(|| {
        let (window, _) = window();
        assert!(window.announced, "screen readers do not hear of a new text");
        window.show(full("away"));
        assert_eq!(
            text(window.words),
            "The UtaiEditor window closed unexpectedly\nIt is opening again.\n\
             Playback and exports that are running go on.\n\
             Exiting also stops playback and cancels exports that are running."
        );
        // Only a Stop that would do something can be pressed.
        for (stop, label, can_press) in [
            (Stop::Offered, "&Stop playback", true),
            (Stop::Asked, "&Stop playback", false),
            (Stop::Failed, "&Stop playback", true),
            (Stop::Stopped, "Playback stopped", false),
        ] {
            window.show(View {
                stop,
                goes_on: false,
                audio_runs: false,
                ..full("away")
            });
            let button = window.control(id(Button::Stop));
            assert_eq!(text(button), label, "{stop:?}");
            // SAFETY: The call only asks.
            let is_enabled = unsafe { IsWindowEnabled(button) } != 0;
            assert_eq!(is_enabled, can_press, "{stop:?}");
        }
        assert_eq!(
            text(window.words),
            "The UtaiEditor window closed unexpectedly\nIt is opening again.\nPlayback stopped."
        );
        window.show(full("ending"));
        assert_eq!(text(window.words), "UtaiEditor is closing");
    });
}

/// What the window draws into the control with the text: the picture, and for each part of the text how many pixels of it
/// have another colour than the background.
fn drawn(window: &Window) -> (Vec<u32>, Vec<usize>) {
    let area = place(window.words);
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // The first line is the one at the top.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    let mut bits = ptr::null_mut();
    // SAFETY: The structures are live, and the bitmap has as many pixels as are read, until it goes.
    let picture = unsafe {
        let context = CreateCompatibleDC(ptr::null_mut());
        let none = ptr::null_mut();
        let bitmap = CreateDIBSection(context, &info, DIB_RGB_COLORS, &mut bits, none, 0);
        assert!(!bitmap.is_null());
        let before = SelectObject(context, bitmap);
        let all = RECT {
            right: width,
            bottom: height,
            ..RECT::default()
        };
        FillRect(context, &all, GetSysColorBrush(COLOR_WINDOW));
        send(window.words, WM_PRINTCLIENT, context as usize, 0);
        GdiFlush();
        let picture = slice::from_raw_parts(bits.cast::<u32>(), (width * height) as usize).to_vec();
        SelectObject(context, before);
        DeleteObject(bitmap);
        DeleteDC(context);
        picture
    };
    let shown = window.shown.borrow();
    let mut top = 0;
    let ink = parts(&shown.as_ref().unwrap().words, &window.fonts.borrow())
        .map(|(font, part, above)| {
            top += pixels(above, window.dpi.get());
            let end = top + measure(font, part, Some(width)).cy;
            let rows = &picture[(top * width) as usize..(end * width) as usize];
            top = end;
            // Nothing but the text is there, so the last pixel has the colour of the background.
            let background = picture[picture.len() - 1];
            rows.iter().filter(|pixel| **pixel != background).count()
        })
        .collect();
    (picture, ink)
}

#[test]
fn every_text_is_drawn_and_a_new_one_in_place_of_the_old_one() {
    on_desktop(|| {
        let (window, _) = window();
        // SAFETY: Both calls are about a control of this thread.
        let is_due = || unsafe { GetUpdateRect(window.words, ptr::null_mut(), 0) != 0 };
        let mut before = vec![];
        // The two texts differ in one digit, so the control has the same size for both.
        for starts in [4, 5] {
            window.show(View {
                state: State::Off { starts },
                ..full("off")
            });
            assert!(is_due(), "the old text stays on the screen");
            // SAFETY: As above.
            unsafe { UpdateWindow(window.words) };
            assert!(!is_due(), "it is drawn again and again");
            let (picture, ink) = drawn(&window);
            assert_eq!(ink.len(), 3);
            assert!(ink.iter().all(|pixels| *pixels > 100), "{ink:?}");
            assert!(picture != before, "the text is still the old one");
            before = picture;
        }
        window.show(full("ending"));
        let (_, ink) = drawn(&window);
        assert!(ink.len() == 1 && ink[0] > 100, "{ink:?}");
    });
}

#[test]
fn each_state_has_the_icon_of_its_kind() {
    for (id, expected) in [
        ("away", IDI_WARNING),
        ("hung", IDI_WARNING),
        ("slow", IDI_INFORMATION),
        ("ending", IDI_INFORMATION),
        ("keeps-closing", IDI_ERROR),
        ("off", IDI_ERROR),
        ("refused", IDI_ERROR),
        ("not-started", IDI_ERROR),
    ] {
        assert_eq!(icon(full(id).state), expected, "{id}");
    }
    on_desktop(|| {
        let (window, _) = window();
        window.show(full("away"));
        assert_ne!(send(window.picture, STM_GETICON, 0, 0), 0);
        // What is behind it has the colour of the window and not that of a dialog.
        // SAFETY: The context is this test's own.
        unsafe {
            let context = CreateCompatibleDC(ptr::null_mut());
            let (w, l) = (context as usize, window.picture as isize);
            let brush = send(window.frame, WM_CTLCOLORSTATIC, w, l);
            assert_eq!(brush, GetSysColorBrush(COLOR_WINDOW) as isize);
            assert_eq!(GetBkColor(context), GetSysColor(COLOR_WINDOW));
            DeleteDC(context);
        }
    });
}

#[test]
fn a_press_is_told_and_the_keys_of_a_dialog_work() {
    on_desktop(|| {
        let (window, events) = window();
        window.show(full("keeps-closing"));
        activate(&window);
        let types = || {
            for letter in ['s', 't', 'l', 'x', 'X', ' '] {
                key(&window, WM_CHAR, letter as usize);
            }
            heard(&events)
        };
        // Windows may have chosen the window while the user types on.
        assert_eq!(focus(), window.frame);
        assert_eq!(types(), [], "a letter");
        press(&window, VK_RETURN);
        press(&window, VK_SPACE);
        assert_eq!(heard(&events), [], "a key before the user went to a button");
        press(&window, VK_TAB);
        for button in BUTTONS {
            assert_eq!(focus(), window.control(id(button)), "{button:?}");
            assert_eq!(types(), [], "a letter on {button:?}");
            press(&window, VK_RETURN);
            assert_eq!(heard(&events), [Event::Pressed(button)], "Enter");
            press(&window, VK_TAB);
        }
        assert_eq!(focus(), window.control(id(BUTTONS[0])), "Tab comes round");
        press(&window, VK_ESCAPE);
        assert_eq!(heard(&events), [], "Esc does nothing");
        assert!(is_visible(window.frame) && !is_minimised(&window));
        for (letter, button) in ['s', 't', 'l', 'x'].into_iter().zip(BUTTONS) {
            press_with_alt(&window, letter);
            assert_eq!(heard(&events), [Event::Pressed(button)], "Alt+{letter}");
            send(window.control(id(button)), BM_CLICK, 0, 0);
            assert_eq!(heard(&events), [Event::Pressed(button)], "a click");
        }
    });
}

/// Windows answers an access key that nobody takes with a sound, unless it comes here.
unsafe extern "system" fn takes_the_rest(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    match message {
        WM_SYSCHAR => 0,
        // SAFETY: These are the arguments that Windows gave.
        _ => unsafe { DefSubclassProc(window, message, w, l) },
    }
}

#[test]
fn only_a_button_that_is_there_has_its_access_key() {
    on_desktop(|| {
        for facts in fullest() {
            let (window, events) = window();
            for to in [window.frame, window.words] {
                // SAFETY: The procedure has the right form, and the window belongs to this thread.
                unsafe { SetWindowSubclass(to, Some(takes_the_rest), 0, 0) };
            }
            let view = view(facts);
            let there = view.buttons();
            window.show(view);
            activate(&window);
            for (letter, button) in ['s', 't', 'l', 'x'].into_iter().zip(BUTTONS) {
                let is_there = there.contains(&button);
                assert_eq!(is_visible(window.control(id(button))), is_there);
                assert_eq!(focus(), window.frame);
                // A letter comes like this without Alt when nothing has the keyboard.
                key(&window, WM_SYSCHAR, letter as usize);
                assert_eq!(heard(&events), [], "{letter} without Alt");
                press_with_alt(&window, letter);
                let pressed = heard(&events) == [Event::Pressed(button)];
                assert_eq!(pressed, is_there, "Alt+{letter} with {there:?}");
                // The key has given the button the keyboard. The next one begins at the window again.
                // SAFETY: The window belongs to this thread.
                unsafe { SetFocus(window.frame) };
            }
        }
    });
}

#[test]
fn a_second_press_does_not_reach_the_next_button() {
    on_desktop(|| {
        // The Stop button takes no more keys once it was pressed, and the next one is Exit.
        let (window, events) = window();
        window.show(full("away"));
        activate(&window);
        press(&window, VK_TAB);
        assert_eq!(focus(), window.control(id(Button::Stop)));
        window.show(View {
            stop: Stop::Asked,
            ..full("away")
        });
        press(&window, VK_RETURN);
        assert_eq!(heard(&events), [], "the second Enter");
        press(&window, VK_TAB);
        press(&window, VK_RETURN);
        assert_eq!(
            heard(&events),
            [Event::Pressed(Button::Exit)],
            "Tab goes on"
        );
        // A button that stays keeps the keyboard.
        window.show(full("off"));
        assert_eq!(focus(), window.control(id(Button::Exit)));
        // Try again goes with its state.
        // SAFETY: The control belongs to this thread.
        unsafe { SetFocus(window.control(id(Button::TryAgain))) };
        window.show(full("slow"));
        press(&window, VK_RETURN);
        assert_eq!(heard(&events), [], "the second Enter after Try again");
        // A window that becomes active again does not give the keyboard back to the button: the user may not have done it.
        // SAFETY: The control belongs to this thread.
        unsafe { SetFocus(window.control(id(Button::Exit))) };
        let _other = Other::new();
        activate(&window);
        assert_eq!(focus(), window.frame);
    });
}

#[test]
fn the_close_box_puts_away_what_passes_and_exits_from_what_stays() {
    on_desktop(|| {
        for facts in fullest() {
            let view = view(facts);
            let state = view.state;
            let (window, events) = window();
            window.show(view);
            send(window.frame, WM_CLOSE, 0, 0);
            let expected: &[Event] = match state.lasts() {
                true => &[Event::Closed],
                false => &[],
            };
            assert_eq!(heard(&events), expected, "{state:?}");
            assert_eq!(is_minimised(&window), !state.lasts(), "{state:?}");
            // Its taskbar button is still there.
            assert!(is_visible(window.frame), "{state:?}");
            // A state that lasts does not open what the user has put away; its button flashes.
            if !state.lasts() {
                window.show(full("off"));
                assert!(is_minimised(&window), "{state:?}");
            }
        }
    });
}

#[test]
fn a_report_goes_when_it_was_there_long_enough_to_be_read() {
    on_desktop(|| {
        let (window, _) = window();
        let start = Instant::now();
        // A time that has not come yet, so no time has passed on any machine.
        let just_now = start + Duration::from_secs(3600);
        window.show(full("away"));
        is_shown_since(&window, just_now);
        window.go();
        assert!(is_visible(window.frame), "it went at once");
        // Something is wrong again before it went.
        window.show(full("hung"));
        is_shown_since(&window, long_ago());
        look(&window);
        assert!(
            is_visible(window.frame),
            "it went although it was needed again"
        );
        window.go();
        assert!(!is_visible(window.frame), "it stayed");
        // The next one is a new one, which has its time again.
        window.show(full("away"));
        assert!(window.shown.borrow().as_ref().unwrap().since >= start);
        is_shown_since(&window, just_now);
        window.go();
        assert!(is_visible(window.frame));
        is_shown_since(&window, long_ago());
        look(&window);
        assert!(
            !is_visible(window.frame),
            "no look came after it could be read"
        );
    });
}

#[test]
fn a_report_comes_up_in_the_middle_of_the_screen_of_the_main_window() {
    on_desktop(|| {
        // On no screen, and on the only one.
        let places = [(i32::MAX - 100, -30_000), (10, 10)].map(|(x, y)| WindowPlace {
            x,
            y,
            width: 800,
            height: 600,
            maximized: false,
        });
        for place in [None].into_iter().chain(places.map(Some)) {
            let (window, _) = window();
            window.show(View {
                place,
                ..full("off")
            });
            assert_in_the_middle(&window);
        }
    });
}

#[test]
fn the_first_end_counts() {
    on_desktop(|| {
        let (window, _) = window();
        window.end(0);
        window.end(1);
        assert_eq!(window.run(), 0);
    });
}

#[test]
fn a_missing_library_is_an_error_and_a_hidden_desktop_is_known() {
    let error = load_one("utai-no-such-library.dll").unwrap_err();
    // ERROR_MOD_NOT_FOUND
    assert_eq!(
        (error.call, error.os_error),
        ("LoadLibraryExW report window", 126)
    );
    on_desktop(|| assert!(unseen().is_some(), "a desktop of a test counts as seen"));
}
