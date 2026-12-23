// SPDX-License-Identifier: GPL-3.0-or-later
//! What the shell does with the messages between its pages and core, without threads, windows or a pipe: the state of
//! the link to core, the requests that wait for core's answer, and those that wait for the link. Every method returns
//! the answers and log lines for the caller to carry out once it has let go of the state (docs/dev/protocol.md,
//! "Relays").
use crate::SHELL;
use crate::hop::FROM_CORE;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use utai_ipc::{Envelope, Event, Id, RpcError, SendError, envelope, peer_gone, timeout};
use utai_protocol::methods::SESSION_PROTOCOL_ERROR;
use utai_protocol::types::ErrorObject;

/// What core is called in errors and log lines.
pub const CORE: &str = "core";
/// How long a page's request for core waits for the link while core is starting or being restarted.
pub const HOLD_MS: u64 = 5000;
/// How long the main thread waits for room in the queue to core before it gives a message up.
pub const SEND_WAIT_MS: u64 = 100;
/// Requests that may wait for core's answers at once; beyond it the oldest is given up.
pub const PENDING_MAX: usize = 1024;
/// While the cause stays the same, core.unreachable is logged at most this often.
pub const UNREACHABLE_LOG_MS: u64 = 10_000;
/// What a page is told when the link thread has failed: fixed text, since what the thread said may be anything.
const LINK_FAILED: &str = "the shell's link to core failed";
const LINK_FAILED_NOT_SENT: &str = "not sent: the shell's link to core failed";

/// Sends to core for the relay: in the shell, the connection's typed sender.
pub trait CoreSender {
    fn allocate(&self) -> Result<Id, ErrorObject>;
    fn request(&self, id: Id, method: &str, params: &Value) -> Result<(), SendError>;
    fn notify(&self, method: &str, params: &Value) -> Result<(), SendError>;
    fn refuse(&self, id: Id, error: RpcError) -> Result<(), SendError>;
}

/// What the link thread reports, in the order in which it happened.
pub enum LinkEvent<S> {
    /// A connection completed its handshake and its peer is core.
    Up {
        generation: u64,
        sender: S,
        peer: Value,
        attempts: u64,
    },
    /// A message or a diagnostic of that connection.
    Core { generation: u64, event: Event },
    /// That connection has ended.
    Down {
        generation: u64,
        reason: String,
        error: Option<ErrorObject>,
    },
    /// An attempt to connect failed. A permanent cause is one that the next attempt will meet again.
    Unreachable {
        error: ErrorObject,
        permanent: bool,
        attempts: u64,
    },
    /// Nothing else happened; requests that wait for the link may have waited too long.
    Tick,
    /// The link thread ended by a fault of its own.
    Failed { message: String },
}

/// What the caller does after the relay has let go of its state.
#[derive(Debug, PartialEq)]
pub enum Action {
    /// Send to this page of this window, unless another page has taken its place.
    Answer {
        label: String,
        page: String,
        message: Envelope,
    },
    /// Send to the current page of every window.
    FanOut {
        message: Envelope,
    },
    Log {
        name: &'static str,
        fields: Value,
    },
}

enum Link<S> {
    Off {
        reason: String,
    },
    Connecting {
        since: Instant,
        last: Option<ErrorObject>,
        permanent: bool,
    },
    Up {
        generation: u64,
        sender: S,
    },
    /// The link thread ended by a fault of its own. What it said goes to the log only: it is no fixed reason.
    Failed,
}

/// A page's message that waits for the link. Requests and notifications wait in one queue, so that they reach core in the
/// order in which the page sent them: a request must not go after a notification that was meant to undo it.
enum Held {
    Request(Waiting, Value),
    Notification {
        label: String,
        page: String,
        method: String,
        params: Value,
        since: Instant,
    },
}
impl Held {
    fn since(&self) -> Instant {
        match self {
            Held::Request(waiting, _) => waiting.since,
            Held::Notification { since, .. } => *since,
        }
    }
    fn of(&self, label: &str, page: &str) -> bool {
        match self {
            Held::Request(w, _) => w.label == label && w.page == page,
            Held::Notification {
                label: l, page: p, ..
            } => l == label && p == page,
        }
    }
    /// Gives the message up: a request is answered with the error, a notification is dropped with a log line.
    fn fail(self, error: ErrorObject, out: &mut Vec<Action>) {
        match self {
            Held::Request(waiting, _) => out.push(waiting.fail(error)),
            Held::Notification { label, method, .. } => out.push(log(
                "page.messageDropped",
                json!({"view": label, "method": method, "error": error}),
            )),
        }
    }
}

/// A page's request, by the window, the page and the page's own id.
struct Waiting {
    label: String,
    page: String,
    id: Id,
    method: String,
    since: Instant,
}
impl Waiting {
    fn fail(self, error: ErrorObject) -> Action {
        Action::Answer {
            label: self.label,
            page: self.page,
            message: Envelope::Error {
                id: Some(self.id),
                error: RpcError::application(error),
            },
        }
    }
}

