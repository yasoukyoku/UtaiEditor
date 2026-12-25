// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages of one window's page (docs/dev/protocol.md). The page posts numbered batches of JSON-RPC messages, one
//! per line, and repeats a batch under the same number when it did not see the answer (ui/src/bridge/webView2Port.ts).
use crate::{PAGE, SHELL};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::http::StatusCode;
use utai_ipc::{Endpoint, Envelope, Event, Frame, Id, SendError, SendWait, Sender, malformed};
use utai_protocol::constants::MAX_MESSAGE_BYTES;
use utai_protocol::methods::*;
use utai_protocol::types::{ErrorObject, SessionStatsResult};

pub const PATH: &str = "/.rpc";
pub const PAGE_HEADER: &str = "x-utai-page";
pub const BATCH_HEADER: &str = "x-utai-batch";
/// The page stops filling a batch at the message limit in UTF-16 units, which is at most three bytes each.
const MAX_BATCH_BYTES: usize = 3 * MAX_MESSAGE_BYTES as usize + 4096;
const REMEMBERED_PAGES: usize = 8;

/// Lists the messages of a page that the shell passes on to core, with the generated type of each: the list of names
/// and the typed send come from the same entries, so that they cannot differ.
macro_rules! to_core {
    ($($(#[$attr:meta])* $method:ty,)*) => {
        const TO_CORE: &[&str] = &[$($(#[$attr])* <$method as Method>::NAME,)*];
        /// Sends a page's message for core as the generated type of its method; `id` is core's id for a request.
        pub fn send_to_core(
            sender: &Sender,
            id: Option<Id>,
            method: &str,
            params: &Value,
            wait: SendWait,
        ) -> Result<(), SendError> {
            $(
                $(#[$attr])*
                if method == <$method as Method>::NAME {
                    return send_typed::<$method>(sender, id, params, wait);
                }
            )*
            Err(SendError::Error(malformed(SHELL, format!("{method} is not passed on to core"))))
        }
    };
}
// Requests and notifications of a page that the shell passes on to core. Everything else is refused: a page has no
// business with the messages between the processes. The one exception is session.stats, which the endpoint of the page
// answers itself with the counters of that page.
to_core! {
    TaskCancelMethod,
    TaskListMethod,
    DocGetSnapshotMethod,
    DocGetRangeMethod,
    DocApplyMethod,
    DocRecoverMethod,
    #[cfg(feature = "diag")]
    DocNewTestProjectMethod,
    SettingsGetMethod,
    SettingsSetMethod,
    LogSourcesMethod,
    LogReadMethod,
    ExportStartMethod,
    EngineStartAgainMethod,
    HwSubscribeMethod,
    HwUnsubscribeMethod,
    // Routed to audio; the shell sends them to core until a direct connection is decided (ADR-0003, open
    // questions). Core relays only transport.command for now and answers or ignores the rest (docs/dev/core.md).
    TransportCommandMethod,
    AuditionStartMethod,
    AuditionStopMethod,
    PreviewStartMethod,
    PreviewStopMethod,
    DeviceListMethod,
    DeviceSelectMethod,
    EngineCountersMethod,
}
fn send_typed<M: Method>(
    sender: &Sender,
    id: Option<Id>,
    params: &Value,
    wait: SendWait,
) -> Result<(), SendError> {
    let typed: M::Params = serde_json::from_value(params.clone())
        .map_err(|e| SendError::Error(malformed(PAGE, format!("{}: {e}", M::NAME))))?;
    match id {
        Some(id) if !M::NOTIFICATION => sender.send_request::<M>(id, &typed, wait),
        None if M::NOTIFICATION => sender.send_notification::<M>(&typed, wait),
        _ => Err(SendError::Error(malformed(
            PAGE,
            format!("{} is sent as the wrong kind of message", M::NAME),
        ))),
    }
}

/// Notifications of core that the shell gives to the current page of every window: those whose route ends at the UI,
/// and task.updated, whose route is not written as one.
pub const FROM_CORE: &[&str] = &[
    DOC_CHANGED,
    SETTINGS_CHANGED,
    ENGINE_STATUS,
    RENDER_PHRASE_STATE,
    PRODUCT_READY,
    TRANSPORT_STATE_CHANGED,
    ENGINE_GLITCHES,
    ENGINE_GLITCH_EVENTS,
    DEVICE_CHANGED,
    PEAKS_READY,
    GPU_FALLBACK,
    HW_USAGE,
    TASK_UPDATED,
];
/// What the next page gets at its start (`Relay::at_start`), so that a window without a page misses nothing of it.
const AT_START: [&str; 3] = [SHELL_CORE_LINK, ENGINE_STATUS, TRANSPORT_STATE_CHANGED];

/// Whether the diagnostic methods are served: they need the `diag` feature and UTAI_DIAG=1 (docs/dev/protocol.md).
static DIAG: AtomicBool = AtomicBool::new(false);
pub fn enable_diagnostics(enabled: bool) {
    DIAG.store(cfg!(feature = "diag") && enabled, Ordering::Relaxed);
}
pub fn diagnostics() -> bool {
    DIAG.load(Ordering::Relaxed)
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Target {
    Shell,
    Core,
    Refused,
}
pub fn target(method: &str) -> Target {
    route(method, diagnostics())
}
fn route(method: &str, diag: bool) -> Target {
    match method {
        SHELL_QPC_SYNC | SHELL_OPEN_WINDOW => Target::Shell,
        DIAG_CLOCK_MAPPING | DIAG_CLOCK_CHANNEL if diag => Target::Shell,
        DOC_NEW_TEST_PROJECT if !diag => Target::Refused,
        m if TO_CORE.contains(&m) => Target::Core,
        _ => Target::Refused,
    }
}

/// One page load: its messages are counted and its requests answered on their own.
pub struct Page {
    pub id: String,
    last_batch: u64,
    endpoint: Endpoint,
}
impl Page {
    fn new(id: &str, now_qpc: i64) -> Self {
        Self {
            id: id.into(),
            last_batch: 0,
            endpoint: Endpoint::new(MAX_MESSAGE_BYTES as usize, now_qpc, SHELL, Some(PAGE)),
        }
    }
    /// The text of a message to this page, with the rule a Connection applies to its automatic replies: an answer
    /// that is too large is replaced by a -32603 error response carrying the size error, and a request whose answer
    /// cannot be sent at all is released, so that a page cannot make the endpoint keep it. Returns the text to post,
    /// if any, and the error the message met.
    pub fn encode_reply(&mut self, message: &Envelope) -> (Option<String>, Option<ErrorObject>) {
        let (framed, error) = self.endpoint.send_reply_or_replace(message);
        match framed.map(body_text) {
            Some(Ok(text)) => (Some(text), error),
            Some(Err(failure)) => (None, Some(error.unwrap_or(failure))),
            None => (None, error),
        }
    }
    pub fn stats(&self) -> SessionStatsResult {
        self.endpoint.stats.result()
    }
}

/// The JSON body of a frame, which is what a page receives.
fn body_text(framed: Vec<u8>) -> Result<String, ErrorObject> {
    let start = framed.windows(4).position(|w| w == b"\r\n\r\n");
    let body = framed[start.map_or(0, |at| at + 4)..].to_vec();
    String::from_utf8(body).map_err(|e| utai_ipc::malformed(SHELL, e.to_string()))
}

/// What a batch led to.
pub struct Received {
    pub events: Vec<Event>,
    /// Whether this batch made its page the current one.
    pub is_new: bool,
    /// The page that this batch has replaced; its open requests are gone with it.
    pub replaced: Option<Page>,
    /// Batches that the page gave up on before this one.
    pub missing: u64,
    /// Notifications that the window got while it had no page, counted when this batch made a page current.
    pub missed: u64,
}

/// The pages of one window: the one that is loaded, and the names of those before it.
#[derive(Default)]
pub struct Pages {
    pub current: Option<Page>,
    former: VecDeque<String>,
    /// Notifications for this window since its last page was retired.
    pub missed: u64,
}
impl Pages {
    /// Ends the current page when the window shows another document or loses its renderer: answers for it are dropped
    /// from now on, instead of reaching the next page, and a late batch of it is turned away.
    pub fn retire(&mut self) -> Option<Page> {
        let old = self.current.take()?;
        self.remember(old.id.clone());
        Some(old)
    }
    /// The page that may still get answers: the current one, if it is the one named.
    pub fn page(&mut self, id: &str) -> Option<&mut Page> {
        self.current.as_mut().filter(|page| page.id == id)
    }
    fn remember(&mut self, page: String) {
        self.former.push_back(page);
        if self.former.len() > REMEMBERED_PAGES {
            self.former.pop_front();
        }
    }
    /// The text of a notification for the current page, if there is one; without one, it is counted as missed. A
    /// notification too large for the page is replaced by session.protocolError with the size error.
    pub fn deliver(&mut self, message: &Envelope) -> (Option<String>, Option<ErrorObject>) {
        let Some(page) = self.current.as_mut() else {
            let kept = matches!(message, Envelope::Notification { method, .. } if AT_START.contains(&method.as_str()));
            self.missed += u64::from(!kept);
            return (None, None);
        };
        let (text, error) = page.encode_reply(message);
        match (&text, &error) {
            (None, Some(error)) => {
                let notice = Envelope::Notification {
                    method: SESSION_PROTOCOL_ERROR.into(),
                    params: json!({"error": error}),
                };
                (page.encode_reply(&notice).0, Some(error.clone()))
            }
            _ => (text, error),
        }
    }
    /// Handles a batch once. `None` means that it was handled before; the status is what the page gets for a batch that
    /// it must not send again.
    pub fn receive(
        &mut self,
        page: &str,
        batch: &str,
        body: &[u8],
        now_qpc: i64,
    ) -> Result<Option<Received>, StatusCode> {
        let number: u64 = batch.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
        if page.is_empty() || page.len() > 64 || number == 0 {
            return Err(StatusCode::BAD_REQUEST);
        }
        if body.len() > MAX_BATCH_BYTES {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if self.former.iter().any(|former| former == page) {
            return Err(StatusCode::GONE);
        }
        let (mut replaced, mut missed) = (None, 0);
        let is_new = self.current.as_ref().is_none_or(|p| p.id != page);
        if is_new {
            replaced = self.current.replace(Page::new(page, now_qpc));
            if let Some(old) = &replaced {
                self.remember(old.id.clone());
            }
            missed = std::mem::take(&mut self.missed);
        }
        let current = self.current.as_mut().expect("set above");
        if number <= current.last_batch {
            return Ok(None);
        }
        let missing = number - current.last_batch - 1;
        current.last_batch = number;
        let events = body
            .split(|&b| b == b'\n')
            .flat_map(|line| current.endpoint.feed(&Frame::Json(line.to_vec()).encode()))
            .collect();
        Ok(Some(Received {
            events,
            is_new,
            replaced,
            missing,
            missed,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn request(id: u64, method: &str, params: Value) -> String {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
    }
    fn requests(received: &Received) -> Vec<String> {
        received
            .events
            .iter()
            .map(|event| match event {
                Event::Message(Envelope::Request { method, id, .. }) => format!("{method} {id:?}"),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn every_method_of_the_ui_has_a_target_and_no_other_is_passed_on() {
        let schema: Value =
            serde_json::from_str(include_str!("../../../protocol/schema/protocol.json")).unwrap();
        let mut counts = [0; 3];
        for method in schema["methods"].as_array().unwrap() {
            let (name, path) = (
                method["name"].as_str().unwrap(),
                method["route"].as_str().unwrap(),
            );
            let diagnostic = method["diagnostic"].as_bool().unwrap();
            let (from, to) = path.split_once("->").unwrap_or((path, path));
            // The shell and core may speak to audio for a page; core and the shell own these messages.
            let own = [
                ENGINE_LOAD_PROJECT,
                CLOCK_DESCRIBE,
                AUDITION_KEEP_ALIVE,
                TRANSPORT_STOP_ALL,
            ];
            let diag = cfg!(feature = "diag");
            let expected = match (from, to) {
                ("ui", _) if diagnostic && !diag => Target::Refused,
                ("ui", "shell") => Target::Shell,
                ("ui", _) => Target::Core,
                (from, "audio") if from.contains("shell") && !own.contains(&name) => Target::Core,
                _ if [TASK_CANCEL, TASK_LIST].contains(&name) => Target::Core,
                _ => Target::Refused,
            };
            assert_eq!(route(name, diag), expected, "{name} ({path})");
            // Without UTAI_DIAG=1 a diagnostic method is refused also in a diagnostic build.
            if diagnostic {
                assert_eq!(route(name, false), Target::Refused, "{name}");
            }
            counts[expected as usize] += 1;
        }
        assert!(counts.iter().all(|&n| n > 1), "{counts:?}");
        assert_eq!(target("shell.unknown"), Target::Refused);
    }

    #[test]
    fn every_notification_of_core_for_the_ui_reaches_the_pages_and_no_other() {
        let schema: Value =
            serde_json::from_str(include_str!("../../../protocol/schema/protocol.json")).unwrap();
        let mut expected = vec![TASK_UPDATED];
        for method in schema["methods"].as_array().unwrap() {
            let route = method["route"].as_str().unwrap();
            let (from, to) = route.split_once("->").unwrap_or_default();
            // The shell makes its own.
            let passed = from != SHELL && to.split(',').any(|to| to == "ui");
            if method["notification"] == true && passed {
                expected.push(method["name"].as_str().unwrap());
            }
        }
        expected.sort_unstable();
        let mut listed = FROM_CORE.to_vec();
        listed.sort_unstable();
        assert_eq!(listed, expected);
    }

    #[test]
    fn a_retired_page_gets_nothing_and_its_late_batches_are_turned_away() {
        let mut pages = Pages::default();
        let text = request(1, TASK_LIST, json!({}));
        pages.receive("p1", "1", text.as_bytes(), 0).unwrap();
        let notice = Envelope::Notification {
            method: DOC_CHANGED.into(),
            params: json!({"revision": 7}),
        };
        let delivered = |pages: &mut Pages| {
            let (text, error) = pages.deliver(&notice);
            assert_eq!(error, None);
            let sent: Value = serde_json::from_str(&text.unwrap()).unwrap();
            assert_eq!(sent["method"], DOC_CHANGED);
            assert_eq!(sent["params"]["revision"], 7);
        };
        delivered(&mut pages);
        assert_eq!(pages.retire().unwrap().id, "p1");
        assert!(pages.retire().is_none());
        assert_eq!(pages.deliver(&notice), (None, None));
        assert_eq!(pages.deliver(&notice), (None, None));
        // The next page gets these at its start.
        let state = |method: &str| Envelope::Notification {
            method: method.into(),
            params: json!({"state": "away"}),
        };
        for method in AT_START {
            assert_eq!(pages.deliver(&state(method)), (None, None));
        }
        assert_eq!(
            pages.receive("p1", "2", text.as_bytes(), 0).err(),
            Some(StatusCode::GONE)
        );
        let received = pages
            .receive("p2", "1", text.as_bytes(), 0)
            .unwrap()
            .unwrap();
        assert_eq!((received.missed, pages.missed), (2, 0));
        assert!(received.is_new && received.replaced.is_none());
        let (sent, _) = pages.deliver(&state(SHELL_CORE_LINK));
        assert!(sent.unwrap().contains(r#"{"state":"away"}"#));
        let received = pages.receive("p2", "2", b"", 0).unwrap().unwrap();
        assert!(!received.is_new);
        delivered(&mut pages);
    }

    #[test]
    fn only_the_current_page_may_get_answers() {
        let mut pages = Pages::default();
        let text = request(1, TASK_LIST, json!({}));
        assert!(pages.page("p1").is_none());
        pages.receive("p1", "1", text.as_bytes(), 0).unwrap();
        assert!(pages.page("p1").is_some());
        assert!(pages.page("p2").is_none());
        pages.retire();
        assert!(pages.page("p1").is_none());
        pages.receive("p2", "1", text.as_bytes(), 0).unwrap();
        // A page that takes the window's place without a retirement ends the one before it too.
        pages.receive("p3", "1", text.as_bytes(), 0).unwrap();
        assert!(pages.page("p2").is_none());
        assert!(pages.page("p3").is_some());
    }

    #[test]
    fn a_notification_too_large_for_the_page_becomes_a_protocol_error() {
        let mut pages = Pages::default();
        pages.receive("p", "1", b"", 0).unwrap();
        let notice = Envelope::Notification {
            method: SETTINGS_CHANGED.into(),
            params: json!({"key": "x".repeat(MAX_MESSAGE_BYTES as usize), "value": 1}),
        };
        let (text, error) = pages.deliver(&notice);
        assert_eq!(error.unwrap().code, "IPC_MESSAGE_TOO_LARGE");
        let sent: Value = serde_json::from_str(&text.unwrap()).unwrap();
        assert_eq!(sent["method"], SESSION_PROTOCOL_ERROR);
        assert_eq!(sent["params"]["error"]["code"], "IPC_MESSAGE_TOO_LARGE");
    }

    #[test]
    fn a_batch_is_handled_once_and_in_order() {
        let mut pages = Pages::default();
        let first = [
            request(5, SHELL_QPC_SYNC, json!({})),
            request(6, TASK_LIST, json!({})),
        ]
        .join("\n");
        let received = pages
            .receive("p1", "1", first.as_bytes(), 0)
            .unwrap()
            .unwrap();
        assert_eq!(
            requests(&received),
            ["shell.qpcSync Number(5)", "task.list Number(6)"]
        );
        assert!(
            pages
                .receive("p1", "1", first.as_bytes(), 0)
                .unwrap()
                .is_none()
        );
        let next = request(7, TASK_LIST, json!({}));
        let received = pages
            .receive("p1", "4", next.as_bytes(), 0)
            .unwrap()
            .unwrap();
        assert_eq!((received.events.len(), received.missing), (1, 2));
        // A repeat that arrives late is not handled either.
        assert!(
            pages
                .receive("p1", "2", next.as_bytes(), 0)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_new_page_starts_over_and_the_old_one_is_turned_away() {
        let mut pages = Pages::default();
        let text = request(1, TASK_LIST, json!({}));
        pages.receive("p1", "1", text.as_bytes(), 0).unwrap();
        let received = pages
            .receive("p2", "1", text.as_bytes(), 0)
            .unwrap()
            .unwrap();
        assert_eq!(requests(&received), ["task.list Number(1)"]);
        assert_eq!(received.replaced.unwrap().id, "p1");
        assert_eq!(
            pages.receive("p1", "2", text.as_bytes(), 0).err(),
            Some(StatusCode::GONE)
        );
        assert_eq!(pages.current.as_ref().unwrap().id, "p2");
        for n in 3..40 {
            let page = format!("p{n}");
            pages.receive(&page, "1", text.as_bytes(), 0).unwrap();
        }
        // A handful of former pages is remembered, not all of them: a late request is at most a reload or two old.
        let late = |pages: &mut Pages, page| pages.receive(page, "9", text.as_bytes(), 0).err();
        for page in ["p31", "p35", "p38"] {
            assert_eq!(late(&mut pages, page), Some(StatusCode::GONE), "{page}");
        }
        assert_eq!(pages.former.len(), 8);
    }

    #[test]
    fn every_page_is_new_once_and_so_is_the_first_one_of_a_window() {
        let mut pages = Pages::default();
        let mut new = |page: &str, batch: &str| {
            let received = pages.receive(page, batch, b"", 0).ok().flatten();
            received.map(|received| received.is_new)
        };
        assert_eq!(new("p1", "2"), Some(true));
        assert_eq!(new("p1", "2"), None);
        assert_eq!(new("p1", "3"), Some(false));
        assert_eq!(new("p2", "1"), Some(true));
        assert_eq!(new("p2", "2"), Some(false));
        // A late batch does not bring the former page back.
        assert_eq!(new("p1", "4"), None);
        pages.retire();
        let received = pages.receive("p3", "1", b"", 0).unwrap().unwrap();
        assert!(received.is_new && received.replaced.is_none());
    }

    #[test]
    fn malformed_batches_are_refused_without_touching_the_page() {
        let mut pages = Pages::default();
        for (page, batch) in [
            ("", "1"),
            ("p", ""),
            ("p", "0"),
            ("p", "-1"),
            ("p", "1.5"),
            ("p", "x"),
        ] {
            assert_eq!(
                pages.receive(page, batch, b"{}", 0).err(),
                Some(StatusCode::BAD_REQUEST),
                "{page:?} {batch:?}"
            );
        }
        let long = "p".repeat(65);
        assert!(pages.receive(&long, "1", b"{}", 0).is_err());
        let large = vec![b' '; MAX_BATCH_BYTES + 1];
        assert_eq!(
            pages.receive("p", "1", &large, 0).err(),
            Some(StatusCode::PAYLOAD_TOO_LARGE)
        );
        assert!(pages.current.is_none());
    }

    #[test]
    fn the_largest_batch_of_the_page_fits() {
        // The page fills a batch up to 1 048 576 UTF-16 units, a newline for each message included; a character of
        // Japanese or Chinese text is one unit and three bytes.
        let around = request(1, SETTINGS_SET, json!({"key": "k", "value": ""})).len();
        let units = 1_048_576 / 4 - 1;
        let message = |id| {
            let text = "\u{3042}".repeat(units - around);
            request(id, SETTINGS_SET, json!({"key": "k", "value": text}))
        };
        let batch = [1, 2, 3, 4].map(message).join("\n");
        assert_eq!(batch.encode_utf16().count(), 1_048_575);
        assert!(batch.len() > 3_140_000);
        let received = Pages::default()
            .receive("p", "1", batch.as_bytes(), 0)
            .unwrap()
            .unwrap();
        assert_eq!(requests(&received).len(), 4);
        assert!(
            requests(&received)
                .iter()
                .all(|r| r.starts_with("settings.set"))
        );
    }

    #[test]
    fn both_ends_of_the_hop_use_the_same_names() {
        let port = include_str!("../../../ui/src/bridge/webView2Port.ts");
        for (name, value) in [
            ("RPC_PATH", PATH),
            ("PAGE_HEADER", PAGE_HEADER),
            ("BATCH_HEADER", BATCH_HEADER),
        ] {
            let line = format!("export const {name} = \"{value}\";");
            assert!(port.contains(&line), "{line}");
        }
    }

    #[test]
    fn a_page_reads_its_own_counters_and_no_other_message_between_processes() {
        let mut pages = Pages::default();
        let batch = [
            request(1, SESSION_STATS, json!({})),
            request(2, ENGINE_COUNTERS, json!({})),
        ]
        .join("\n");
        let received = pages
            .receive("p", "1", batch.as_bytes(), 0)
            .unwrap()
            .unwrap();
        let [
            Event::Reply(Envelope::Response { result, .. }),
            Event::Message(_),
        ] = received.events.as_slice()
        else {
            panic!("{:?}", received.events);
        };
        assert_eq!(result["byMethod"]["session.stats"]["msgsIn"], 1);
        assert!(result["byMethod"].get(ENGINE_COUNTERS).is_none());
    }

    #[test]
    fn a_bad_message_is_answered_and_does_not_stop_the_batch() {
        let mut pages = Pages::default();
        let large = request(
            3,
            SETTINGS_GET,
            json!({"key": "x".repeat(MAX_MESSAGE_BYTES as usize)}),
        );
        let batch = [
            request(1, DOC_GET_RANGE, json!({"trackId": 5})),
            r#"{"jsonrpc":"2.0","id":2,"method":"settings.get","params":{"key":"\ud83c"}}"#.into(),
            large,
            "not json".into(),
            request(4, "no.suchMethod", json!({})),
            request(5, TASK_LIST, json!({})),
        ]
        .join("\n");
        let received = pages
            .receive("p", "1", batch.as_bytes(), 0)
            .unwrap()
            .unwrap();
        let page = pages.current.as_mut().unwrap();
        let replies: Vec<Value> = received
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Reply(reply) => {
                    Some(serde_json::from_str(&page.encode_reply(reply).0.unwrap()).unwrap())
                }
                _ => None,
            })
            .collect();
        let seen: Vec<(Value, Value)> = replies
            .iter()
            .map(|r| (r["id"].clone(), r["error"]["code"].clone()))
            .collect();
        assert_eq!(
            seen,
            [
                (json!(1), json!(-32602)),
                (Value::Null, json!(-32700)),
                (Value::Null, Value::Null),
                (Value::Null, json!(-32700)),
                (json!(4), json!(-32601)),
            ]
        );
        // The oversized message has no readable id; the page is told in a notification and its request times out.
        assert_eq!(replies[2]["method"], "session.protocolError");
        assert_eq!(
            replies[2]["params"]["error"]["code"],
            "IPC_MESSAGE_TOO_LARGE"
        );
        assert!(matches!(received.events.last(), Some(Event::Message(_))));
    }

    #[test]
    fn an_answer_too_large_for_the_page_is_replaced_and_its_request_released() {
        let mut pages = Pages::default();
        // The automatic answer to an unknown method repeats its name, so it does not fit where the request did.
        let name = "x".repeat(MAX_MESSAGE_BYTES as usize - 100);
        let text = request(5, &name, json!({}));
        let received = pages
            .receive("p", "1", text.as_bytes(), 0)
            .unwrap()
            .unwrap();
        let reply = received
            .events
            .iter()
            .find_map(|event| match event {
                Event::Reply(reply) => Some(reply.clone()),
                _ => None,
            })
            .unwrap();
        let page = pages.current.as_mut().unwrap();
        let (sent, error) = page.encode_reply(&reply);
        assert_eq!(error.unwrap().code, "IPC_MESSAGE_TOO_LARGE");
        let sent: Value = serde_json::from_str(&sent.unwrap()).unwrap();
        assert_eq!(sent["id"], 5);
        assert_eq!(sent["error"]["code"], -32603);
        assert_eq!(sent["error"]["data"]["code"], "IPC_MESSAGE_TOO_LARGE");
        let id = utai_ipc::Id::Number(5);
        assert_eq!(
            page.endpoint.incoming_method(&id),
            None,
            "the request is no longer kept"
        );
    }

    #[test]
    fn the_page_gets_bare_json_and_the_traffic_is_counted() {
        let mut pages = Pages::default();
        let text = request(9, TASK_LIST, json!({}));
        pages.receive("p", "1", text.as_bytes(), 77).unwrap();
        let page = pages.current.as_mut().unwrap();
        let reply = Envelope::Response {
            id: utai_ipc::Id::Number(9),
            result: json!({"tasks": []}),
        };
        let sent = page.encode_reply(&reply).0.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&sent).unwrap(),
            json!({"jsonrpc": "2.0", "id": 9, "result": {"tasks": []}})
        );
        assert!(
            page.encode_reply(&reply).0.is_none(),
            "a request has one answer"
        );
        let stats = page.stats();
        assert_eq!(stats.since_qpc, 77);
        let row = &stats.by_method[TASK_LIST];
        assert_eq!((row.msgs_in, row.bytes_in), (1, text.len() as u64));
        assert_eq!((row.msgs_out, row.bytes_out), (1, sent.len() as u64));
    }
}
