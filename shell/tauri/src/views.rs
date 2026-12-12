// SPDX-License-Identifier: GPL-3.0-or-later
//! The windows of the UI. Everything here runs on the main thread, which owns every WebView2 object. A WebView2 event
//! handler must not open a window or wait (the engine cannot call back into a handler), so such work is done `later`.
use crate::hop::{Pages, Target, target};
use crate::pins::{self, Refusal};
use crate::{engine, log, pages};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::http::StatusCode;
use tauri::webview::{NewWindowResponse, PageLoadEvent, PermissionResponse};
use tauri::{AppHandle, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use utai_ipc::{Envelope, Event, Id, RpcError, coded, envelope, malformed};
use utai_protocol::constants::{IPC_PEER_GONE, RESTART_MAX, RESTART_WINDOW_SEC};
use utai_protocol::methods::*;
use utai_protocol::types::*;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{IsDocumentPlayingAudioChangedEventHandler, ProcessFailedEventHandler};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::core::{BOOL, HSTRING, Interface};

pub const MAIN: &str = "main";
/// What a new window gets from the one that opened it travels in its address.
const MAX_PARAMS_BYTES: usize = 16 * 1024;

/// Where the parts of the program lie.
#[derive(Clone)]
pub struct Folders {
    pub runtime: PathBuf,
    pub user_data: PathBuf,
}

struct Shell {
    app: AppHandle,
    folders: Folders,
    policies: Vec<Policy>,
    environment: ICoreWebView2Environment,
    views: HashMap<String, View>,
    opened: u32,
    checked: bool,
}
struct View {
    webview: ICoreWebView2,
    pages: Pages,
    failures: VecDeque<Instant>,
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
fn with_view<T>(window: &str, f: impl FnOnce(&mut View) -> T) -> Option<T> {
    with_shell(|shell| shell.views.get_mut(window).map(f)).flatten()
}

/// Runs `f` on the main thread after the current event handler has returned.
fn later(f: impl FnOnce() + Send + 'static) {
    let Some(app) = with_shell(|shell| shell.app.clone()) else {
        return;
    };
    // On the main thread itself run_on_main_thread would run `f` at once.
    let posted = std::thread::Builder::new().spawn(move || app.run_on_main_thread(f));
    if let Err(error) = posted {
        log::event("shell.notPosted", json!({"error": error.to_string()}));
    }
}

fn qpc() -> QpcSync {
    let (mut counter, mut frequency) = (0, 0);
    // SAFETY: both pointers are valid; the calls cannot fail on supported systems (Windows XP and later).
    unsafe {
        let _ = QueryPerformanceFrequency(&mut frequency);
        let _ = QueryPerformanceCounter(&mut counter);
    }
    QpcSync {
        qpc: counter,
        qpc_frequency: frequency,
    }
}

/// Makes the engine, opens the main window and checks that the engine is the bundled one before it loads any page.
pub fn start(app: &AppHandle, folders: Folders, policies: Vec<Policy>) -> Result<(), Refusal> {
    // SAFETY: initialises COM for this thread; the main thread keeps it for its whole life.
    unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()
    }
    .map_err(|e| Refusal::window(format!("COM: {e}")))?;
    let environment = engine::create(&folders.runtime, &folders.user_data)
        .map_err(|e| Refusal::window(format!("the web engine did not start: {e}")))?;
    SHELL.with(|shell| {
        *shell.borrow_mut() = Some(Shell {
            app: app.clone(),
            folders,
            policies,
            environment,
            views: HashMap::new(),
            opened: 0,
            checked: false,
        });
    });
    open(MAIN.into(), &BTreeMap::new()).map_err(|e| match e {
        Failure::Refused(refusal) => refusal,
        Failure::Window(error) => Refusal::window(error.english_detail),
    })?;
    Ok(())
}

pub enum Failure {
    Refused(Refusal),
    Window(ErrorObject),
}
fn failed(step: &str, error: impl std::fmt::Display) -> Failure {
    Failure::Window(coded("SHELL_WINDOW_FAILED", format!("{step}: {error}")))
}

/// Opens a window. The page learns its window id, its kind and its parameters from its address.
fn open(kind: String, params: &BTreeMap<String, Value>) -> Result<WindowOpened, Failure> {
    let named = |c: char| c.is_ascii_alphanumeric() || c == '-';
    if kind.is_empty() || kind.len() > 64 || !kind.chars().all(named) {
        return Err(Failure::Window(malformed("invalid window kind")));
    }
    let params = json!(params).to_string();
    if params.len() > MAX_PARAMS_BYTES {
        return Err(Failure::Window(malformed(
            "window parameters are too large",
        )));
    }
    let (app, environment, id) = with_shell(|shell| {
        shell.opened += 1;
        let id = match shell.opened {
            1 => MAIN.to_string(),
            n => format!("w{n}"),
        };
        (shell.app.clone(), shell.environment.clone(), id)
    })
    .ok_or_else(|| failed("state", "busy"))?;

    // The window loads an empty page first: the engine check and the handlers below come before any page of ours.
    let blank = Url::parse("about:blank").map_err(|e| failed("address", e))?;
    let window = WebviewWindowBuilder::new(&app, &id, WebviewUrl::External(blank))
        .title("UtaiEditor")
        .inner_size(1280.0, 800.0)
        .visible(false)
        .with_environment(environment)
        .general_autofill_enabled(false)
        .disable_drag_drop_handler()
        .on_navigation(|url| {
            let allowed = pages::may_show(url);
            if !allowed {
                log::event("window.navigationBlocked", json!({"url": url.as_str()}));
            }
            allowed
        })
        .on_new_window(|url, _| {
            log::event("window.popupBlocked", json!({"url": url.as_str()}));
            NewWindowResponse::Deny
        })
        .on_permission_request(|_, kind| {
            log::event(
                "window.permissionDenied",
                json!({"kind": format!("{kind:?}")}),
            );
            PermissionResponse::Deny
        })
        .on_download(|_, _| false)
        .on_page_load(|window, load| {
            if load.event() == PageLoadEvent::Finished
                && load.url().scheme() != "about"
                && let Err(error) = window.show()
            {
                log::event("window.notShown", json!({"error": error.to_string()}));
            }
        })
        .build()
        .map_err(|e| failed("window", e))?;

    let label = id.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            closed(&label);
        }
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    let label = id.clone();
    window
        .with_webview(move |webview| {
            // SAFETY: called on the main thread with the live controller of this window.
            let wired = unsafe { webview.controller().CoreWebView2() }
                .and_then(|view| wire(&label, &view).map(|()| view));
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
    let address = pages::address(&[("window", &id), ("kind", &kind), ("params", &params)]);
    with_shell(|shell| {
        shell.views.insert(
            id.clone(),
            View {
                webview: webview.clone(),
                pages: Pages::default(),
                failures: VecDeque::new(),
            },
        );
    });
    // SAFETY: a live webview of this thread and a null-terminated string.
    unsafe { webview.Navigate(&HSTRING::from(address.as_str())) }.map_err(|e| failed("page", e))?;
    log::event("window.opened", json!({"window": id, "kind": kind}));
    Ok(WindowOpened {
        window_id: id,
        owner_token: format!(
            "{:?}",
            windows::core::GUID::new().map_err(|e| failed("token", e))?
        ),
    })
}

/// The channel above is used on one thread only; its closure must be Send by its signature.
struct SendOnMain(ICoreWebView2);
// SAFETY: the value is created and received on the main thread (with_webview runs in place there).
unsafe impl Send for SendOnMain {}

/// Judges the engine once, behind the first window.
fn check_engine(webview: &ICoreWebView2) -> Result<(), Failure> {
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
    let facts = engine::describe(&environment, webview)
        .map_err(|e| Failure::Refused(Refusal::pin("engine", format!("unreadable: {e}"))))?;
    let (report, refusal) = pins::judge(&facts, &folders.runtime, &folders.user_data, policies);
    log::event(SHELL_PIN_CHECK, json!(report));
    refusal.map_or(Ok(()), |refusal| Err(Failure::Refused(refusal)))
}

fn wire(window: &str, webview: &ICoreWebView2) -> windows::core::Result<()> {
    // SAFETY: all calls are on the main thread with a live webview; the handlers own what they use.
    unsafe {
        let settings = webview.Settings()?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        // The engine's own menu can read the page aloud and print it; the control kit brings its own menus.
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(cfg!(debug_assertions))?;
        settings
            .cast::<ICoreWebView2Settings4>()?
            .SetIsPasswordAutosaveEnabled(false)?;
        // Only bundled pages are shown, so there is no address to look up at a reputation service.
        settings
            .cast::<ICoreWebView2Settings8>()?
            .SetIsReputationCheckingRequired(false)?;

        // ADR-0015 item 12: every window is muted, and a page that plays sound anyway is an error.
        let audio: ICoreWebView2_8 = webview.cast()?;
        audio.SetIsMuted(true)?;
        let mut token = 0;
        let label = window.to_string();
        audio.add_IsDocumentPlayingAudioChanged(
            &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |view, _| {
                let mut playing = BOOL(0);
                if let Some(view) = view {
                    view.cast::<ICoreWebView2_8>()?
                        .IsDocumentPlayingAudio(&mut playing)?;
                }
                if playing.as_bool() {
                    let error = coded("UI_AUDIO_EMITTED", "a page of the UI plays audio");
                    log::event(
                        SHELL_UI_AUDIO_EMITTED,
                        json!(UiAudioEmitted {
                            window_id: label.clone(),
                            error
                        }),
                    );
                }
                Ok(())
            })),
            &mut token,
        )?;
        let label = window.to_string();
        webview.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    process_failed(&label, &args)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

/// Names of COREWEBVIEW2_PROCESS_FAILED_KIND and _REASON, in the order of their values. The bindings do not name the
/// last reason yet; the runtime reports it for a process that ended with exit code 0.
const FAILED_KINDS: [&str; 10] = [
    "browserProcessExited",
    "renderProcessExited",
    "renderProcessUnresponsive",
    "frameRenderProcessExited",
    "utilityProcessExited",
    "sandboxHelperProcessExited",
    "gpuProcessExited",
    "ppapiPluginProcessExited",
    "ppapiBrokerProcessExited",
    "unknownProcessExited",
];
const FAILED_REASONS: [&str; 8] = [
    "unexpected",
    "unresponsive",
    "terminated",
    "crashed",
    "launchFailed",
    "outOfMemory",
    "profileDeleted",
    "normalExit",
];

/// What to do about a failed process. A lost renderer is reloaded, unless it keeps failing; the engine restarts its
/// helper processes itself. Without its browser process the shell cannot go on: it ends, and the guardian starts it anew.
fn remedy(
    kind: COREWEBVIEW2_PROCESS_FAILED_KIND,
    failures: &mut VecDeque<Instant>,
    now: Instant,
) -> RendererAction {
    if kind != COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
        return RendererAction::None;
    }
    let window = Duration::from_secs(RESTART_WINDOW_SEC);
    failures.retain(|at| now.duration_since(*at) < window);
    if failures.len() as u64 >= RESTART_MAX {
        return RendererAction::None;
    }
    failures.push_back(now);
    RendererAction::Reload
}

fn process_failed(
    window: &str,
    args: &ICoreWebView2ProcessFailedEventArgs,
) -> windows::core::Result<()> {
    let (mut kind, mut reason, mut exit_code) = Default::default();
    // SAFETY: plain property reads on the live event arguments.
    unsafe {
        args.ProcessFailedKind(&mut kind)?;
        let args: ICoreWebView2ProcessFailedEventArgs2 = args.cast()?;
        args.Reason(&mut reason)?;
        args.ExitCode(&mut exit_code)?;
    }
    let name = |names: &[&str], value: i32| {
        let known = usize::try_from(value).ok().and_then(|at| names.get(at));
        known.map_or_else(|| value.to_string(), |name| name.to_string())
    };
    let (webview, action) = with_view(window, |view| {
        let action = remedy(kind, &mut view.failures, Instant::now());
        (Some(view.webview.clone()), action)
    })
    .unwrap_or((None, RendererAction::None));
    log::event(
        SHELL_RENDERER_GONE,
        json!(RendererGone {
            window_id: window.into(),
            kind: name(&FAILED_KINDS, kind.0),
            reason: Some(name(&FAILED_REASONS, reason.0)),
            pid: None,
            exit_code: Some(format!("{exit_code:#010X}")),
            action: action.clone(),
        }),
    );
    match (action, webview) {
        // SAFETY: a live webview of this thread; Reload starts a new renderer and returns at once.
        (RendererAction::Reload, Some(webview)) => unsafe { webview.Reload() },
        _ if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
            later(|| Refusal::window("the browser process ended").exit());
            Ok(())
        }
        _ => Ok(()),
    }
}