pub struct Relay<S> {
    link: Link<S>,
    /// Requests at core, by the generation of the connection and core's id.
    pending: BTreeMap<(u64, Id), Waiting>,
    /// Messages that wait for the link, oldest first.
    held: VecDeque<Held>,
    orphan_replies: u64,
    protocol_errors: u64,
    evicted: u64,
    dropped_methods: HashSet<String>,
    clock_logged: bool,
    /// When core.unreachable was last logged, and for which cause.
    unreachable_logged: Option<(Instant, ErrorObject, bool)>,
}

fn log(name: &'static str, fields: Value) -> Action {
    Action::Log { name, fields }
}
fn ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
fn not_sent(error: SendError) -> ErrorObject {
    match error {
        SendError::NoRoom => timeout(
            CORE,
            SEND_WAIT_MS,
            "not sent: the queue to core had no room",
        ),
        SendError::Error(error) => error,
        SendError::Closed => peer_gone(CORE, "not sent: the connection to core has ended"),
    }
}

impl<S: CoreSender> Relay<S> {
    /// A relay whose link is about to start, or switched off for the reason given.
    pub fn new(now: Instant, off: Option<String>) -> Self {
        let link = match off {
            Some(reason) => Link::Off { reason },
            None => Link::Connecting {
                since: now,
                last: None,
                permanent: false,
            },
        };
        Self {
            link,
            pending: BTreeMap::new(),
            held: VecDeque::new(),
            orphan_replies: 0,
            protocol_errors: 0,
            evicted: 0,
            dropped_methods: HashSet::new(),
            clock_logged: false,
            unreachable_logged: None,
        }
    }

    /// A request or notification of a page for core.
    pub fn on_page(
        &mut self,
        now: Instant,
        label: &str,
        page: &str,
        message: Envelope,
    ) -> Vec<Action> {
        let mut out = Vec::new();
        self.expire(now, &mut out);
        match message {
            Envelope::Request { id, method, params } => {
                let waiting = Waiting {
                    label: label.into(),
                    page: page.into(),
                    id,
                    method,
                    since: now,
                };
                self.request(now, waiting, params, &mut out);
            }
            Envelope::Notification { method, params } => {
                let held = Held::Notification {
                    label: label.into(),
                    page: page.into(),
                    method,
                    params,
                    since: now,
                };
                self.notify(held, &mut out);
            }
            Envelope::Response { .. } | Envelope::Error { .. } => {}
        }
        out
    }

    /// A page's notification: sent while the link is up, held while core is starting, dropped otherwise.
    fn notify(&mut self, held: Held, out: &mut Vec<Action>) {
        let Held::Notification {
            label,
            method,
            params,
            ..
        } = &held
        else {
            return;
        };
        let error = match &self.link {
            Link::Up { sender, .. } => match sender.notify(method, params) {
                Ok(()) => return,
                Err(error) => {
                    let error = not_sent(error);
                    let fields = json!({"view": label, "method": method, "error": error});
                    return out.push(log("core.notSent", fields));
                }
            },
            Link::Connecting {
                permanent: true,
                last: Some(error),
                ..
            } => error.clone(),
            Link::Connecting { .. } => return self.held.push_back(held),
            Link::Off { reason } => {
                peer_gone(CORE, format!("not sent: no core is configured ({reason})"))
            }
            Link::Failed => peer_gone(CORE, LINK_FAILED_NOT_SENT),
        };
        held.fail(error, out);
    }

    fn request(&mut self, now: Instant, waiting: Waiting, params: Value, out: &mut Vec<Action>) {
        match &self.link {
            Link::Up { generation, sender } => {
                let generation = *generation;
                let id = match sender.allocate() {
                    Ok(id) => id,
                    Err(error) => return out.push(waiting.fail(error)),
                };
                match sender.request(id.clone(), &waiting.method, &params) {
                    // The answer is taken on this thread too, so it cannot come before the entry.
                    Ok(()) => {
                        // Only a request that went out takes a place, so only then is the oldest given up for it.
                        if self.pending.len() >= PENDING_MAX {
                            self.evict_oldest(now, out);
                        }
                        self.pending.insert((generation, id), waiting);
                    }
                    Err(error) => out.push(waiting.fail(not_sent(error))),
                }
            }
            Link::Connecting {
                permanent: true,
                last: Some(error),
                ..
            } => out.push(waiting.fail(error.clone())),
            Link::Connecting { .. } => self.held.push_back(Held::Request(waiting, params)),
            Link::Off { reason } => {
                let error = peer_gone(CORE, format!("not sent: no core is configured ({reason})"));
                out.push(waiting.fail(error));
            }
            Link::Failed => out.push(waiting.fail(peer_gone(CORE, LINK_FAILED_NOT_SENT))),
        }
    }

    fn evict_oldest(&mut self, now: Instant, out: &mut Vec<Action>) {
        let oldest = self.pending.iter().min_by_key(|(_, w)| w.since);
        let Some(key) = oldest.map(|(key, _)| key.clone()) else {
            return;
        };
        let waiting = self.pending.remove(&key).expect("found above");
        let age = ms(now.duration_since(waiting.since));
        self.evicted += 1;
        out.push(log(
            "core.evicted",
            json!({"method": waiting.method, "ageMs": age}),
        ));
        let detail = format!(
            "core did not answer within {age} ms; the shell gave the request up to make room"
        );
        out.push(waiting.fail(timeout(CORE, age, detail)));
    }

