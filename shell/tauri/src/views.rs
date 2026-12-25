// SPDX-License-Identifier: GPL-3.0-or-later
//! The windows of the UI. Everything here runs on the main thread, which owns every WebView2 object. A WebView2 event
//! handler must not open a window or wait (the engine cannot call back into a handler), so such work is done `later`.
//!
//! Only one window is opened at a time, and the others go on meanwhile. So whatever comes after a wait for the engine
//! looks again at which windows there are.
use crate::hop::Pages;
use crate::pins::{self, Engine, Refusal};
use crate::retry::{self, Failure};
use crate::steps::{self, give_up, later, step};
use crate::{PAGE, clock, engine, front, guardian, log, pages, place, relay, start, wire};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tauri::webview::{NewWindowResponse, PermissionResponse};
use tauri::{
    AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use utai_ipc::{Envelope, malformed};
use utai_protocol::constants::*;
use utai_protocol::methods::{
    SHELL_PIN_CHECK, SHELL_WINDOW_LOST, ShellPinCheckMethod, ShellReadyMethod, ShellWindowsMethod,
};
use utai_protocol::types::{
    Empty, ErrorObject, PinCheck, Policy, ShellWindowState, ShellWindows, WindowLost, WindowOpened,
    WindowPlace,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
use windows::core::HSTRING;

const MAIN: &str = "main";
/// The number of the main window. The next ones count from it.
const MAIN_NUMBER: u32 = 1;
/// An unmuted build must not be taken for another one.
const TITLE: &str = if cfg!(feature = "unmuted-control") {
    "UtaiEditor (unmuted control)"
} else {
    "UtaiEditor"
};
/// What a new window gets from the one that opened it travels in its address.
const MAX_PARAMS_BYTES: usize = 16 * 1024;
/// How long the engine may need for a window besides the main one, and then for its page. After that this window is given
/// up. The main window has no limit here: the guardian ends a shell without one, in its time.
const WINDOW_LIMIT: Duration = Duration::from_millis(READINESS_TIMEOUT_MS);

/// Where the parts of the program lie.
#[derive(Clone)]
pub struct Folders {
    pub runtime: PathBuf,
    pub user_data: PathBuf,
}

/// What a window shows: enough to make it again when the engine was lost.
#[derive(Clone)]
pub struct Spec {
    number: u32,
    kind: String,
    params: BTreeMap<String, Value>,
}
impl Spec {
    pub fn id(&self) -> String {
        match self.number {
            MAIN_NUMBER => MAIN.into(),
            n => format!("w{n}"),
        }
    }
    pub fn address(&self) -> Url {
        pages::address(&[
            ("window", &self.id()),
            ("kind", &self.kind),
            ("params", &json!(self.params).to_string()),
        ])
    }
}

struct Shell {
    app: AppHandle,
    folders: Folders,
    policies: Vec<Policy>,
    environment: ICoreWebView2Environment,
    /// The windows by their Tauri label, which names the engine too: `main:1` is the main window on the first engine.
    views: HashMap<String, View>,
    /// The number of the window that was opened last.
    opened: u32,
    engines: u32,
    checked: bool,
    /// The engine is lost, and the windows are not being made again yet.
    lost_engine: bool,
    losses: VecDeque<Instant>,
    /// What the shell before this one had open beside the main window and this one has not opened yet.
    before: VecDeque<ShellWindowState>,
    /// What the guardian heard last of the windows.
    told: Option<ShellWindows>,
    /// What no page of the main window has heard yet: the windows that are gone although the user did not close them.
    lost: Vec<Envelope>,
}
impl Shell {
    /// The windows that are open, the main window first, or nothing if it is not among them: before it is made, and once it
    /// is closed.
    fn windows(&mut self) -> Option<ShellWindows> {
        let mut windows: Vec<_> = self.views.values_mut().map(View::state).collect();
        windows.sort_by_key(|window| window.number);
        windows.first().filter(|main| main.number == MAIN_NUMBER)?;
        windows.extend(self.before.iter().cloned());
        Some(ShellWindows {
            windows,
            next: self.opened + 1,
        })
    }
}
pub struct View {
    pub spec: Spec,
    pub webview: ICoreWebView2,
    pub pages: Pages,
    pub failures: VecDeque<Instant>,
    /// Since when its page loads, until it has.
    loads_since: Option<Instant>,
    window: HWND,
    /// The shell before this one had it open. The user may be at work in another program, so it comes without the keyboard.
    comes_back: bool,
    /// Where the window was when it was asked last, or where it is to come up.
    place: Option<WindowPlace>,
    /// It was closed, and goes once the engine has finished another one.
    is_closing: bool,
    /// The shell closes it, and the user has heard that.
    is_lost: bool,
}
impl View {
    fn place(&mut self) -> Option<WindowPlace> {
        // SAFETY: takes a handle. A hidden window has not come up yet.
        let is_up = unsafe { IsWindowVisible(self.window) }.as_bool();
        if is_up && let Ok(place) = place::of(self.window) {
            self.place = Some(place);
        }
        self.place.clone()
    }
    fn has_page(&self) -> bool {
        self.pages.current.is_some()
    }
    fn state(&mut self) -> ShellWindowState {
        ShellWindowState {
            number: self.spec.number,
            kind: self.spec.kind.clone(),
            params: self.spec.params.clone(),
            place: self.place(),
        }
    }
}

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
}
/// Runs `f` on the shell's state. `f` must not call anything that can run the message loop.
fn with_shell<T>(f: impl FnOnce(&mut Shell) -> T) -> Option<T> {
    SHELL.with(|shell| match shell.try_borrow_mut() {
        Ok(mut shell) => shell.as_mut().map(f),
        Err(_) => {
            log::event("shell.reentered", json!({}));
            None
        }
    })
}
pub fn with_view<T>(label: &str, f: impl FnOnce(&mut View) -> T) -> Option<T> {
    with_shell(|shell| shell.views.get_mut(label).map(f)).flatten()
}
pub fn window(label: &str) -> Option<WebviewWindow> {
    with_shell(|shell| shell.app.get_webview_window(label)).flatten()
}

/// Counts a failure, unless there were already as many as a restart budget allows.
pub fn within_budget(failures: &mut VecDeque<Instant>, now: Instant) -> bool {
    let window = Duration::from_secs(RESTART_WINDOW_SEC);
    failures.retain(|at| now.duration_since(*at) < window);
    if failures.len() as u64 >= RESTART_MAX {
        return false;
    }
    failures.push_back(now);
    true
}

fn failed(step: &str, error: impl std::fmt::Debug) -> Refusal {
    Refusal::window(format!("{step}: {}", log::english(&error)))
}
fn busy() -> Refusal {
    Refusal::window("window: the shell is busy")
}

fn make_engine(folders: &Folders) -> Result<ICoreWebView2Environment, Failure> {
    start::enter("engine");
    let environment = engine::create(&folders.runtime, &folders.user_data)
        .map_err(|e| Failure::engine(&e, failed("the web engine", &e)))?;
    start::log("shell.engineMade", json!({}), Some("window"));
    Ok(environment)
}

/// Makes the engine, opens the main window and checks that the engine is the bundled one before it loads any page.
pub fn start(app: &AppHandle, folders: Folders, policies: Vec<Policy>) -> Result<(), Refusal> {
    // SAFETY: initialises COM for this thread; the main thread keeps it for its whole life.
    unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()
    }
    .map_err(|e| failed("COM", e))?;
    let before = guardian::windows_before();
    retry::until_open(&mut First {
        app,
        folders,
        policies,
        before: before.unwrap_or(ShellWindows {
            windows: Vec::new(),
            next: MAIN_NUMBER + 1,
        }),
    })?;
    // Only a shell whose engine passed its check says hello to core.
    relay::start_link(app);
    Ok(())
}