fn closed(window: &str) {
    // The other windows end with the main one, without an event of their own.
    let gone: Vec<(String, View)> = with_shell(|shell| {
        let ends = |id: &String| window == MAIN || id == window;
        shell.views.extract_if(|id, _| ends(id)).collect()
    })
    .unwrap_or_default();
    for (id, view) in gone {
        let stats = view.pages.current.map(|page| page.stats());
        log::event("window.closed", json!({"window": id, "stats": stats}));
    }
    if window == MAIN {
        with_shell(|shell| shell.app.clone()).inspect(|app| app.exit(0));
    }
}

/// Takes a batch of messages from a page; called in the engine's request handler.
pub fn receive(window: &str, page: &str, batch: &str, body: &[u8]) -> StatusCode {
    let now = qpc().qpc;
    let received = match with_view(window, |view| view.pages.receive(page, batch, body, now)) {
        None => return StatusCode::SERVICE_UNAVAILABLE,
        Some(Err(status)) => return status,
        Some(Ok(None)) => return StatusCode::NO_CONTENT,
        Some(Ok(Some(received))) => received,
    };
    if let Some(old) = &received.replaced {
        log::event(
            "page.replaced",
            json!({"window": window, "stats": old.stats()}),
        );
    }
    if received.missing > 0 {
        log::event(
            "page.batchesLost",
            json!({"window": window, "count": received.missing}),
        );
    }
    for event in received.events {
        match event {
            Event::Message(message) => handle(window, page, message),
            Event::Reply(reply) => answer(window, page, &reply),
            Event::ProtocolError(error) => dropped(window, &error),
            Event::UnknownNotification { method, first } => {
                if first {
                    dropped(window, &malformed(format!("unknown notification {method}")));
                }
            }
            Event::Clock(_) => dropped(window, &malformed("a clock record from a page")),
        }
    }
    StatusCode::NO_CONTENT
}
fn dropped(window: &str, error: &ErrorObject) {
    log::event(
        "page.messageDropped",
        json!({"window": window, "error": error}),
    );
}