    /// Gives up the messages that have waited for the link longer than HOLD_MS.
    fn expire(&mut self, now: Instant, out: &mut Vec<Action>) {
        let limit = Duration::from_millis(HOLD_MS);
        while self
            .held
            .front()
            .is_some_and(|h| now.duration_since(h.since()) >= limit)
        {
            let held = self.held.pop_front().expect("checked above");
            let age = ms(now.duration_since(held.since()));
            let cause = match &self.link {
                Link::Connecting { last: Some(e), .. } => format!(": {}", e.english_detail),
                _ => String::new(),
            };
            let detail = format!("not sent: core was not reachable for {age} ms{cause}");
            held.fail(peer_gone(CORE, detail), out);
        }
    }

    /// A page has ended: its messages that wait for the link are given up, since no page would take their answers.
    pub fn page_ended(&mut self, label: &str, page: &str) -> Vec<Action> {
        let before = self.held.len();
        self.held.retain(|held| !held.of(label, page));
        let dropped = before - self.held.len();
        match dropped {
            0 => Vec::new(),
            _ => vec![log(
                "page.heldDropped",
                json!({"view": label, "count": dropped}),
            )],
        }
    }

    /// Something the link thread reported.
    pub fn on_link_event(&mut self, now: Instant, event: LinkEvent<S>) -> Vec<Action> {
        let mut out = Vec::new();
        // After a stop or a fault nothing the thread still reports counts.
        if matches!(self.link, Link::Off { .. } | Link::Failed) {
            return out;
        }
        self.expire(now, &mut out);
        let current = match &self.link {
            Link::Up { generation, .. } => Some(*generation),
            _ => None,
        };
        match event {
            LinkEvent::Tick => {}
            LinkEvent::Up {
                generation,
                sender,
                peer,
                attempts,
            } => {
                out.push(log(
                    "core.connected",
                    json!({"generation": generation, "attempts": attempts, "peer": peer}),
                ));
                self.link = Link::Up { generation, sender };
                self.unreachable_logged = None;
                for held in std::mem::take(&mut self.held) {
                    match held {
                        Held::Request(waiting, params) => {
                            self.request(now, waiting, params, &mut out)
                        }
                        notification => self.notify(notification, &mut out),
                    }
                }
            }
            LinkEvent::Core { generation, event } if current == Some(generation) => {
                self.core_event(generation, event, &mut out);
            }
            LinkEvent::Core { .. } => {}
            LinkEvent::Down {
                generation,
                reason,
                error,
            } if current == Some(generation) => {
                let ended: Vec<_> = self
                    .pending
                    .extract_if(.., |(g, _), _| *g == generation)
                    .map(|(_, waiting)| waiting)
                    .collect();
                out.push(log(
                    "core.lost",
                    json!({
                        "generation": generation,
                        "reason": reason,
                        "error": error,
                        "failedRequests": ended.len(),
                        "orphanReplies": std::mem::take(&mut self.orphan_replies),
                        "protocolErrors": std::mem::take(&mut self.protocol_errors),
                        "evicted": std::mem::take(&mut self.evicted),
                    }),
                ));
                let detail = format!(
                    "sent; core ended before answering ({reason}); it may have been carried out"
                );
                out.extend(
                    ended
                        .into_iter()
                        .map(|w| w.fail(peer_gone(CORE, detail.clone()))),
                );
                self.link = Link::Connecting {
                    since: now,
                    last: error,
                    permanent: false,
                };
            }
            LinkEvent::Down { .. } => {}
            LinkEvent::Unreachable {
                error,
                permanent,
                attempts,
            } => self.unreachable(now, error, permanent, attempts, &mut out),
            LinkEvent::Failed { message } => {
                out.push(log("core.linkFailed", json!({"message": message})));
                let waiting = std::mem::take(&mut self.pending).into_values();
                out.extend(waiting.map(|w| w.fail(peer_gone(CORE, LINK_FAILED))));
                for held in std::mem::take(&mut self.held) {
                    held.fail(peer_gone(CORE, LINK_FAILED_NOT_SENT), &mut out);
                }
                self.link = Link::Failed;
            }
        }
        out
    }

    fn unreachable(
        &mut self,
        now: Instant,
        error: ErrorObject,
        permanent: bool,
        attempts: u64,
        out: &mut Vec<Action>,
    ) {
        let since = match &self.link {
            Link::Connecting { since, .. } => *since,
            _ => now,
        };
        let quiet = Duration::from_millis(UNREACHABLE_LOG_MS);
        let due = match &self.unreachable_logged {
            None => true,
            Some((at, last, was)) => {
                (last, *was) != (&error, permanent) || now.duration_since(*at) >= quiet
            }
        };
        if due {
            self.unreachable_logged = Some((now, error.clone(), permanent));
            out.push(log(
                "core.unreachable",
                json!({"error": error, "permanent": permanent, "attempts": attempts}),
            ));
        }
        if permanent {
            for held in std::mem::take(&mut self.held) {
                held.fail(error.clone(), out);
            }
        }
        self.link = Link::Connecting {
            since,
            last: Some(error),
            permanent,
        };
    }