struct First<'a> {
    app: &'a AppHandle,
    folders: Folders,
    policies: Vec<Policy>,
    /// What the shell before this one had open.
    before: ShellWindows,
}
impl retry::FirstStart for First<'_> {
    fn open(&mut self, number: u32) -> Result<(), Failure> {
        let mut before: VecDeque<_> = self.before.windows.clone().into();
        let main = before.pop_front();
        SHELL.set(Some(Shell {
            app: self.app.clone(),
            folders: self.folders.clone(),
            policies: self.policies.clone(),
            environment: make_engine(&self.folders)?,
            views: HashMap::new(),
            opened: self.before.next.saturating_sub(1).max(MAIN_NUMBER),
            engines: number,
            checked: false,
            lost_engine: false,
            losses: VecDeque::new(),
            before,
            told: None,
            lost: Vec::new(),
        }));
        let spec = Spec {
            number: MAIN_NUMBER,
            kind: MAIN.into(),
            params: BTreeMap::new(),
        };
        let comes_back = main.is_some();
        open(spec, main.and_then(|main| main.place), comes_back).map(drop)
    }
    fn clean_up(&mut self) {
        /// Longer than the end of a process takes, and short enough for the heartbeats.
        const LIMIT_MS: u32 = 1000;
        SHELL.take();
        let ended = engine::end_processes(std::process::id(), &self.folders.runtime, LIMIT_MS);
        if let Err(error) = ended {
            log::event(
                "shell.engineNotEnded",
                json!({"error": log::english(&error)}),
            );
        }
    }
    fn is_held(&mut self) -> bool {
        engine::is_held(&self.folders.user_data)
    }
    fn log(&mut self, event: &str, fields: Value) {
        start::log(event, fields, Some("engine"));
    }
    fn wait(&mut self, pause: Duration) {
        retry::wait(pause);
    }
}