fn handle(window: &str, page: &str, message: Envelope) {
    let (id, method) = match &message {
        Envelope::Request { id, method, .. } => (Some(id.clone()), method.clone()),
        Envelope::Notification { method, .. } => (None, method.clone()),
        // The shell sends no requests to a page, so the endpoint reports these as unsolicited.
        Envelope::Response { .. } | Envelope::Error { .. } => return,
    };
    let refused = match (target(&method), id) {
        (Target::Shell, Some(id)) => return serve(window, page, id, &message),
        (Target::Core, id) => to_core(id),
        (Target::Shell | Target::Refused, id) => id
            .map(envelope::unknown_request)
            .ok_or_else(|| malformed(format!("{method} is not a notification for the shell"))),
    };
    match refused {
        Ok(reply) => answer(window, page, &reply),
        Err(error) => dropped(window, &error),
    }
}

/// Until the pipe to core exists, every message to it fails the way it does when core is gone.
fn to_core(id: Option<Id>) -> Result<Envelope, ErrorObject> {
    let mut error = coded(IPC_PEER_GONE, "there is no connection to core");
    error.params.insert("component".into(), json!("core"));
    id.map(|id| Envelope::Error {
        id: Some(id),
        error: RpcError::application(error.clone()),
    })
    .ok_or(error)
}

