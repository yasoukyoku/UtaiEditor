// SPDX-License-Identifier: GPL-3.0-or-later
//! The engine's settings and events for one window.
use crate::views::{self, with_view, within_budget};
use crate::{clock, coded, guardian, log, pages, pins::Refusal, relay};
use serde_json::json;
use std::time::Instant;
use tauri::Url;
use utai_protocol::methods::{
    SHELL_RENDERER_GONE, SHELL_UI_AUDIO_EMITTED, ShellRendererGoneMethod,
};
use utai_protocol::types::{RendererAction, RendererGone, UiAudioEmitted};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{BOOL, HSTRING, Interface, PWSTR, Result};

pub fn connect(label: &str, webview: &ICoreWebView2) -> Result<()> {
    // SAFETY: all calls are on the main thread with a live webview.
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
    }
    keep_on_our_page(label, webview)?;
    watch_loads(label, webview)?;
    guard_audio(label, webview)?;
    let (of_failure, of_close) = (label.to_string(), label.to_string());
    let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| match args {
        Some(args) => process_failed(&of_failure, &args),
        None => Ok(()),
    }));
    let closing = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
        let label = of_close.clone();
        views::later(move || views::close(&label));
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: a live webview of this thread; the handlers own what they use.
    unsafe {
        webview.add_ProcessFailed(&failed, &mut token)?;
        webview.add_WindowCloseRequested(&closing, &mut token)
    }
}

/// Lets the window show the UI's page only. This is not Tauri's on_navigation, which lets every address pass that its
/// parser refuses, although the engine may accept it. A document that may be shown ends the window's page at once.
fn keep_on_our_page(label: &str, webview: &ICoreWebView2) -> Result<()> {
    let label = label.to_string();
    let navigation = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut address = PWSTR::null();
        // SAFETY: the live arguments of the event and a valid out pointer; take_pwstr frees the string.
        let address = unsafe {
            args.Uri(&mut address)?;
            take_pwstr(address)
        };
        if Url::parse(&address).is_ok_and(|url| pages::may_show(&url)) {
            // The page ends when the navigation starts, not when it commits: from here on an answer for it might reach
            // the next document. The UI's pages always commit (they are documents, never a 204 or a download), so a
            // navigation that starts here does not leave the old page alive without its answers.
            relay::retire(&label, "navigation");
        } else {
            // SAFETY: the live arguments of the event.
            unsafe { args.SetCancel(true)? };
            log::event("window.navigationBlocked", json!({"url": address}));
        }
        Ok(())
    }));
    let capture = ScreenCaptureStartingEventHandler::create(Box::new(|_, args| {
        log::event("window.permissionDenied", json!({"kind": "ScreenCapture"}));
        match args {
            // SAFETY: the live arguments of the event.
            Some(args) => unsafe { args.SetCancel(true) },
            None => Ok(()),
        }
    }));
    let mut token = 0;
    // SAFETY: a live webview of this thread; the handlers own nothing.
    unsafe {
        webview.add_NavigationStarting(&navigation, &mut token)?;
        webview
            .cast::<ICoreWebView2_27>()?
            .add_ScreenCaptureStarting(&capture, &mut token)
    }
}