/// Gives a notification of core to the current page of every window; a window without one counts it as missed.
pub fn fan_out(message: &Envelope) {
    let posts = with_shell(|shell| {
        let views = shell.views.iter_mut();
        let posts = views.map(|(label, view)| {
            let (text, error) = view.pages.deliver(message);
            (label.clone(), view.webview.clone(), text, error)
        });
        posts.collect::<Vec<_>>()
    });
    for (label, webview, text, error) in posts.unwrap_or_default() {
        if let Some(error) = error {
            log::event(
                "page.messageDropped",
                json!({"view": label, "error": error}),
            );
        }
        if let Some(text) = text {
            relay::post(&label, &webview, text);
        }
    }
}

/// Opens a window for a page (shell.openWindow). `answer` returns whether that page was still there to hear it. If it was
/// not, the page of the main window hears of a window that did not open.
pub fn open_new(
    kind: String,
    params: BTreeMap<String, Value>,
    answer: impl FnOnce(Result<WindowOpened, ErrorObject>) -> bool,
) {
    let spec = match new_spec(kind, params) {
        Ok(spec) => spec,
        Err(error) => {
            answer(Err(error));
            return;
        }
    };
    let window_id = spec.id();
    let opened = open_owned(spec);
    let error = opened.as_ref().err().cloned();
    let is_heard = answer(opened);
    match error {
        Some(error) if is_heard => log_lost(&window_id, &error),
        Some(error) => lost(window_id, error),
        None => {}
    }
}
fn open_owned(spec: Spec) -> Result<WindowOpened, ErrorObject> {
    let token = windows::core::GUID::new().map_err(|e| failed("token", e).error)?;
    let window_id = spec.id();
    open(spec, None, false).map_err(|failure| failure.refusal.error)?;
    Ok(WindowOpened {
        window_id,
        owner_token: format!("{token:?}"),
    })
}
fn new_spec(kind: String, params: BTreeMap<String, Value>) -> Result<Spec, ErrorObject> {
    let named = |c: char| c.is_ascii_alphanumeric() || c == '-';
    if kind.is_empty() || kind.len() > 64 || !kind.chars().all(named) {
        return Err(malformed(PAGE, "invalid window kind"));
    }
    if json!(params).to_string().len() > MAX_PARAMS_BYTES {
        return Err(malformed(PAGE, "window parameters are too large"));
    }
    let number = with_shell(|shell| {
        shell.opened += 1;
        shell.opened
    })
    .ok_or_else(|| busy().error)?;
    Ok(Spec {
        number,
        kind,
        params,
    })
}

/// Opens the windows that the shell before this one had open beside the main window, one after the other. One that does not
/// open is lost, and the others come all the same.
fn open_again() {
    let next = with_shell(|shell| shell.before.pop_front());
    let Some(window) = next.flatten() else {
        return;
    };
    let spec = Spec {
        number: window.number,
        kind: window.kind,
        params: window.params,
    };
    let id = spec.id();
    if let Err(failure) = open(spec, window.place, true) {
        lost(id, failure.refusal.error);
    }
    later(open_again);
}

