// SPDX-License-Identifier: GPL-3.0-or-later
//! Handles the messages of the pages: answers those for the shell and passes on those for core. Runs on the main thread.
use crate::hop::{Target, target};
use crate::log;
use crate::views::{self, with_view};
use crate::{PAGE, SHELL};
use serde_json::json;
use tauri::http::StatusCode;
use utai_ipc::{Envelope, Event, Id, RpcError, envelope, malformed, peer_gone};
use utai_protocol::methods::{ShellOpenWindowMethod, ShellQpcSyncMethod};
use utai_protocol::types::{ErrorObject, QpcSync};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::core::HSTRING;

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

/// Takes a batch of messages from a page; called in the engine's request handler.
pub fn receive(label: &str, page: &str, batch: &str, body: &[u8]) -> StatusCode {
    let now = qpc().qpc;
    let received = match with_view(label, |view| view.pages.receive(page, batch, body, now)) {
        None => return StatusCode::SERVICE_UNAVAILABLE,
        Some(Err(status)) => return status,
        Some(Ok(None)) => return StatusCode::NO_CONTENT,
        Some(Ok(Some(received))) => received,
    };
    if let Some(old) = &received.replaced {
        let stats = old.stats();
        log::event("page.replaced", json!({"view": label, "stats": stats}));
    }
    if received.missing > 0 {
        let count = received.missing;
        log::event("page.batchesLost", json!({"view": label, "count": count}));
    }
    for event in received.events {
        match event {
            Event::Message(message) => handle(label, page, message),
            Event::Reply(reply) => answer(label, page, &reply),
            Event::ProtocolError(error) => dropped(label, &error),
            Event::UnknownNotification { method, first } => {
                if first {
                    dropped(
                        label,
                        &malformed(PAGE, format!("unknown notification {method}")),
                    );
                }
            }
            Event::Clock(_) => dropped(label, &malformed(PAGE, "a clock record from a page")),
        }
    }
    StatusCode::NO_CONTENT
}
fn dropped(label: &str, error: &ErrorObject) {
    log::event(
        "page.messageDropped",
        json!({"view": label, "error": error}),
    );
}

fn handle(label: &str, page: &str, message: Envelope) {
    let (id, method) = match &message {
        Envelope::Request { id, method, .. } => (Some(id.clone()), method.clone()),
        Envelope::Notification { method, .. } => (None, method.clone()),
        // The shell sends no requests to a page, so the endpoint reports these as unsolicited.
        Envelope::Response { .. } | Envelope::Error { .. } => return,
    };
    let refused = match (target(&method), id) {
        (Target::Shell, Some(id)) => return serve(label, page, id, &message),
        (Target::Core, id) => to_core(id),
        (Target::Shell | Target::Refused, id) => id
            .map(|id| envelope::unknown_request(id, &method, SHELL))
            .ok_or_else(|| {
                malformed(
                    PAGE,
                    format!("{method} is not a notification for the shell"),
                )
            }),
    };
    match refused {
        Ok(reply) => answer(label, page, &reply),
        Err(error) => dropped(label, &error),
    }
}

/// Until the pipe to core exists, every message to it fails the way it does when core is gone.
fn to_core(id: Option<Id>) -> Result<Envelope, ErrorObject> {
    let error = peer_gone("core", "there is no connection to core");
    id.map(|id| failure(id, error.clone())).ok_or(error)
}
fn failure(id: Id, error: ErrorObject) -> Envelope {
    Envelope::Error {
        id: Some(id),
        error: RpcError::application(error),
    }
}

fn serve(label: &str, page: &str, id: Id, message: &Envelope) {
    if let Ok(params) = envelope::typed_params::<ShellOpenWindowMethod>(message, PAGE) {
        let (label, page) = (label.to_string(), page.to_string());
        views::later(move || {
            let result = views::open_new(params.kind, &params.params)
                .and_then(|o| envelope::response::<ShellOpenWindowMethod>(id.clone(), &o, SHELL));
            answer(&label, &page, &result.unwrap_or_else(|e| failure(id, e)));
        });
        return;
    }
    let result = envelope::response::<ShellQpcSyncMethod>(id.clone(), &qpc(), SHELL);
    answer(label, page, &result.unwrap_or_else(|e| failure(id, e)));
}

/// Sends a message to a page, unless another page has taken its place.
fn answer(label: &str, page: &str, message: &Envelope) {
    let encoded = with_view(label, |view| {
        let current = view.pages.current.as_mut().filter(|p| p.id == page)?;
        Some((view.webview.clone(), current.encode_reply(message)))
    });
    let Some((webview, (text, error))) = encoded.flatten() else {
        return;
    };
    if let Some(error) = error {
        dropped(label, &error);
    }
    if let Some(text) = text {
        // SAFETY: a live webview of this thread and a null-terminated string; the call only queues the message.
        if let Err(error) = unsafe { webview.PostWebMessageAsString(&HSTRING::from(text)) } {
            let error = error.to_string();
            log::event("page.notReached", json!({"view": label, "error": error}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_to_core_fails_as_if_core_were_gone() {
        let Ok(Envelope::Error { id, error }) = to_core(Some(Id::Number(3))) else {
            panic!("a request gets an error");
        };
        assert_eq!(id, Some(Id::Number(3)));
        assert_eq!(error.data.code, "IPC_PEER_GONE");
        assert_eq!(error.data.params["component"], "core");
        assert_eq!(to_core(None).unwrap_err().code, "IPC_PEER_GONE");
    }
}