    fn core_event(&mut self, generation: u64, event: Event, out: &mut Vec<Action>) {
        match event {
            Event::Message(Envelope::Response { id, result }) => {
                self.reply(generation, id, out, |id| Envelope::Response { id, result });
            }
            Event::Message(Envelope::Error {
                id: Some(id),
                error,
            }) => {
                self.reply(generation, id, out, |id| Envelope::Error {
                    id: Some(id),
                    error,
                });
            }
            Event::Message(Envelope::Error { id: None, error }) => {
                self.protocol_errors += 1;
                out.push(log("core.protocolError", json!({"error": error.data})));
            }
            Event::Message(Envelope::Notification { method, params }) => {
                if FROM_CORE.contains(&method.as_str()) {
                    out.push(Action::FanOut {
                        message: Envelope::Notification { method, params },
                    });
                } else if method == SESSION_PROTOCOL_ERROR {
                    // Core could not take one of the shell's messages; the request it belonged to waits on.
                    self.protocol_errors += 1;
                    out.push(log("core.protocolError", json!({"error": params["error"]})));
                } else if self.dropped_methods.insert(method.clone()) {
                    out.push(log("core.notificationDropped", json!({"method": method})));
                }
            }
            Event::Message(Envelope::Request { id, method, .. }) => {
                out.push(log("core.requestRefused", json!({"method": method})));
                let Envelope::Error { error, .. } =
                    envelope::unknown_request(id.clone(), &method, SHELL)
                else {
                    return;
                };
                if let Link::Up { sender, .. } = &self.link
                    && let Err(error) = sender.refuse(id, error)
                {
                    let error = not_sent(error);
                    out.push(log(
                        "core.notSent",
                        json!({"method": method, "error": error}),
                    ));
                }
            }
            Event::ProtocolError(error) => {
                self.protocol_errors += 1;
                out.push(log("core.protocolError", json!({"error": error})));
            }
            Event::UnknownNotification { method, first } => {
                if first {
                    out.push(log(
                        "core.notificationDropped",
                        json!({"method": method, "known": false}),
                    ));
                }
            }
            Event::Clock(_) => {
                if !std::mem::replace(&mut self.clock_logged, true) {
                    out.push(log("core.clockDropped", json!({})));
                }
            }
            // The connection sends its automatic answers itself.
            Event::Reply(_) => {}
        }
    }

    fn reply(
        &mut self,
        generation: u64,
        id: Id,
        out: &mut Vec<Action>,
        rewrite: impl FnOnce(Id) -> Envelope,
    ) {
        match self.pending.remove(&(generation, id)) {
            Some(waiting) => out.push(Action::Answer {
                message: rewrite(waiting.id),
                label: waiting.label,
                page: waiting.page,
            }),
            None => self.orphan_replies += 1,
        }
    }