fn log_lost(window: &str, error: &ErrorObject) {
    log::event("window.lost", json!({"window": window, "error": error}));
}
/// The user has lost a window, which is not the main one, and hears it from the page of the main window.
fn lost(window_id: String, error: ErrorObject) {
    log_lost(&window_id, &error);
    let message = Envelope::Notification {
        method: SHELL_WINDOW_LOST.into(),
        params: json!(WindowLost { window_id, error }),
    };
    with_shell(|shell| shell.lost.push(message));
    tell_lost();
}
/// Tells the page of the main window which windows are lost, as far as no page of it has heard that. Without a page now, the
/// next one hears it.
pub fn tell_lost() {
    let told = with_shell(|shell| {
        let mut views = shell.views.iter_mut();
        let (label, view) = views.find(|(label, view)| is_main(label) && view.has_page())?;
        let texts = shell.lost.drain(..).map(|lost| view.pages.deliver(&lost).0);
        let texts: Vec<_> = texts.flatten().collect();
        Some((label.clone(), view.webview.clone(), texts))
    });
    if let Some((label, webview, texts)) = told.flatten() {
        for text in texts {
            relay::post(&label, &webview, text);
        }
    }
}

/// Whether a page has loaded for as long as it may.
fn is_late(loads_since: Option<Instant>, now: Instant) -> bool {
    loads_since.is_some_and(|since| now.duration_since(since) >= WINDOW_LIMIT)
}

/// Called with each heartbeat.
pub fn each_second() {
    let late = with_shell(|shell| {
        let (views, now) = (shell.views.iter(), Instant::now());
        let late = views.filter(|(label, view)| !is_main(label) && is_late(view.loads_since, now));
        late.map(|(label, _)| label.clone()).collect::<Vec<_>>()
    });
    for label in late.unwrap_or_default() {
        let limit = WINDOW_LIMIT.as_secs();
        close_without_page(&label, &format!("its page did not load within {limit} s"));
    }
    tell_windows();
}

/// Tells the guardian which windows are open and where, if that is not what it heard last. It takes no word of them before
/// `shell.ready`.
fn tell_windows() {
    if start::open_step().is_some() {
        return;
    }
    let changed = with_shell(|shell| {
        let windows = shell.windows();
        if windows == shell.told {
            return None;
        }
        shell.told = windows.clone();
        windows
    });
    let Some(windows) = changed.flatten() else {
        return;
    };
    let (windows, without) = place::fitting(windows);
    if without > 0 {
        log::event("window.paramsLeftOut", json!({"count": without}));
    }
    if !guardian::tell::<ShellWindowsMethod>(&windows) {
        with_shell(|shell| shell.told = None);
    }
}

/// `place`: where the window comes up, unless that screen is gone. `comes_back`: [`View::comes_back`]. Returns the label of
/// the window.
fn open(spec: Spec, place: Option<WindowPlace>, comes_back: bool) -> Result<String, Failure> {
    let (app, environment, user_data, label) = with_shell(|shell| {
        (
            shell.app.clone(),
            shell.environment.clone(),
            shell.folders.user_data.clone(),
            format!("{}:{}", spec.id(), shell.engines),
        )
    })
    .ok_or_else(busy)?;
    let limit = (!is_main(&label)).then_some(WINDOW_LIMIT);
    let (window, given_up) = step(limit, || build(&app, environment, user_data, &label));
    let window = window.map_err(|e| match given_up {
        true => Refusal::window("window: the web engine did not finish it").into(),
        false => Failure::window(&e, failed("window", &e)),
    })?;
    if let Err(refusal) = connect(&window, &label, spec, place, comes_back) {
        with_shell(|shell| shell.views.remove(&label));
        let _ = window.destroy();
        return Err(refusal.into());
    }
    Ok(label)
}

/// Makes a hidden window with an empty page: the engine check and the event handlers come before any page of ours.
fn build(
    app: &AppHandle,
    environment: ICoreWebView2Environment,
    user_data: PathBuf,
    label: &str,
) -> tauri::Result<WebviewWindow> {
    let blank = Url::parse("about:blank").map_err(tauri::Error::InvalidUrl)?;
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::External(blank))
        .title(TITLE)
        .inner_size(1280.0, 800.0)
        .visible(false)
        // Else the new page takes the keyboard at once, and the hidden window becomes the active one with it. Once a window
        // is active its page gets the keyboard.
        .focused(false)
        .with_environment(environment)
        // The environment decides where the data goes. Without this Tauri makes a folder of its own in the profile.
        .data_directory(user_data)
        .general_autofill_enabled(false)
        .disable_drag_drop_handler()
        .on_new_window(|url, _| {
            log::event("window.popupBlocked", json!({"url": url.as_str()}));
            NewWindowResponse::Deny
        })
        .on_permission_request(|_, kind| {
            let kind = format!("{kind:?}");
            log::event("window.permissionDenied", json!({"kind": kind}));
            PermissionResponse::Deny
        })
        .on_download(|_, _| false)
        .build()?;
    let label = label.to_string();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { api, .. } => {
            if is_main(&label) {
                user_ends();
            }
            if !may_go(&label) {
                api.prevent_close();
            }
        }
        WindowEvent::Destroyed => closed(&label),
        _ => {}
    });
    Ok(window)
}

