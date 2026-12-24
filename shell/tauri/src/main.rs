// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell's main process with Tauri and the bundled WebView2 runtime (ADR-0015). The guardian starts it, with the
//! environment described in docs/dev/shell.md. It owns the windows and passes messages on; it keeps no document state.
#![windows_subsystem = "windows"]
#![deny(clippy::undocumented_unsafe_blocks)]
#[cfg(all(feature = "unmuted-control", not(debug_assertions)))]
compile_error!("unmuted-control can be heard and must never be built for release.");
mod clock;
mod core_relay;
mod crash;
mod engine;
mod front;
mod guardian;
mod hop;
mod link;
mod log;
mod pages;
mod pins;
mod place;
mod policies;
mod relay;
mod retry;
mod start;
mod steps;
mod views;
mod wire;

use pins::Refusal;
use serde_json::{Value, json};
use std::path::PathBuf;
use tauri::RunEvent;
use tauri::http::{Method, StatusCode};
use utai_crash::StartReport;
use utai_protocol::methods::{SHELL_REFUSED, ShellRefusedMethod};
use utai_protocol::types::{ErrorObject, ErrorParams};
use views::Folders;

/// What this process and a page are called in protocol errors.
const SHELL: &str = "shell";
const PAGE: &str = "ui";

// Cargo.toml says what the other way of building does.
const _: () = assert!(!tauri::is_dev());

/// An error with a code of the error table.
fn coded(code: &str, detail: impl Into<String>) -> ErrorObject {
    ErrorObject {
        code: code.into(),
        params: Default::default(),
        english_detail: detail.into(),
    }
}

impl Refusal {
    /// What the log says about it. `step` is the one of the start that is open.
    fn line(&self, step: Option<&str>) -> (&'static str, Value) {
        let mut fields =
            json!({"error": self.error, "exitCode": format!("{:#010X}", self.exit_code)});
        if self.exit_code != 1 {
            return (SHELL_REFUSED, fields);
        }
        if let Some(step) = step {
            fields["step"] = json!(step);
        }
        ("shell.failed", fields)
    }
    fn exit(&self) -> ! {
        self.last_words();
        std::process::exit(self.exit_code)
    }
    /// All that comes before the end of the process: the line of the log, the word to the guardian and the end of both
    /// links.
    fn last_words(&self) {
        let (name, fields) = self.line(start::open_step());
        log::event(name, fields);
        if name == SHELL_REFUSED {
            let error = self.error.clone();
            guardian::tell::<ShellRefusedMethod>(&ErrorParams { error });
        }
        relay::end_link();
        guardian::end_link();
    }
}

fn main() {
    // First, so that a crash from here on leaves a dump.
    let capture = utai_crash::start(utai_crash::Start::from_environment());
    if let Err(refusal) = run(&capture) {
        refusal.exit();
    }
}

/// `capture` is what the start of crash capture did.
fn run(capture: &StartReport) -> Result<(), Refusal> {
    let var = |name: &str| std::env::var(name).ok();
    log::open(var);
    crash::report_panics();
    let program = std::env::current_exe().map_err(|e| {
        Refusal::window(format!(
            "the program folder is unknown: {}",
            log::english(&e)
        ))
    })?;
    let folder = program.parent().map(PathBuf::from).unwrap_or_default();
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    let runtime = folder.join("webview2");
    let ui = folder.join("ui");

    // First, so that the values are in the log whatever is refused after that (ADR-0015 item 8).
    let policies = policies::report(&name);
    crash::log_start(capture);
    // Before anything that can be refused, so that the guardian hears of it.
    guardian::connect(var)?;
    pins::check_runtime(&runtime)?;
    pins::check_environment(std::env::vars_os(), &runtime)?;
    let app_root = std::env::var_os("UTAI_APP_ROOT")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .ok_or_else(|| Refusal::pin("environment", "UTAI_APP_ROOT is not set"))?;
    if !ui.join("index.html").is_file() {
        return Err(Refusal::window("the pages of the UI are missing"));
    }
    let folders = Folders {
        user_data: pins::user_data_folder(&app_root),
        runtime: runtime.clone(),
    };
    engine::set_variables(&folders.user_data);
    // Without a run id the shell still shows its windows; requests for core are answered at once (docs/dev/shell.md).
    relay::init(relay::config(var), var("UTAI_DIAG").as_deref() == Some("1"));

    let mut context = tauri::generate_context!();
    // Not in tauri.conf.json, because the build would then copy the whole runtime into the source tree's build output.
    context.config_mut().bundle.windows.webview_install_mode =
        tauri::utils::config::WebviewInstallMode::FixedRuntime {
            path: "webview2".into(),
        };
    let app = tauri::Builder::<tauri::Wry>::new()
        .register_uri_scheme_protocol(pages::SCHEME, move |context, request| {
            let path = request.uri().path();
            if path != hop::PATH {
                return match *request.method() {
                    Method::GET => pages::serve(&ui, path),
                    _ => pages::empty(StatusCode::METHOD_NOT_ALLOWED),
                };
            }
            let header = |name| request.headers().get(name).and_then(|v| v.to_str().ok());
            let status = match (
                request.method(),
                header(hop::PAGE_HEADER),
                header(hop::BATCH_HEADER),
            ) {
                (&Method::POST, Some(page), Some(batch)) => {
                    relay::receive(context.webview_label(), page, batch, request.body())
                }
                _ => StatusCode::BAD_REQUEST,
            };
            pages::empty(status)
        })
        .setup(move |app| {
            if let Err(refusal) = views::start(app.handle(), folders, policies) {
                refusal.exit();
            }
            Ok(())
        })
        .build(context)
        .map_err(|e| Refusal::window(format!("Tauri: {}", log::english(&e))))?;
    app.run(|_, event| {
        // The last event, also when the user logs off. The process ends right after it.
        if matches!(event, RunEvent::Exit) {
            guardian::say_goodbye();
        }
    });
    Ok(())
}

// At the end, because the test of the events in `log.rs` reads each file up to its first `cfg(test)`.
#[cfg(test)]
#[path = "../../../crates/utai-crash/tests/support/mod.rs"]
mod support;