/// Hears how each load of the window ended. This is not Tauri's on_page_load, for which a load that failed has finished too.
fn watch_loads(label: &str, webview: &ICoreWebView2) -> Result<()> {
    let label = label.to_string();
    let completed = NavigationCompletedEventHandler::create(Box::new(move |view, args| {
        let (Some(view), Some(args)) = (view, args) else {
            return Ok(());
        };
        let mut address = PWSTR::null();
        let (mut is_success, mut status, mut http) = Default::default();
        // SAFETY: the live webview and arguments of the event and valid out pointers; take_pwstr frees the string.
        let address = unsafe {
            args.IsSuccess(&mut is_success)?;
            args.WebErrorStatus(&mut status)?;
            args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?
                .HttpStatusCode(&mut http)?;
            view.Source(&mut address)?;
            take_pwstr(address)
        };
        if let Some(result) = load_result(&address, is_success.as_bool(), status, http) {
            views::page_loaded(&label, result);
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: a live webview of this thread; the handler owns its label.
    unsafe { webview.add_NavigationCompleted(&completed, &mut token) }
}
/// Whether the page of a window has loaded, or why it has not. The empty page that a window starts with is none of ours,
/// and a load that was cancelled, because another took its place or because its address was refused, says nothing.
fn load_result(
    address: &str,
    is_success: bool,
    status: COREWEBVIEW2_WEB_ERROR_STATUS,
    http: i32,
) -> Option<std::result::Result<(), String>> {
    if address.starts_with("about:") || status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
        return None;
    }
    let failure = || format!("HTTP status {http}, WebView2 error status {}", status.0);
    Some(if is_success { Ok(()) } else { Err(failure()) })
}

/// ADR-0015 item 12: every window is muted, and a page that plays sound anyway is an error.
fn guard_audio(label: &str, webview: &ICoreWebView2) -> Result<()> {
    let label = label.to_string();
    let changed = IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |view, _| {
        let mut playing = BOOL(0);
        if let Some(view) = view {
            // SAFETY: the live webview of the event and a valid out pointer.
            unsafe {
                view.cast::<ICoreWebView2_8>()?
                    .IsDocumentPlayingAudio(&mut playing)?;
            }
        }
        if playing.as_bool() {
            let report = UiAudioEmitted {
                window_id: with_view(&label, |view| view.spec.id()).unwrap_or_default(),
                error: coded("UI_AUDIO_EMITTED", "a page of the UI plays audio"),
            };
            log::event(SHELL_UI_AUDIO_EMITTED, json!(report));
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: a live webview of this thread; the handler owns its label.
    unsafe {
        let audio: ICoreWebView2_8 = webview.cast()?;
        audio.SetIsMuted(!cfg!(feature = "unmuted-control"))?;
        audio.add_IsDocumentPlayingAudioChanged(&changed, &mut token)
    }
}

/// What the engine says about the mute that `guard_audio` has set.
pub fn is_muted(webview: &ICoreWebView2) -> Result<bool> {
    let mut muted = BOOL(0);
    // SAFETY: a live webview of this thread and a valid out pointer.
    unsafe { webview.cast::<ICoreWebView2_8>()?.IsMuted(&mut muted)? };
    Ok(muted.as_bool())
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
fn name(names: &[&str], value: i32) -> String {
    let known = usize::try_from(value).ok().and_then(|at| names.get(at));
    known.map_or_else(|| value.to_string(), |name| name.to_string())
}

/// A lost renderer gets its page again and a lost browser process new windows, unless they keep failing. The engine
/// restarts its helper processes itself.
fn process_failed(label: &str, args: &ICoreWebView2ProcessFailedEventArgs) -> Result<()> {
    let (mut kind, mut reason, mut exit_code) = Default::default();
    // SAFETY: a plain property read on the live event arguments.
    unsafe { args.ProcessFailedKind(&mut kind)? };
    let browser = kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
    if browser {
        // Before anything that may take long: nobody says how long the memory of a lost engine stays valid.
        clock::engine_lost(label);
    }
    // SAFETY: as above.
    unsafe {
        let args: ICoreWebView2ProcessFailedEventArgs2 = args.cast()?;
        args.Reason(&mut reason)?;
        args.ExitCode(&mut exit_code)?;
    }
    let found = with_view(label, |view| {
        let reload = kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
            && within_budget(&mut view.failures, Instant::now());
        let page = reload.then(|| (view.webview.clone(), view.spec.address()));
        (view.spec.id(), page)
    });
    // A window of a former engine, which has been made again already.
    let Some((window_id, page)) = found else {
        return Ok(());
    };
    if browser || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
        relay::retire(label, "rendererGone");
    }
    let recreated = browser && views::browser_lost();
    let report = RendererGone {
        window_id,
        kind: name(&FAILED_KINDS, kind.0),
        reason: Some(name(&FAILED_REASONS, reason.0)),
        pid: None,
        exit_code: Some(format!("{exit_code:#010X}")),
        action: match (&page, recreated) {
            (Some(_), _) => RendererAction::Reload,
            (None, true) => RendererAction::Recreate,
            (None, false) => RendererAction::None,
        },
        service_name: None,
        name: None,
    };
    log::event(SHELL_RENDERER_GONE, json!(report));
    guardian::tell::<ShellRendererGoneMethod>(&report);
    if browser && !recreated {
        Refusal::window("the browser process ended").exit();
    }
    if let Some((webview, address)) = page {
        // Not Reload, which would repeat the empty first page if the renderer ended before ours was there.
        // SAFETY: a live webview of this thread and a null-terminated string; the call returns at once.
        unsafe { webview.Navigate(&HSTRING::from(address.as_str()))? };
    } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
        match without_page(label) {
            Without::Closed => {
                let label = label.to_string();
                views::later(move || views::close(&label));
            }
            Without::ShellEnds => {
                Refusal::window("the renderer of the main window ended again and again").exit()
            }
        }
    }
    Ok(())
}

/// What becomes of a window whose renderer keeps failing. None stays without a page (ADR-0015 item 6a).
#[derive(Debug, PartialEq, Eq)]
enum Without {
    Closed,
    /// The guardian then starts it anew.
    ShellEnds,
}
fn without_page(label: &str) -> Without {
    match views::is_main(label) {
        true => Without::ShellEnds,
        false => Without::Closed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_page_of_ours_that_the_engine_shows_has_loaded() {
        let page = pages::address(&[]);
        let page = page.as_str();
        let (unknown, aborted, cancelled) = (
            COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN,
            COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
            COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
        );
        assert_eq!(load_result(page, true, unknown, 200), Some(Ok(())));
        // What the engine reported for a file that could not be read, and for a page that stopped its own load.
        for (status, http, reason) in [
            (unknown, 404, "HTTP status 404, WebView2 error status 0"),
            (aborted, 200, "HTTP status 200, WebView2 error status 9"),
        ] {
            let result = load_result(page, false, status, http);
            assert_eq!(result, Some(Err(reason.into())));
        }
        assert_eq!(load_result(page, false, cancelled, 0), None);
        assert_eq!(load_result("about:blank", true, unknown, 0), None);
        assert_eq!(load_result("about:blank", false, aborted, 0), None);
    }

    #[test]
    fn no_window_stays_without_a_page() {
        assert_eq!(without_page("main:1"), Without::ShellEnds);
        assert_eq!(without_page("main:3"), Without::ShellEnds);
        assert_eq!(without_page("w2:1"), Without::Closed);
    }

    #[test]
    fn every_failure_has_the_name_of_its_constant() {
        for (constant, expected) in [
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
                "browserProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
                "renderProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE,
                "renderProcessUnresponsive",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED,
                "frameRenderProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_UTILITY_PROCESS_EXITED,
                "utilityProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_SANDBOX_HELPER_PROCESS_EXITED,
                "sandboxHelperProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED,
                "gpuProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_PLUGIN_PROCESS_EXITED,
                "ppapiPluginProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_PPAPI_BROKER_PROCESS_EXITED,
                "ppapiBrokerProcessExited",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED,
                "unknownProcessExited",
            ),
        ] {
            assert_eq!(name(&FAILED_KINDS, constant.0), expected);
        }
        for (constant, expected) in [
            (COREWEBVIEW2_PROCESS_FAILED_REASON_UNEXPECTED, "unexpected"),
            (
                COREWEBVIEW2_PROCESS_FAILED_REASON_UNRESPONSIVE,
                "unresponsive",
            ),
            (COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED, "terminated"),
            (COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED, "crashed"),
            (
                COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED,
                "launchFailed",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY,
                "outOfMemory",
            ),
            (
                COREWEBVIEW2_PROCESS_FAILED_REASON_PROFILE_DELETED,
                "profileDeleted",
            ),
        ] {
            assert_eq!(name(&FAILED_REASONS, constant.0), expected);
        }
        assert_eq!(name(&FAILED_REASONS, 7), "normalExit");
        assert_eq!(name(&FAILED_REASONS, 8), "8");
        assert_eq!(name(&FAILED_KINDS, -1), "-1");
    }
}