/// The user closes the main window, and that ends the program. The guardian hears it now and not when the window has gone:
/// Windows waits for processes of the engine there, and one that stands still would keep the goodbye back. The guardian
/// ends core and audio at once then, so their links end before it.
fn user_ends() {
    clock::stop();
    relay::stop();
    guardian::say_goodbye();
}

/// The number of the engine that shows the window with this label.
pub fn engine_of(label: &str) -> u32 {
    let number = label.rsplit(':').next();
    number.and_then(|n| n.parse().ok()).unwrap_or_default()
}

pub fn is_main(label: &str) -> bool {
    label.split(':').next() == Some(MAIN)
}

/// Whether the start waits for the page of this window: the main one, until it is on the screen.
fn is_awaited(label: &str) -> bool {
    is_main(label) && start::open_step().is_some()
}

/// The page of a window has loaded, or it has not, and then `result` says why. With the first page of the main window that
/// window comes on the screen, and the start is over. Without it nobody could use the program, so the shell ends. Any other
/// page is loaded again, as after the end of its renderer.
pub fn page_loaded(label: &str, result: Result<(), String>) {
    let ends_the_start = is_awaited(label);
    if let Err(error) = result {
        if ends_the_start {
            Refusal::window(format!("the first page did not load: {error}")).exit();
        }
        log::event("page.notLoaded", json!({"view": label, "error": error}));
        if let Some(after) = after_loss(label) {
            go_on(label, after);
        }
        return;
    }
    let view = with_view(label, |view| {
        view.loads_since = None;
        (!view.is_closing).then_some((view.window, view.comes_back))
    });
    let (Some(window), Some((handle, comes_back))) = (window(label), view.flatten()) else {
        return;
    };
    if is_main(label) {
        guardian::set_standing(false);
    }
    if ends_the_start {
        start::log("page.loaded", json!({}), Some("show"));
    }
    let shown = match comes_back {
        true => front::without_keyboard(|| window.show()),
        false => window.show(),
    };
    if let Err(error) = shown {
        log::event("window.notShown", json!({"error": log::english(&error)}));
    } else if ends_the_start {
        if !comes_back {
            front::take(handle);
        }
        start::log("window.shown", json!({}), None);
        guardian::tell::<ShellReadyMethod>(&Empty {});
        tell_windows();
        later(open_again);
    }
}

/// What becomes of a window that has lost its page. None stays without one (ADR-0015 item 6a).
#[derive(Debug, PartialEq, Eq)]
pub enum AfterLoss {
    Load,
    CloseWindow,
    /// The guardian then starts it anew.
    EndShell,
}
fn after(is_within_budget: bool, label: &str) -> AfterLoss {
    match (is_within_budget, is_main(label)) {
        (true, _) => AfterLoss::Load,
        (false, true) => AfterLoss::EndShell,
        (false, false) => AfterLoss::CloseWindow,
    }
}
/// A window has lost its page: counts that and says what is next, unless there is no such window.
pub fn after_loss(label: &str) -> Option<AfterLoss> {
    with_view(label, |view| {
        after(within_budget(&mut view.failures, Instant::now()), label)
    })
}
pub fn go_on(label: &str, after: AfterLoss) {
    const AGAIN: &str = "it has lost its page again and again";
    match after {
        AfterLoss::Load => load(label),
        AfterLoss::CloseWindow => close_without_page(label, AGAIN),
        AfterLoss::EndShell => Refusal::window(format!("the main window: {AGAIN}")).exit(),
    }
}
/// Loads the window's own address. That is not Reload, which would repeat the empty first page if the renderer ended before
/// ours was there.
fn load(label: &str) {
    let page = with_view(label, |view| {
        view.loads_since = Some(Instant::now());
        (view.webview.clone(), view.spec.address())
    });
    let Some((webview, address)) = page else {
        return;
    };
    if is_main(label) {
        guardian::set_standing(true);
    }
    // SAFETY: a live webview of this thread and a null-terminated string; the call returns at once.
    if let Err(error) = unsafe { webview.Navigate(&HSTRING::from(address.as_str())) } {
        let error = log::english(&error);
        log::event("page.notLoaded", json!({"view": label, "error": error}));
    }
}
/// Closes a window that is not the main one and has no page.
fn close_without_page(label: &str, why: &str) {
    let id = with_view(label, |view| {
        let is_first = !std::mem::replace(&mut view.is_lost, true);
        is_first.then(|| view.spec.id())
    });
    if let Some(id) = id.flatten() {
        lost(id, Refusal::window(format!("window: {why}")).error);
        let label = label.to_string();
        later(move || close(&label));
    }
}