fn serve(window: &str, page: &str, id: Id, message: &Envelope) {
    let reply = |id: &Id, result: Result<Envelope, ErrorObject>| {
        result.unwrap_or_else(|error| Envelope::Error {
            id: Some(id.clone()),
            error: RpcError::application(error),
        })
    };
    if let Ok(params) = envelope::typed_params::<ShellOpenWindowMethod>(message) {
        let (window, page) = (window.to_string(), page.to_string());
        later(move || {
            let opened = open(params.kind, &params.params).map_err(|failure| match failure {
                Failure::Window(error) => error,
                Failure::Refused(refusal) => refusal.error,
            });
            let result =
                opened.and_then(|o| envelope::response::<ShellOpenWindowMethod>(id.clone(), &o));
            answer(&window, &page, &reply(&id, result));
        });
        return;
    }
    let result = envelope::response::<ShellQpcSyncMethod>(id.clone(), &qpc());
    answer(window, page, &reply(&id, result));
}

/// Sends a message to a page, unless another page has taken its place.
fn answer(window: &str, page: &str, message: &Envelope) {
    let encoded = with_view(window, |view| {
        let current = view.pages.current.as_mut().filter(|p| p.id == page)?;
        Some((view.webview.clone(), current.encode(message)))
    });
    match encoded.flatten() {
        // SAFETY: a live webview of this thread and a null-terminated string; the call only queues the message.
        Some((webview, Ok(text))) => unsafe {
            if let Err(error) = webview.PostWebMessageAsString(&HSTRING::from(text)) {
                log::event(
                    "page.notReached",
                    json!({"window": window, "error": error.to_string()}),
                );
            }
        },
        Some((_, Err(error))) => dropped(window, &error),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_renderer_is_reloaded_until_it_keeps_failing() {
        let gone = COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED;
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut failures = VecDeque::new();
        for n in 0..RESTART_MAX {
            assert_eq!(remedy(gone, &mut failures, at(n)), RendererAction::Reload);
        }
        assert_eq!(
            remedy(gone, &mut failures, at(RESTART_MAX)),
            RendererAction::None
        );
        // The first failure leaves the window, which makes room for one more reload.
        assert_eq!(
            remedy(gone, &mut failures, at(RESTART_WINDOW_SEC)),
            RendererAction::Reload
        );
        assert_eq!(
            remedy(gone, &mut failures, at(RESTART_WINDOW_SEC)),
            RendererAction::None
        );
    }

    #[test]
    fn other_failures_are_left_to_the_engine() {
        let mut failures = VecDeque::new();
        for kind in (0..FAILED_KINDS.len() as i32).filter(|&kind| kind != 1) {
            let kind = COREWEBVIEW2_PROCESS_FAILED_KIND(kind);
            assert_eq!(
                remedy(kind, &mut failures, Instant::now()),
                RendererAction::None
            );
        }
        assert!(failures.is_empty());
        assert_eq!(FAILED_KINDS[1], "renderProcessExited");
        assert_eq!(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED.0, 1);
        assert_eq!(FAILED_KINDS[9], "unknownProcessExited");
        assert_eq!(COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED.0, 9);
        assert_eq!(FAILED_REASONS[6], "profileDeleted");
        assert_eq!(COREWEBVIEW2_PROCESS_FAILED_REASON_PROFILE_DELETED.0, 6);
    }
}
