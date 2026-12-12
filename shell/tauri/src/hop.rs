// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages of one window's page (docs/dev/protocol.md). The page posts numbered batches of JSON-RPC messages, one
//! per line, and repeats a batch under the same number when it did not see the answer (ui/src/bridge/webView2Port.ts).
use crate::{PAGE, SHELL};
use std::collections::VecDeque;
use tauri::http::StatusCode;
use utai_ipc::{Endpoint, Envelope, Event, Frame, RpcError};
use utai_protocol::constants::{self, MAX_MESSAGE_BYTES};
use utai_protocol::methods::*;
use utai_protocol::types::{ErrorObject, SessionStatsResult};

pub const PATH: &str = "/.rpc";
pub const PAGE_HEADER: &str = "x-utai-page";
pub const BATCH_HEADER: &str = "x-utai-batch";
/// The page stops filling a batch at the message limit in UTF-16 units, which is at most three bytes each.
const MAX_BATCH_BYTES: usize = 3 * MAX_MESSAGE_BYTES as usize + 4096;
const REMEMBERED_PAGES: usize = 8;

/// Requests and notifications of a page that the shell passes on to core. Everything else is refused: a page has no
/// business with the messages between the processes. The one exception is session.stats, which the endpoint of the page
/// answers itself with the counters of that page.
const TO_CORE: &[&str] = &[
    TASK_CANCEL,
    TASK_LIST,
    DOC_GET_SNAPSHOT,
    DOC_GET_RANGE,
    DOC_APPLY,
    #[cfg(feature = "diag")]
    DOC_NEW_TEST_PROJECT,
    SETTINGS_GET,
    SETTINGS_SET,
    LOG_SOURCES,
    LOG_READ,
    EXPORT_START,
    HW_SUBSCRIBE,
    HW_UNSUBSCRIBE,
    // Core relays these to audio until a direct connection is decided (ADR-0003, open questions).
    TRANSPORT_COMMAND,
    AUDITION_START,
    AUDITION_STOP,
    PREVIEW_START,
    PREVIEW_STOP,
    DEVICE_LIST,
    DEVICE_SELECT,
    ENGINE_COUNTERS,
];

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Target {
    Shell,
    Core,
    Refused,
}
pub fn target(method: &str) -> Target {
    match method {
        SHELL_QPC_SYNC | SHELL_OPEN_WINDOW => Target::Shell,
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
    /// The text of a message to this page.
    pub fn encode(&mut self, message: &Envelope) -> Result<String, ErrorObject> {
        let framed = self.endpoint.send_reply(message)?;
        let start = framed.windows(4).position(|w| w == b"\r\n\r\n");
        let body = framed[start.map_or(0, |at| at + 4)..].to_vec();
        String::from_utf8(body).map_err(|e| utai_ipc::malformed(SHELL, e.to_string()))
    }
    /// The text of a message to this page, with the rule a Connection applies to its automatic replies: an answer
    /// that is too large is replaced by a -32603 error response carrying the size error, and a request whose answer
    /// cannot be sent at all is released, so that a page cannot make the endpoint keep it. Returns the text to post,
    /// if any, and the error the message met.
    pub fn encode_reply(&mut self, message: &Envelope) -> (Option<String>, Option<ErrorObject>) {
        let error = match self.encode(message) {
            Ok(text) => return (Some(text), None),
            Err(error) => error,
        };
        let id = match message {
            Envelope::Response { id, .. } => Some(id.clone()),
            Envelope::Error { id, .. } => id.clone(),
            _ => None,
        };
        let Some(id) = id else {
            return (None, Some(error));
        };
        if error.code == constants::IPC_MESSAGE_TOO_LARGE {
            let replacement = Envelope::Error {
                id: Some(id.clone()),
                error: RpcError::protocol(constants::INTERNAL_ERROR, error.clone()),
            };
            if let Ok(text) = self.encode(&replacement) {
                return (Some(text), Some(error));
            }
        }
        self.endpoint.forget_request(&id);
        (None, Some(error))
    }
    pub fn stats(&self) -> SessionStatsResult {
        self.endpoint.stats.result()
    }
}

/// What a batch led to.
pub struct Received {
    pub events: Vec<Event>,
    /// The page that this batch has replaced; its open requests are gone with it.
    pub replaced: Option<Page>,
    /// Batches that the page gave up on before this one.
    pub missing: u64,
}

/// The pages of one window: the one that is loaded, and the names of those before it.
#[derive(Default)]
pub struct Pages {
    pub current: Option<Page>,
    former: VecDeque<String>,
}
impl Pages {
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
        let mut replaced = None;
        if self.current.as_ref().is_none_or(|p| p.id != page) {
            replaced = self.current.replace(Page::new(page, now_qpc));
            if let Some(old) = &replaced {
                self.former.push_back(old.id.clone());
                if self.former.len() > REMEMBERED_PAGES {
                    self.former.pop_front();
                }
            }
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
            replaced,
            missing,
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
            let (name, route) = (
                method["name"].as_str().unwrap(),
                method["route"].as_str().unwrap(),
            );
            let diagnostic = method["diagnostic"].as_bool().unwrap();
            let (from, to) = route.split_once("->").unwrap_or((route, route));
            // The shell and core may speak to audio for a page; core and the shell own these messages.
            let own = [
                ENGINE_LOAD_PROJECT,
                CLOCK_DESCRIBE,
                AUDITION_KEEP_ALIVE,
                TRANSPORT_STOP_ALL,
            ];
            let expected = match (from, to) {
                ("ui", "shell") => Target::Shell,
                ("ui", _) if diagnostic && !cfg!(feature = "diag") => Target::Refused,
                ("ui", _) => Target::Core,
                (from, "audio") if from.contains("shell") && !own.contains(&name) => Target::Core,
                _ if [TASK_CANCEL, TASK_LIST].contains(&name) => Target::Core,
                _ => Target::Refused,
            };
            assert_eq!(target(name), expected, "{name} ({route})");
            counts[expected as usize] += 1;
        }
        assert!(counts.iter().all(|&n| n > 1), "{counts:?}");
        assert_eq!(target("shell.unknown"), Target::Refused);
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
                    Some(serde_json::from_str(&page.encode(reply).unwrap()).unwrap())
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
        let sent = page.encode(&reply).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&sent).unwrap(),
            json!({"jsonrpc": "2.0", "id": 9, "result": {"tasks": []}})
        );
        assert!(page.encode(&reply).is_err(), "a request has one answer");
        let stats = page.stats();
        assert_eq!(stats.since_qpc, 77);
        let row = &stats.by_method[TASK_LIST];
        assert_eq!((row.msgs_in, row.bytes_in), (1, text.len() as u64));
        assert_eq!((row.msgs_out, row.bytes_out), (1, sent.len() as u64));
    }
}