fn connect(
    window: &WebviewWindow,
    label: &str,
    spec: Spec,
    place: Option<WindowPlace>,
    comes_back: bool,
) -> Result<(), Refusal> {
    let (sender, receiver) = mpsc::channel();
    let name = label.to_string();
    window
        .with_webview(move |webview| {
            // SAFETY: called on the main thread with the live controller of this window.
            let wired = unsafe { webview.controller().CoreWebView2() }
                .and_then(|view| wire::connect(&name, &view).map(|()| view));
            let _ = sender.send(wired.map(SendOnMain));
        })
        .map_err(|e| failed("engine", e))?;
    // On the main thread with_webview runs its closure before it returns.
    let webview = receiver
        .try_recv()
        .map_err(|e| failed("engine", e))?
        .map_err(|e| failed("engine", e))?
        .0;
    check_engine(&webview)?;
    let handle = window.hwnd().map_err(|e| failed("window", e))?;
    let place = place.filter(place::is_on_a_screen);
    if let Some(place) = &place {
        place::put(handle, place).map_err(|e| failed("place", e))?;
        if place.maximized {
            window.maximize().map_err(|e| failed("place", e))?;
        }
    }
    let muted = wire::is_muted(&webview).map_err(|e| failed("engine", e))?;
    let (address, id, kind) = (spec.address(), spec.id(), spec.kind.clone());
    let engine = with_shell(|shell| {
        let view = View {
            spec,
            webview: webview.clone(),
            pages: Pages::default(),
            failures: VecDeque::new(),
            loads_since: Some(Instant::now()),
            window: handle,
            comes_back,
            place,
            is_closing: false,
            is_lost: false,
        };
        shell.views.insert(label.into(), view);
        shell.engines
    });
    // SAFETY: a live webview of this thread and a null-terminated string.
    unsafe { webview.Navigate(&HSTRING::from(address.as_str())) }.map_err(|e| failed("page", e))?;
    let fields = json!({"window": id, "kind": kind, "engine": engine, "muted": muted});
    start::log("window.opened", fields, Some("page"));
    Ok(())
}

/// The channel above is used on one thread only; its closure must be Send by its signature.
struct SendOnMain(ICoreWebView2);
// SAFETY: the value is created and received on the main thread (with_webview runs in place there).
unsafe impl Send for SendOnMain {}

/// Judges every engine once, behind its first window.
fn check_engine(webview: &ICoreWebView2) -> Result<(), Refusal> {
    let Some((environment, folders, policies)) = with_shell(|shell| {
        (!std::mem::replace(&mut shell.checked, true)).then(|| {
            (
                shell.environment.clone(),
                shell.folders.clone(),
                shell.policies.clone(),
            )
        })
    })
    .flatten() else {
        return Ok(());
    };
    let facts = engine::describe(&environment, webview);
    let (report, refusal) = judge(facts, &folders, policies)?;
    log::event(SHELL_PIN_CHECK, json!(report));
    guardian::tell::<ShellPinCheckMethod>(&report);
    refusal.map_or(Ok(()), Err)
}
/// The report about the engine and what is wrong with it. Without the facts there is no report, and nothing is known to be
/// wrong either, so that is no refusal.
fn judge(
    facts: windows::core::Result<Engine>,
    folders: &Folders,
    policies: Vec<Policy>,
) -> Result<(PinCheck, Option<Refusal>), Refusal> {
    let facts = facts.map_err(|e| failed("the engine cannot be read", e))?;
    let (runtime, user_data) = (&folders.runtime, &folders.user_data);
    Ok(pins::judge(&facts, runtime, user_data, policies))
}