    /// The shell is closing: nothing the link reports from now on counts, and no request is answered any more. Gives the
    /// generation of the connection that was up, for the log.
    pub fn stop(&mut self) -> Option<u64> {
        let generation = match &self.link {
            Link::Up { generation, .. } => Some(*generation),
            _ => None,
        };
        self.link = Link::Off {
            reason: "the shell is closing".into(),
        };
        self.pending.clear();
        self.held.clear();
        generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use utai_protocol::constants::*;
    use utai_protocol::methods::*;

    /// Records what the relay sends and fails as told.
    #[derive(Clone, Default)]
    struct Fake {
        sent: Rc<RefCell<Vec<String>>>,
        next: Rc<RefCell<i64>>,
        fail: Rc<RefCell<Option<SendError>>>,
    }
    impl CoreSender for Fake {
        fn allocate(&self) -> Result<Id, ErrorObject> {
            *self.next.borrow_mut() += 1;
            Ok(Id::Number(*self.next.borrow()))
        }
        fn request(&self, id: Id, method: &str, _: &Value) -> Result<(), SendError> {
            if let Some(error) = self.fail.borrow().clone() {
                return Err(error);
            }
            self.sent.borrow_mut().push(format!("{method} {id:?}"));
            Ok(())
        }
        fn notify(&self, method: &str, _: &Value) -> Result<(), SendError> {
            if let Some(error) = self.fail.borrow().clone() {
                return Err(error);
            }
            self.sent.borrow_mut().push(method.into());
            Ok(())
        }
        fn refuse(&self, id: Id, error: RpcError) -> Result<(), SendError> {
            let code = error.data.code;
            self.sent.borrow_mut().push(format!("refuse {id:?} {code}"));
            Ok(())
        }
    }

    fn request(id: i64, method: &str) -> Envelope {
        Envelope::Request {
            id: Id::Number(id),
            method: method.into(),
            params: json!({}),
        }
    }
    fn up(generation: u64, sender: &Fake) -> LinkEvent<Fake> {
        LinkEvent::Up {
            generation,
            sender: sender.clone(),
            peer: json!({}),
            attempts: 1,
        }
    }
    fn response(generation: u64, id: i64) -> LinkEvent<Fake> {
        LinkEvent::Core {
            generation,
            event: Event::Message(Envelope::Response {
                id: Id::Number(id),
                result: json!({"n": id}),
            }),
        }
    }
    fn down(generation: u64) -> LinkEvent<Fake> {
        LinkEvent::Down {
            generation,
            reason: "peerClosed".into(),
            error: None,
        }
    }
    /// The answers as "label page id code-or-ok".
    fn answers(actions: &[Action]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|action| match action {
                Action::Answer {
                    label,
                    page,
                    message,
                } => Some(match message {
                    Envelope::Response { id, .. } => format!("{label} {page} {id:?} ok"),
                    Envelope::Error { id, error } => {
                        format!(
                            "{label} {page} {:?} {}",
                            id.clone().unwrap(),
                            error.data.code
                        )
                    }
                    other => format!("{other:?}"),
                }),
                _ => None,
            })
            .collect()
    }
    fn logs(actions: &[Action]) -> Vec<&'static str> {
        actions
            .iter()
            .filter_map(|action| match action {
                Action::Log { name, .. } => Some(*name),
                _ => None,
            })
            .collect()
    }
    fn detail(actions: &[Action]) -> String {
        actions
            .iter()
            .find_map(|action| match action {
                Action::Answer {
                    message: Envelope::Error { error, .. },
                    ..
                } => Some(error.data.english_detail.clone()),
                _ => None,
            })
            .unwrap()
    }
    fn connected(now: Instant) -> (Relay<Fake>, Fake) {
        let fake = Fake::default();
        let mut relay = Relay::new(now, None);
        relay.on_link_event(now, up(1, &fake));
        (relay, fake)
    }

    #[test]
    fn an_answer_of_core_goes_back_to_the_page_under_the_page_s_id() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        assert!(
            relay
                .on_page(now, "main:1", "p1", request(900, DOC_GET_SNAPSHOT))
                .is_empty()
        );
        assert!(
            relay
                .on_page(now, "w2:1", "p2", request(900, TASK_LIST))
                .is_empty()
        );
        assert_eq!(
            *fake.sent.borrow(),
            ["doc.getSnapshot Number(1)", "task.list Number(2)"]
        );
        let out = relay.on_link_event(now, response(1, 2));
        assert_eq!(answers(&out), ["w2:1 p2 Number(900) ok"]);
        let out = relay.on_link_event(now, response(1, 1));
        assert_eq!(answers(&out), ["main:1 p1 Number(900) ok"]);
        // A second answer to the same id has no request any more.
        assert!(answers(&relay.on_link_event(now, response(1, 1))).is_empty());
        assert_eq!(relay.orphan_replies, 1);
    }

    #[test]
    fn an_error_of_core_passes_unchanged() {
        let now = Instant::now();
        let (mut relay, _) = connected(now);
        relay.on_page(now, "main:1", "p1", request(7, DOC_APPLY));
        let error = utai_ipc::malformed(CORE, "bad edit");
        let out = relay.on_link_event(
            now,
            LinkEvent::Core {
                generation: 1,
                event: Event::Message(Envelope::Error {
                    id: Some(Id::Number(1)),
                    error: RpcError::protocol(INVALID_PARAMS, error.clone()),
                }),
            },
        );
        let Some(Action::Answer {
            message: Envelope::Error { id, error: sent },
            ..
        }) = out.first()
        else {
            panic!("{out:?}")
        };
        assert_eq!(*id, Some(Id::Number(7)));
        assert_eq!(sent.code, INVALID_PARAMS);
        assert_eq!(sent.data, error);
    }

    #[test]
    fn requests_end_with_their_connection_only() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        relay.on_page(now, "main:1", "p1", request(10, DOC_APPLY));
        let out = relay.on_link_event(now, down(1));
        assert_eq!(answers(&out), ["main:1 p1 Number(10) IPC_PEER_GONE"]);
        assert!(
            detail(&out).contains("it may have been carried out"),
            "{out:?}"
        );
        assert!(logs(&out).contains(&"core.lost"));
        // Ids start again at 1 on the next connection: its answer must not reach the old request.
        *fake.next.borrow_mut() = 0;
        relay.on_link_event(now, up(2, &fake));
        relay.on_page(now, "main:1", "p2", request(11, DOC_APPLY));
        assert!(
            answers(&relay.on_link_event(now, down(1))).is_empty(),
            "an old Down"
        );
        assert!(
            answers(&relay.on_link_event(now, response(1, 1))).is_empty(),
            "an old answer"
        );
        assert_eq!(
            answers(&relay.on_link_event(now, response(2, 1))),
            ["main:1 p2 Number(11) ok"]
        );
    }

    /// Core gives up what waits in it for its start after the same time.
    #[test]
    fn a_message_waits_as_long_as_the_contract_says() {
        assert_eq!(HOLD_MS, CORE_AWAY_MS);
    }

    #[test]
    fn requests_wait_for_the_link_and_go_when_it_is_up() {
        let now = Instant::now();
        let fake = Fake::default();
        let mut relay = Relay::new(now, None);
        assert!(
            relay
                .on_page(now, "main:1", "p1", request(1, SETTINGS_GET))
                .is_empty()
        );
        let later = now + Duration::from_millis(HOLD_MS - 1);
        assert!(relay.on_link_event(later, LinkEvent::Tick).is_empty());
        relay.on_link_event(later, up(1, &fake));
        assert_eq!(*fake.sent.borrow(), ["settings.get Number(1)"]);
        assert_eq!(
            answers(&relay.on_link_event(later, response(1, 1))),
            ["main:1 p1 Number(1) ok"]
        );
    }

    fn notification(method: &str) -> Envelope {
        Envelope::Notification {
            method: method.into(),
            params: json!({}),
        }
    }

    #[test]
    fn notifications_wait_with_requests_and_keep_their_order() {
        let now = Instant::now();
        let fake = Fake::default();
        let mut relay = Relay::new(now, None);
        assert!(
            relay
                .on_page(now, "main:1", "p1", request(1, SETTINGS_GET))
                .is_empty()
        );
        assert!(
            relay
                .on_page(now, "main:1", "p1", notification(PREVIEW_STOP))
                .is_empty()
        );
        relay.on_page(now, "main:1", "p1", request(2, TASK_LIST));
        relay.on_link_event(now, up(1, &fake));
        assert_eq!(
            *fake.sent.borrow(),
            [
                "settings.get Number(1)",
                "preview.stop",
                "task.list Number(2)"
            ]
        );
    }

    #[test]
    fn a_held_notification_is_dropped_when_its_time_is_up_or_the_cause_is_permanent() {
        let now = Instant::now();
        let mut relay = Relay::<Fake>::new(now, None);
        relay.on_page(now, "main:1", "p1", notification(PREVIEW_STOP));
        let late = now + Duration::from_millis(HOLD_MS);
        let out = relay.on_link_event(late, LinkEvent::Tick);
        assert_eq!(logs(&out), ["page.messageDropped"]);
        assert!(relay.held.is_empty());
        relay.on_page(late, "main:1", "p1", notification(PREVIEW_STOP));
        let refused = LinkEvent::Unreachable {
            error: utai_ipc::connection_failed(CORE, 5, "access denied"),
            permanent: true,
            attempts: 1,
        };
        let out = relay.on_link_event(late, refused);
        assert_eq!(logs(&out), ["core.unreachable", "page.messageDropped"]);
        assert!(relay.held.is_empty());
    }

    #[test]
    fn the_held_messages_of_a_page_that_ended_are_given_up() {
        let now = Instant::now();
        let fake = Fake::default();
        let mut relay = Relay::new(now, None);
        relay.on_page(now, "main:1", "p1", request(1, SETTINGS_GET));
        relay.on_page(now, "main:1", "p1", notification(PREVIEW_STOP));
        relay.on_page(now, "w2:1", "p2", request(1, TASK_LIST));
        assert_eq!(
            logs(&relay.page_ended("main:1", "p1")),
            ["page.heldDropped"]
        );
        assert!(relay.page_ended("main:1", "p1").is_empty());
        relay.on_link_event(now, up(1, &fake));
        assert_eq!(*fake.sent.borrow(), ["task.list Number(1)"]);
    }

    #[test]
    fn a_request_waits_for_the_link_no_longer_than_its_limit() {
        let now = Instant::now();
        let mut relay = Relay::<Fake>::new(now, None);
        relay.on_page(now, "main:1", "p1", request(1, SETTINGS_GET));
        let missing = utai_ipc::connection_failed(CORE, 2, "the pipe does not exist");
        relay.on_link_event(
            now,
            LinkEvent::Unreachable {
                error: missing,
                permanent: false,
                attempts: 1,
            },
        );
        let later = now + Duration::from_millis(HOLD_MS - 1);
        assert!(answers(&relay.on_link_event(later, LinkEvent::Tick)).is_empty());
        let out = relay.on_link_event(now + Duration::from_millis(HOLD_MS), LinkEvent::Tick);
        assert_eq!(answers(&out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
        assert!(detail(&out).contains("the pipe does not exist"), "{out:?}");
    }

    #[test]
    fn a_permanent_cause_is_the_answer_itself() {
        let now = Instant::now();
        let mut relay = Relay::<Fake>::new(now, None);
        relay.on_page(now, "main:1", "p1", request(1, SETTINGS_GET));
        let mut refused = utai_ipc::malformed(CORE, "major version 1 is not 0");
        refused.code = PROTOCOL_VERSION_MISMATCH.into();
        let out = relay.on_link_event(
            now,
            LinkEvent::Unreachable {
                error: refused.clone(),
                permanent: true,
                attempts: 1,
            },
        );
        assert_eq!(
            answers(&out),
            ["main:1 p1 Number(1) PROTOCOL_VERSION_MISMATCH"]
        );
        let out = relay.on_page(now, "main:1", "p1", request(2, SETTINGS_GET));
        assert_eq!(
            answers(&out),
            ["main:1 p1 Number(2) PROTOCOL_VERSION_MISMATCH"]
        );
    }

    #[test]
    fn without_a_link_a_request_gets_its_answer_at_once() {
        let now = Instant::now();
        let mut relay = Relay::<Fake>::new(now, Some("UTAI_RUN_ID is not set".into()));
        let out = relay.on_page(now, "main:1", "p1", request(1, SETTINGS_GET));
        assert_eq!(answers(&out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
        assert!(detail(&out).contains("UTAI_RUN_ID is not set"));
        let notification = Envelope::Notification {
            method: PREVIEW_STOP.into(),
            params: json!({}),
        };
        assert_eq!(
            logs(&relay.on_page(now, "main:1", "p1", notification)),
            ["page.messageDropped"]
        );
    }

    #[test]
    fn a_fault_of_the_link_ends_every_waiting_message() {
        let now = Instant::now();
        let mut relay = Relay::<Fake>::new(now, None);
        relay.on_page(now, "main:1", "p1", request(1, SETTINGS_GET));
        relay.on_page(now, "main:1", "p1", notification(PREVIEW_STOP));
        let out = relay.on_link_event(
            now,
            LinkEvent::Failed {
                message: "boom".into(),
            },
        );
        assert_eq!(answers(&out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
        assert_eq!(detail(&out), LINK_FAILED_NOT_SENT);
        assert_eq!(logs(&out), ["core.linkFailed", "page.messageDropped"]);

        let (mut relay, _) = connected(now);
        relay.on_page(now, "main:1", "p1", request(1, SETTINGS_GET));
        let out = relay.on_link_event(
            now,
            LinkEvent::Failed {
                message: "boom".into(),
            },
        );
        assert_eq!(answers(&out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
        assert_eq!(logs(&out), ["core.linkFailed"]);
        // What the thread said is no fixed reason: the log has it, the pages do not.
        assert_eq!(detail(&out), LINK_FAILED);
        let out = relay.on_page(now, "main:1", "p1", request(2, SETTINGS_GET));
        assert_eq!(detail(&out), LINK_FAILED_NOT_SENT);
        // What the ended thread had still queued does not count.
        assert!(relay.on_link_event(now, response(1, 1)).is_empty());
    }

    #[test]
    fn a_message_that_finds_no_room_gets_a_real_wait_in_its_answer() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        *fake.fail.borrow_mut() = Some(SendError::NoRoom);
        let out = relay.on_page(now, "main:1", "p1", request(1, DOC_APPLY));
        let Some(Action::Answer {
            message: Envelope::Error { error, .. },
            ..
        }) = out.first()
        else {
            panic!("{out:?}")
        };
        assert_eq!(error.data.code, IPC_TIMEOUT);
        assert_eq!(error.data.params["timeout_ms"], json!(SEND_WAIT_MS));
        assert!(relay.pending.is_empty());
        *fake.fail.borrow_mut() = Some(SendError::Closed);
        let out = relay.on_page(now, "main:1", "p1", request(2, DOC_APPLY));
        assert!(detail(&out).starts_with("not sent"), "{out:?}");
    }

    #[test]
    fn at_the_cap_the_oldest_request_is_given_up() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        for n in 0..PENDING_MAX {
            let at = now + Duration::from_millis(n as u64);
            assert!(
                relay
                    .on_page(at, "main:1", "p1", request(n as i64, TASK_LIST))
                    .is_empty()
            );
        }
        let at = now + Duration::from_millis(PENDING_MAX as u64 + 5000);
        // A request that cannot be sent takes no place, so nothing is given up for it.
        *fake.fail.borrow_mut() = Some(SendError::NoRoom);
        let out = relay.on_page(at, "main:1", "p1", request(-2, TASK_LIST));
        assert_eq!(answers(&out), ["main:1 p1 Number(-2) IPC_TIMEOUT"]);
        assert_eq!(relay.pending.len(), PENDING_MAX);
        *fake.fail.borrow_mut() = None;
        let out = relay.on_page(at, "main:1", "p1", request(-1, TASK_LIST));
        assert_eq!(answers(&out), ["main:1 p1 Number(0) IPC_TIMEOUT"]);
        let age = PENDING_MAX as u64 + 5000;
        let Some(Action::Answer {
            message: Envelope::Error { error, .. },
            ..
        }) = out.iter().find(|a| matches!(a, Action::Answer { .. }))
        else {
            panic!("{out:?}")
        };
        assert_eq!(error.data.params["timeout_ms"], json!(age));
        assert!(logs(&out).contains(&"core.evicted"));
        assert_eq!(relay.pending.len(), PENDING_MAX);
    }

    #[test]
    fn core_s_notifications_for_pages_go_to_every_page_and_others_are_logged_once() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        let notification = |method: &str| LinkEvent::Core {
            generation: 1,
            event: Event::Message(Envelope::Notification {
                method: method.into(),
                params: json!({"error": {"code": "X"}}),
            }),
        };
        let out = relay.on_link_event(now, notification(TRANSPORT_STATE_CHANGED));
        assert!(matches!(&out[..], [Action::FanOut { .. }]), "{out:?}");
        assert_eq!(
            logs(&relay.on_link_event(now, notification(SESSION_SHUTDOWN))),
            ["core.notificationDropped"]
        );
        assert!(
            relay
                .on_link_event(now, notification(SESSION_SHUTDOWN))
                .is_empty()
        );
        // Every report of a message that core could not take is logged.
        for _ in 0..2 {
            let out = relay.on_link_event(now, notification(SESSION_PROTOCOL_ERROR));
            assert_eq!(logs(&out), ["core.protocolError"]);
        }
        let ask = LinkEvent::Core {
            generation: 1,
            event: Event::Message(request(5, DOC_APPLY)),
        };
        assert_eq!(
            logs(&relay.on_link_event(now, ask)),
            ["core.requestRefused"]
        );
        assert_eq!(
            fake.sent.borrow().last().unwrap(),
            "refuse Number(5) IPC_METHOD_NOT_FOUND"
        );
    }

    #[test]
    fn unreachable_is_logged_at_the_start_on_a_new_cause_and_then_seldom() {
        let now = Instant::now();
        let mut relay = Relay::<Fake>::new(now, None);
        let at = |ms: u64| now + Duration::from_millis(ms);
        let missing = || LinkEvent::Unreachable {
            error: utai_ipc::connection_failed(CORE, 2, "missing"),
            permanent: false,
            attempts: 1,
        };
        assert_eq!(
            logs(&relay.on_link_event(at(0), missing())),
            ["core.unreachable"]
        );
        assert!(logs(&relay.on_link_event(at(UNREACHABLE_LOG_MS - 1), missing())).is_empty());
        // The same cause again once the quiet time is over.
        assert_eq!(
            logs(&relay.on_link_event(at(UNREACHABLE_LOG_MS), missing())),
            ["core.unreachable"]
        );
        // Another cause is logged at once, whatever part of it differs: the code, the parameters alone, the detail
        // alone, or whether the next attempt would meet it too.
        let cause = |error: ErrorObject, permanent: bool| LinkEvent::Unreachable {
            error,
            permanent,
            attempts: 2,
        };
        let busy = || utai_ipc::connection_failed(CORE, 231, "missing");
        let causes = [
            cause(peer_gone(CORE, "closed in the handshake"), false),
            cause(peer_gone(CORE, "the read failed"), false),
            cause(peer_gone(CORE, "the read failed"), true),
            cause(utai_ipc::connection_failed(CORE, 2, "missing"), false),
            cause(busy(), false),
        ];
        for (n, event) in causes.into_iter().enumerate() {
            assert_eq!(
                logs(&relay.on_link_event(at(UNREACHABLE_LOG_MS + 1 + n as u64), event)),
                ["core.unreachable"],
                "cause {n}"
            );
        }
        assert!(
            logs(&relay.on_link_event(at(UNREACHABLE_LOG_MS + 9), cause(busy(), false))).is_empty()
        );
    }

    #[test]
    fn core_s_diagnostics_are_counted_and_logged_within_bounds() {
        let now = Instant::now();
        let (mut relay, _) = connected(now);
        let core = |event: Event| LinkEvent::Core {
            generation: 1,
            event,
        };
        let error = utai_ipc::malformed(SHELL, "bad frame");
        let unanswerable = Event::Message(Envelope::Error {
            id: None,
            error: RpcError::protocol(INVALID_REQUEST, error.clone()),
        });
        assert_eq!(
            logs(&relay.on_link_event(now, core(unanswerable))),
            ["core.protocolError"]
        );
        assert_eq!(
            logs(&relay.on_link_event(now, core(Event::ProtocolError(error)))),
            ["core.protocolError"]
        );
        assert_eq!(relay.protocol_errors, 2);
        let unknown = |first| Event::UnknownNotification {
            method: "x.new".into(),
            first,
        };
        assert_eq!(
            logs(&relay.on_link_event(now, core(unknown(true)))),
            ["core.notificationDropped"]
        );
        assert!(relay.on_link_event(now, core(unknown(false))).is_empty());
        for logged in [true, false] {
            let out = relay.on_link_event(now, core(Event::Clock([0; 128])));
            assert_eq!(logs(&out).len(), usize::from(logged));
        }
        let out = relay.on_link_event(now, down(1));
        let Some(Action::Log { fields, .. }) = out.first() else {
            panic!("{out:?}")
        };
        assert_eq!(fields["protocolErrors"], json!(2));
    }

    #[test]
    fn a_page_s_notification_goes_out_while_up_and_a_failed_send_is_logged() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        assert!(
            relay
                .on_page(now, "main:1", "p1", notification(PREVIEW_STOP))
                .is_empty()
        );
        assert_eq!(*fake.sent.borrow(), ["preview.stop"]);
        *fake.fail.borrow_mut() = Some(SendError::NoRoom);
        let out = relay.on_page(now, "main:1", "p1", notification(PREVIEW_STOP));
        assert_eq!(logs(&out), ["core.notSent"]);
    }

    #[test]
    fn after_a_stop_nothing_counts() {
        let now = Instant::now();
        let (mut relay, _) = connected(now);
        relay.on_page(now, "main:1", "p1", request(1, TASK_LIST));
        assert_eq!(relay.stop(), Some(1));
        assert!(relay.on_link_event(now, down(1)).is_empty());
        assert!(relay.on_link_event(now, response(1, 1)).is_empty());
    }
}