/// Called for every window when the browser process has ended. Returns whether the windows are made again (ADR-0015
/// item 6); otherwise the shell cannot go on, and the guardian starts it anew.
pub fn browser_lost(label: &str) -> bool {
    let decided = with_shell(|shell| {
        // Another window has said it already, or this one is still there from an engine before.
        if shell.lost_engine || engine_of(label) != shell.engines {
            return (true, false);
        }
        shell.lost_engine = within_budget(&mut shell.losses, Instant::now());
        for view in shell.views.values_mut() {
            view.loads_since = None;
        }
        (shell.lost_engine, shell.lost_engine)
    });
    let (again, first) = decided.unwrap_or_default();
    if first {
        guardian::set_standing(true);
        // The engine never says what becomes of a window that it was making.
        give_up();
        later(|| {
            if let Err(refusal) = recreate() {
                refusal.exit();
            }
        });
    }
    again
}

/// Makes the engine again, and after it every window.
fn recreate() -> Result<(), Refusal> {
    let folders = with_shell(|shell| {
        shell.lost_engine = false;
        shell.checked = false;
        shell.engines += 1;
        shell.folders.clone()
    });
    let Some(folders) = folders.filter(|_| !is_ending()) else {
        return Ok(());
    };
    let (environment, _) = step(None, || make_engine(&folders));
    if is_ending() {
        return Ok(());
    }
    let environment = environment?;
    let _former = with_shell(|shell| std::mem::replace(&mut shell.environment, environment));
    later(remake_next);
    Ok(())
}
/// Makes the next window of a former engine again, the main one first. If this engine is lost too, that window and those
/// after it are left to the next engine.
fn remake_next() {
    let next = with_shell(|shell| {
        let engine = shell.engines;
        let views = shell.views.iter_mut();
        let old = views.filter(|(label, view)| engine_of(label) != engine && !view.is_closing);
        let (label, view) = old.min_by_key(|(_, view)| view.spec.number)?;
        let next = (label.clone(), view.spec.clone(), view.place());
        (!shell.lost_engine).then_some(next)
    });
    let Some((label, spec, place)) = next.flatten().filter(|_| !is_ending()) else {
        return;
    };
    // A page that is still current ends with its window: what it left waiting for core is given up.
    relay::retire(&label, "recreated");
    let id = spec.id();
    // The new window comes first: Tauri ends the program with its last window.
    let opened = open(spec, place, false);
    let is_lost_again = with_shell(|shell| shell.lost_engine).unwrap_or_default();
    // The user can have closed it meanwhile. It goes after this.
    let is_closing = with_view(&label, |view| view.is_closing).unwrap_or(true);
    match opened {
        Ok(new) if is_closing => close(&new),
        Err(_) if is_closing || is_lost_again => {}
        Err(failure) if is_main(&label) => failure.refusal.exit(),
        opened => {
            let was = with_shell(|shell| shell.views.remove(&label)).flatten();
            if let Some(window) = window(&label) {
                let _ = window.destroy();
            }
            match opened {
                // What the old window missed counts on in the new one, until its first page speaks.
                Ok(new) => {
                    let missed = was.map_or(0, |was| was.pages.missed);
                    with_view(&new, |view| view.pages.missed += missed);
                }
                Err(failure) => lost(id, failure.refusal.error),
            }
        }
    }
    later(remake_next);
}

/// Closes a window whose page has called window.close(); the engine itself only takes the page away.
pub fn close(label: &str) {
    let window = window(label);
    if let Some(Err(error)) = window.map(|window| window.close()) {
        log::event("window.notClosed", json!({"error": log::english(&error)}));
    }
}
/// Whether a window that is to be closed may go now. Tauri takes the same lock of this thread to make a window and to let
/// one go (WebviewWrapper::drop in tauri-runtime-wry), so while the engine makes a window the shell would stand still for
/// good. The window disappears at once then, and goes after that. The program that ends with the main window waits for no
/// other one.
fn may_go(label: &str) -> bool {
    if !steps::is_waiting() {
        return true;
    }
    let is_first = with_view(label, |view| !std::mem::replace(&mut view.is_closing, true));
    if is_first == Some(true) {
        if is_main(label) {
            give_up();
        }
        if let Some(Err(error)) = window(label).map(|window| window.hide()) {
            log::event("window.notClosed", json!({"error": log::english(&error)}));
        }
        let label = label.to_string();
        later(move || close(&label));
    }
    false
}
/// Whether the program ends as soon as the work of the main thread is done.
fn is_ending() -> bool {
    // While it is made again there are two of it.
    let ending = with_shell(|shell| {
        let views = shell.views.iter();
        let mut mains = views.filter(|(label, _)| is_main(label)).peekable();
        mains.peek().is_none() || mains.any(|(_, view)| view.is_closing)
    });
    ending.unwrap_or(true)
}

/// A window is gone. One that was made again on a new engine is no longer listed under its old label.
fn closed(label: &str) {
    let gone = with_shell(|shell| {
        // The other windows end with the main one, without an event of their own.
        let main = shell.views.get(label)?.spec.number == MAIN_NUMBER;
        let ends = |at: &String| main || at == label;
        let gone: Vec<_> = shell.views.extract_if(|at, _| ends(at)).collect();
        Some((main.then(|| shell.app.clone()), gone))
    });
    let Some((app, gone)) = gone.flatten() else {
        return;
    };
    for (label, view) in gone {
        if let Some(page) = &view.pages.current {
            relay::page_ended(&label, &page.id);
        }
        let stats = view.pages.current.map(|page| page.stats());
        let missed = view.pages.missed;
        let fields =
            json!({"window": view.spec.id(), "stats": stats, "missedNotifications": missed});
        log::event("window.closed", fields);
    }
    if let Some(app) = app {
        app.exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_budget_allows_three_failures_within_five_minutes() {
        let start = Instant::now();
        let mut failures = VecDeque::new();
        for (seconds, allowed) in [
            (0, true),
            (1, true),
            (2, true),
            (3, false),
            (299, false),
            // The first failure is five minutes old, which makes room for one more.
            (300, true),
            (300, false),
            (301, true),
        ] {
            let now = start + Duration::from_secs(seconds);
            assert_eq!(within_budget(&mut failures, now), allowed, "{seconds} s");
        }
    }

    #[test]
    fn a_page_that_loads_is_late_at_the_limit_and_one_that_has_loaded_never_is() {
        let start = Instant::now();
        let just_before = start + WINDOW_LIMIT - Duration::from_millis(1);
        assert!(!is_late(Some(start), just_before));
        assert!(is_late(Some(start), start + WINDOW_LIMIT));
        assert!(!is_late(None, start + WINDOW_LIMIT));
    }

    #[test]
    fn no_window_stays_without_a_page() {
        for (label, is_within_budget, expected) in [
            ("main:1", true, AfterLoss::Load),
            ("main:3", false, AfterLoss::EndShell),
            ("w2:1", true, AfterLoss::Load),
            ("w2:1", false, AfterLoss::CloseWindow),
        ] {
            assert_eq!(after(is_within_budget, label), expected, "{label}");
        }
    }

    #[test]
    fn an_engine_that_cannot_be_read_is_not_refused() {
        let folders = Folders {
            runtime: "webview2".into(),
            user_data: "webview".into(),
        };
        let gone = windows::core::Error::from(windows::Win32::Foundation::E_ACCESSDENIED);
        let refusal = judge(Err(gone), &folders, vec![]).unwrap_err();
        let detail = "the engine cannot be read: Error { code: HRESULT(0x80070005) }";
        assert_eq!(refusal, Refusal::window(detail));
        assert_eq!(refusal.exit_code, 1);
    }

    #[test]
    fn a_label_names_the_engine_of_its_window() {
        assert_eq!((engine_of("main:1"), engine_of("w12:30")), (1, 30));
        assert_eq!((is_main("main:12"), is_main("w12:1")), (true, false));
    }

    #[test]
    fn a_window_keeps_its_id_and_its_parameters_in_its_address() {
        let spec = |number| Spec {
            number,
            kind: "mixer".into(),
            params: [("n".to_string(), json!(1))].into(),
        };
        assert_eq!(spec(1).id(), "main");
        assert_eq!(spec(2).id(), "w2");
        assert_eq!(
            spec(2).address().query(),
            Some("window=w2&kind=mixer&params=%7B%22n%22%3A1%7D")
        );
    }
}
