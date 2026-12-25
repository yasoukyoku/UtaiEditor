// SPDX-License-Identifier: GPL-3.0-or-later
//! What the shell does with the messages between its pages and core, without threads, windows or a pipe: the state of
//! the link to core, the requests that wait for core's answer, and those that wait for the link. Every method returns
//! the answers and log lines for the caller to carry out once it has let go of the state (docs/dev/protocol.md,
//! "Relays").
use crate::SHELL;
use crate::hop::FROM_CORE;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};
use utai_ipc::{Envelope, Event, Id, RpcError, SendError, envelope, peer_gone, timeout};
use utai_protocol::constants::{CORE_AWAY_MS, HEARTBEAT_TIMEOUT_MS, IPC_PEER_GONE};
use utai_protocol::methods::{
    ENGINE_STATUS, SESSION_PROTOCOL_ERROR, SHELL_CORE_LINK, TRANSPORT_COMMAND,
    TRANSPORT_STATE_CHANGED,
};
use utai_protocol::types::{CoreLink, CoreLinkState, ErrorObject};

/// What core is called in errors and log lines.
pub const CORE: &str = "core";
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
    /// Whether it has waited long enough, or its page has given it up.
    fn over(&self, now: Instant) -> bool {
        matches!(self, Held::Request(waiting, _) if waiting.given_up(now))
            || now.duration_since(self.since()) >= Duration::from_millis(CORE_AWAY_MS)
    }
    fn of(&self, label: &str, page: &str) -> bool {
        match self {
            Held::Request(waiting, _) => waiting.of(label, page),
            Held::Notification {
                label: l, page: p, ..
            } => l == label && p == page,
        }
    }
    fn plays(&self) -> Option<bool> {
        match self {
            Held::Request(waiting, params) => plays(&waiting.method, params),
            Held::Notification { .. } => None,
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
    /// When it came, or for a kept Stop or Pause when core ended.
    since: Instant,
    /// When its page gives it up and tells the user that it failed (rpcClient.ts); None once the page has ended.
    until: Option<Instant>,
    /// A core that has ended got it already, so no error may say that it was not sent.
    sent: bool,
}
impl Waiting {
    fn of(&self, label: &str, page: &str) -> bool {
        self.label == label && self.page == page
    }
    fn given_up(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now >= until)
    }
    fn fail(self, mut error: ErrorObject) -> Action {
        if self.sent {
            let then = error.english_detail;
            let detail = format!(
                "sent; core ended before answering; it may have been carried out; then {then}"
            );
            error = peer_gone(CORE, detail);
        }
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
    /// Whether the link has been up.
    was_up: bool,
    /// Why no core comes any more, once the guardian has said so.
    stays_off: Option<ErrorObject>,
    /// What the pages were last told of the link.
    told: Option<Envelope>,
    /// The last `engine.status` and `transport.stateChanged` of this connection. Core sends them only when they change, so
    /// a page that starts later gets them from here.
    engine: Option<Envelope>,
    transport: Option<Envelope>,
    /// Requests at core, by the generation of the connection and core's id.
    pending: BTreeMap<(u64, Id), Waiting>,
    /// The last Stop or Pause that went to core, with its params, unless a Play went after it. A Stop that is older than
    /// a Play must not be repeated.
    last_stop: Option<((u64, Id), Value)>,
    /// Messages that wait for the link, by when they came.
    held: Vec<Held>,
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
/// Whether the user wants to hear something after this request; None if it says nothing about that.
fn plays(method: &str, params: &Value) -> Option<bool> {
    match (method, params["op"].as_str()) {
        (TRANSPORT_COMMAND, Some("play")) => Some(true),
        (TRANSPORT_COMMAND, Some("stop" | "pause")) => Some(false),
        _ => None,
    }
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
/// Whether a message did not go out because the connection has ended. The news of that is on its way, so the message
/// waits for the next link, as one does that comes after the news.
fn has_ended(error: &ErrorObject) -> bool {
    error.code == IPC_PEER_GONE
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
            was_up: false,
            stays_off: None,
            told: None,
            engine: None,
            transport: None,
            pending: BTreeMap::new(),
            last_stop: None,
            held: Vec::new(),
            orphan_replies: 0,
            protocol_errors: 0,
            evicted: 0,
            dropped_methods: HashSet::new(),
            clock_logged: false,
            unreachable_logged: None,
        }
    }

    /// What a new page gets at its start: the state of the link, and while it is up what core has last said of audio.
    /// Without core nobody knows that.
    pub fn at_start(&self) -> Vec<Envelope> {
        let mut all = vec![self.core_link()];
        if matches!(self.link, Link::Up { .. }) {
            all.extend(self.engine.iter().chain(&self.transport).cloned());
        }
        all
    }
    fn core_link(&self) -> Envelope {
        let error = match &self.link {
            Link::Up { .. } => None,
            Link::Connecting { last, .. } => last.clone(),
            Link::Off { reason } => {
                Some(peer_gone(CORE, format!("no core is configured ({reason})")))
            }
            Link::Failed => Some(peer_gone(CORE, LINK_FAILED)),
        };
        let state = match &self.link {
            Link::Up { .. } => CoreLinkState::Up,
            _ if self.was_up || self.stays_off.is_some() => CoreLinkState::Away,
            _ => CoreLinkState::Starting,
        };
        Envelope::Notification {
            method: SHELL_CORE_LINK.into(),
            params: json!(CoreLink { state, error }),
        }
    }
    /// Tells every page what has changed of the link; an attempt that fails like the last one is no news.
    fn tell(&mut self, out: &mut Vec<Action>) {
        let message = self.core_link();
        if self.told.as_ref() != Some(&message) {
            self.told = Some(message.clone());
            out.push(Action::FanOut { message });
        }
    }
    /// Keeps what core says of audio. The status says nothing of the transport: when audio ends, core tells where that
    /// stands, and then no more until it changes.
    fn keep(&mut self, message: &Envelope) {
        match message {
            Envelope::Notification { method, .. } if method == ENGINE_STATUS => {
                self.engine = Some(message.clone());
            }
            Envelope::Notification { method, .. } if method == TRANSPORT_STATE_CHANGED => {
                self.transport = Some(message.clone());
            }
            _ => {}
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
                    until: Some(now + Duration::from_millis(HEARTBEAT_TIMEOUT_MS)),
                    sent: false,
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
            Link::Up { sender, .. } => match sender.notify(method, params).map_err(not_sent) {
                Ok(()) => return,
                Err(error) if has_ended(&error) => return self.held.push(held),
                Err(error) => {
                    let fields = json!({"view": label, "method": method, "error": error});
                    return out.push(log("core.notSent", fields));
                }
            },
            Link::Connecting {
                permanent: true,
                last: Some(error),
                ..
            } => error.clone(),
            Link::Connecting { .. } => return self.held.push(held),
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
                let sent = sender.request(id.clone(), &waiting.method, &params);
                match sent.map_err(not_sent) {
                    // The answer is taken on this thread too, so it cannot come before the entry.
                    Ok(()) => {
                        // Only a request that went out takes a place, so only then is the oldest given up for it.
                        if self.pending.len() >= PENDING_MAX {
                            self.evict_oldest(now, out);
                        }
                        let key = (generation, id);
                        match plays(&waiting.method, &params) {
                            Some(true) => self.last_stop = None,
                            Some(false) => self.last_stop = Some((key.clone(), params)),
                            None => {}
                        }
                        self.pending.insert(key, waiting);
                    }
                    Err(error) if has_ended(&error) => {
                        self.held.push(Held::Request(waiting, params))
                    }
                    Err(error) => out.push(waiting.fail(error)),
                }
            }
            Link::Connecting {
                permanent: true,
                last: Some(error),
                ..
            } => out.push(waiting.fail(error.clone())),
            Link::Connecting { .. } => self.held.push(Held::Request(waiting, params)),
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

    /// Gives up the messages that have waited for the link longer than CORE_AWAY_MS or that their page has given up.
    fn expire(&mut self, now: Instant, out: &mut Vec<Action>) {
        let cause = match &self.link {
            Link::Connecting { last: Some(e), .. } => format!(": {}", e.english_detail),
            _ => String::new(),
        };
        for held in self.held.extract_if(.., |held| held.over(now)) {
            let age = ms(now.duration_since(held.since()));
            let detail = format!("not sent: core was not reachable for {age} ms{cause}");
            held.fail(peer_gone(CORE, detail), out);
        }
    }

    /// A page has ended: its messages that wait for the link are given up, since no page would take their answers. A Stop
    /// or a Pause still goes to core, also later than the page would have waited, because nobody would hear that it was
    /// not carried out. One before the page's last Play does not: the Play is given up, and alone it would only silence
    /// what the user wanted to hear.
    pub fn page_ended(&mut self, label: &str, page: &str) -> Vec<Action> {
        let before = self.held.len();
        let is_play = |held: &Held| held.of(label, page) && held.plays() == Some(true);
        let last_play = self.held.iter().rposition(is_play);
        let mut place = 0;
        self.held.retain(|held| {
            let is_after = last_play.is_none_or(|play| place > play);
            place += 1;
            !held.of(label, page) || is_after && held.plays() == Some(false)
        });
        let dropped = before - self.held.len();
        let held = self.held.iter_mut().filter_map(|held| match held {
            Held::Request(waiting, _) => Some(waiting),
            Held::Notification { .. } => None,
        });
        for waiting in self.pending.values_mut().chain(held) {
            if waiting.of(label, page) {
                waiting.until = None;
            }
        }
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
                self.was_up = true;
                (self.engine, self.transport) = (None, None);
                self.tell(&mut out);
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
                // Core may have ended before audio got it. A second one changes at most the position, which goes back if
                // the user has moved it since. One that its page has given up is not repeated, because the user has heard
                // that it failed.
                let kept = self.last_stop.take().and_then(|(key, params)| {
                    self.pending.get(&key).filter(|w| !w.given_up(now))?;
                    Some((self.pending.remove(&key)?, params))
                });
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
                        "keptStop": kept.is_some(),
                        "orphanReplies": std::mem::take(&mut self.orphan_replies),
                        "protocolErrors": std::mem::take(&mut self.protocol_errors),
                        "evicted": std::mem::take(&mut self.evicted),
                    }),
                ));
                self.connecting(now, error, false, &mut out);
                let detail = format!(
                    "sent; core ended before answering ({reason}); it may have been carried out"
                );
                out.extend(
                    ended
                        .into_iter()
                        .map(|w| w.fail(peer_gone(CORE, detail.clone()))),
                );
                if let Some((waiting, params)) = kept {
                    let again = Waiting {
                        since: now,
                        sent: true,
                        ..waiting
                    };
                    // It came before what is held already.
                    self.held.insert(0, Held::Request(again, params));
                }
                self.give_up_held(&mut out);
            }
            LinkEvent::Down { .. } => {}
            LinkEvent::Unreachable {
                error,
                permanent,
                attempts,
            } => self.unreachable(now, error, permanent, attempts, &mut out),
            LinkEvent::Failed { message } => {
                out.push(log("core.linkFailed", json!({"message": message})));
                self.link = Link::Failed;
                self.tell(&mut out);
                let waiting = std::mem::take(&mut self.pending).into_values();
                out.extend(waiting.map(|w| w.fail(peer_gone(CORE, LINK_FAILED))));
                for held in std::mem::take(&mut self.held) {
                    held.fail(peer_gone(CORE, LINK_FAILED_NOT_SENT), &mut out);
                }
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
        self.connecting(since, Some(error), permanent, out);
        self.give_up_held(out);
    }

    /// The guardian says that no core comes any more, and why. The end of the link may come later, and a core that nobody
    /// could end may still answer: the pages hear of this once the link is not up.
    pub fn core_stays_off(&mut self, error: ErrorObject) -> Vec<Action> {
        let mut out = Vec::new();
        self.stays_off = Some(error);
        if let Link::Connecting { since, .. } = self.link {
            self.connecting(since, None, false, &mut out);
            self.give_up_held(&mut out);
        }
        out
    }

    /// The link is not up, for this cause. If core stays off, that is the cause, whatever the link meets.
    fn connecting(
        &mut self,
        since: Instant,
        last: Option<ErrorObject>,
        permanent: bool,
        out: &mut Vec<Action>,
    ) {
        self.link = Link::Connecting {
            since,
            last: self.stays_off.clone().or(last),
            permanent: permanent || self.stays_off.is_some(),
        };
        self.tell(out);
    }

    /// Gives up what waits for the link if the next attempt would meet the same cause.
    fn give_up_held(&mut self, out: &mut Vec<Action>) {
        if let Link::Connecting {
            permanent: true,
            last: Some(error),
            ..
        } = &self.link
        {
            for held in std::mem::take(&mut self.held) {
                held.fail(error.clone(), out);
            }
        }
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
                    let message = Envelope::Notification { method, params };
                    self.keep(&message);
                    out.push(Action::FanOut { message });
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
        fn request(&self, id: Id, method: &str, params: &Value) -> Result<(), SendError> {
            if let Some(error) = self.fail.borrow().clone() {
                return Err(error);
            }
            // Of a command, the test looks at what it does.
            self.sent.borrow_mut().push(match params["op"].as_str() {
                Some(op) => op.to_owned(),
                None => format!("{method} {id:?}"),
            });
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
        let later = now + Duration::from_millis(CORE_AWAY_MS - 1);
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
        let late = now + Duration::from_millis(CORE_AWAY_MS);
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

    fn command(id: i64, op: &str) -> Envelope {
        Envelope::Request {
            id: Id::Number(id),
            method: TRANSPORT_COMMAND.into(),
            params: json!({"seq": id, "op": op}),
        }
    }
    fn unreachable(error: ErrorObject, permanent: bool) -> LinkEvent<Fake> {
        LinkEvent::Unreachable {
            error,
            permanent,
            attempts: 1,
        }
    }
    fn missing() -> ErrorObject {
        utai_ipc::connection_failed(CORE, 2, "the pipe does not exist")
    }

    #[test]
    fn the_last_stop_or_pause_that_a_core_did_not_answer_goes_to_the_next_one_before_all_else() {
        // Each command with the window that sent it, those that fail with the core, and the one that is sent again.
        type Case = (
            &'static [(&'static str, &'static str)],
            &'static [&'static str],
            &'static [&'static str],
        );
        let cases: [Case; 10] = [
            (&[("main", "stop")], &[], &["stop"]),
            (&[("main", "pause")], &[], &["pause"]),
            (&[("main", "play")], &["main 0"], &[]),
            (
                &[("main", "play"), ("main", "stop")],
                &["main 0"],
                &["stop"],
            ),
            // The user wants to hear something again, and playback never begins by itself.
            (
                &[("main", "stop"), ("main", "play")],
                &["main 0", "main 1"],
                &[],
            ),
            (
                &[("main", "stop"), ("main", "pause")],
                &["main 0"],
                &["pause"],
            ),
            // These two say nothing about whether anything is heard.
            (
                &[("main", "stop"), ("main", "seek")],
                &["main 1"],
                &["stop"],
            ),
            (
                &[("main", "pause"), ("main", "setLoop")],
                &["main 1"],
                &["pause"],
            ),
            // The last one counts, whichever window it came from.
            (
                &[("w2", "stop"), ("main", "play")],
                &["w2 0", "main 1"],
                &[],
            ),
            (&[("w2", "play"), ("main", "stop")], &["w2 0"], &["stop"]),
        ];
        for (commands, failed, kept) in cases {
            let now = Instant::now();
            let (mut relay, fake) = connected(now);
            for (n, (label, op)) in commands.iter().enumerate() {
                relay.on_page(now, label, "p", command(n as i64, op));
            }
            let out = relay.on_link_event(now, down(1));
            let gone = |each: &&str| {
                let (label, n) = each.split_once(' ').unwrap();
                format!("{label} p Number({n}) IPC_PEER_GONE")
            };
            let expected: Vec<_> = failed.iter().map(gone).collect();
            assert_eq!(answers(&out), expected, "{commands:?}");
            let Some(Action::Log { fields, .. }) = out.first() else {
                panic!("{out:?}")
            };
            assert_eq!(fields["keptStop"], !kept.is_empty(), "{commands:?}");
            assert_eq!(fields["failedRequests"], failed.len(), "{commands:?}");
            // What the user presses now comes behind it.
            relay.on_page(now, "main", "p", command(9, "play"));
            fake.sent.borrow_mut().clear();
            relay.on_link_event(now, up(2, &fake));
            assert_eq!(*fake.sent.borrow(), [kept, &["play"]].concat());
        }
    }

    #[test]
    fn a_stop_that_was_answered_or_is_older_than_a_play_is_not_repeated() {
        let now = Instant::now();
        let (mut relay, _) = connected(now);
        relay.on_page(now, "main:1", "p1", command(1, "stop"));
        relay.on_link_event(now, response(1, 1));
        assert!(answers(&relay.on_link_event(now, down(1))).is_empty());
        assert!(relay.held.is_empty());
        // Ids start again at 1 on each connection, so another request now has the id of the Stop.
        let next = Fake::default();
        relay.on_link_event(now, up(2, &next));
        relay.on_page(now, "main:1", "p1", request(2, TASK_LIST));
        let out = relay.on_link_event(now, down(2));
        assert_eq!(answers(&out), ["main:1 p1 Number(2) IPC_PEER_GONE"]);
        relay.on_link_event(now, up(3, &next));
        assert_eq!(*next.sent.borrow(), ["task.list Number(1)"]);

        // Core has answered the Play, but not the Stop before it.
        let (mut relay, _) = connected(now);
        relay.on_page(now, "main:1", "p1", command(1, "stop"));
        relay.on_page(now, "main:1", "p1", command(2, "play"));
        relay.on_link_event(now, response(1, 2));
        let out = relay.on_link_event(now, down(1));
        assert_eq!(answers(&out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
        assert!(relay.held.is_empty());

        // One that did not go out changes nothing.
        for op in ["play", "pause"] {
            let (mut relay, fake) = connected(now);
            relay.on_page(now, "main:1", "p1", command(1, "stop"));
            *fake.fail.borrow_mut() = Some(SendError::NoRoom);
            relay.on_page(now, "main:1", "p1", command(2, op));
            assert!(answers(&relay.on_link_event(now, down(1))).is_empty());
            let next = Fake::default();
            relay.on_link_event(now, up(2, &next));
            assert_eq!(*next.sent.borrow(), ["stop"], "{op}");
        }
    }

    #[test]
    fn a_kept_stop_waits_anew_and_its_error_never_says_that_it_was_not_sent() {
        let now = Instant::now();
        let at = |ms: u64| now + Duration::from_millis(ms);
        // Core ended 3 s after the press.
        let kept = || {
            let (mut relay, fake) = connected(now);
            relay.on_page(now, "main:1", "p1", command(1, "stop"));
            relay.on_link_event(at(3000), down(1));
            (relay, fake)
        };
        let told = |out: &[Action], then: &str| {
            assert_eq!(answers(out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
            let detail = detail(out);
            let start = "sent; core ended before answering; it may have been carried out; then ";
            assert_eq!(detail.strip_prefix(start), Some(then), "{detail}");
        };
        let in_time = at(3000 + CORE_AWAY_MS - 1);
        let too_late = at(3000 + CORE_AWAY_MS);

        let (mut relay, fake) = kept();
        assert!(relay.on_link_event(in_time, LinkEvent::Tick).is_empty());
        relay.on_link_event(in_time, up(2, &fake));
        assert_eq!(*fake.sent.borrow(), ["stop", "stop"]);
        let out = relay.on_link_event(in_time, response(2, 2));
        assert_eq!(answers(&out), ["main:1 p1 Number(1) ok"]);

        // The core that comes too late does not get it, because the user has heard that it failed.
        let (mut relay, fake) = kept();
        let out = relay.on_link_event(too_late, up(2, &fake));
        told(&out, "not sent: core was not reachable for 5000 ms");
        assert_eq!(*fake.sent.borrow(), ["stop"]);

        let (mut relay, _) = kept();
        let mut refused = utai_ipc::malformed(CORE, "major version 1 is not 0");
        refused.code = PROTOCOL_VERSION_MISMATCH.into();
        let out = relay.on_link_event(in_time, unreachable(refused, true));
        told(&out, "major version 1 is not 0");

        let (mut relay, _) = kept();
        let message = "boom".into();
        let out = relay.on_link_event(in_time, LinkEvent::Failed { message });
        told(&out, LINK_FAILED_NOT_SENT);

        let (mut relay, fake) = kept();
        *fake.fail.borrow_mut() = Some(SendError::NoRoom);
        let out = relay.on_link_event(in_time, up(2, &fake));
        told(&out, "not sent: the queue to core had no room");
    }

    #[test]
    fn a_stop_that_its_page_has_given_up_is_not_repeated_because_the_user_has_heard_that_it_failed()
    {
        let now = Instant::now();
        let at = |ms: u64| now + Duration::from_millis(ms);
        let given_up = at(HEARTBEAT_TIMEOUT_MS);
        let pressed = || {
            let (mut relay, fake) = connected(now);
            relay.on_page(now, "main:1", "p1", command(1, "stop"));
            (relay, fake)
        };
        // Core ends just before that: the Stop waits no longer than its page does.
        let (mut relay, _) = pressed();
        relay.on_link_event(at(HEARTBEAT_TIMEOUT_MS - 3000), down(1));
        let before = at(HEARTBEAT_TIMEOUT_MS - 1);
        assert!(relay.on_link_event(before, LinkEvent::Tick).is_empty());
        let next = Fake::default();
        let out = relay.on_link_event(given_up, up(2, &next));
        assert_eq!(answers(&out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
        let end = "; then not sent: core was not reachable for 3000 ms";
        assert!(detail(&out).ends_with(end), "{out:?}");
        assert!(next.sent.borrow().is_empty());

        // Core hangs until the page has given the Stop up.
        let (mut relay, _) = pressed();
        let out = relay.on_link_event(given_up, down(1));
        assert_eq!(answers(&out), ["main:1 p1 Number(1) IPC_PEER_GONE"]);
        let Some(Action::Log { fields, .. }) = out.first() else {
            panic!("{out:?}")
        };
        assert_eq!(fields["failedRequests"], 1);
        assert_eq!(fields["keptStop"], false);
        relay.on_link_event(given_up, up(2, &next));
        assert!(next.sent.borrow().is_empty());

        // One core after the other ends: the limit is that of the press.
        let (mut relay, fake) = pressed();
        for n in 1..=4 {
            relay.on_link_event(at(n * 3000), down(n));
            relay.on_link_event(at(n * 3000), up(n + 1, &fake));
        }
        assert_eq!(*fake.sent.borrow(), ["stop"; 4]);
    }

    #[test]
    fn a_stop_is_kept_again_when_the_next_core_ends_too_unless_a_play_came_after_it() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        relay.on_page(now, "main:1", "p1", command(1, "stop"));
        for generation in 1..4 {
            assert!(answers(&relay.on_link_event(now, down(generation))).is_empty());
            relay.on_link_event(now, up(generation + 1, &fake));
        }
        assert_eq!(*fake.sent.borrow(), ["stop"; 4]);
        relay.on_page(now, "main:1", "p1", command(2, "play"));
        let out = relay.on_link_event(now, down(4));
        let both = [1, 2].map(|id| format!("main:1 p1 Number({id}) IPC_PEER_GONE"));
        assert_eq!(answers(&out), both);
        assert!(relay.held.is_empty());
    }

    #[test]
    fn a_stop_is_carried_out_also_when_its_page_has_ended() {
        let now = Instant::now();
        let fake = Fake::default();
        let mut relay = Relay::new(now, None);
        for (n, op) in (0..).zip(["stop", "play", "pause", "seek", "stop"]) {
            relay.on_page(now, "main:1", "p1", command(n, op));
        }
        // The Stop before the Play goes with it: the user wanted to hear something then.
        let out = relay.page_ended("main:1", "p1");
        let Some(Action::Log { fields, .. }) = out.first() else {
            panic!("{out:?}")
        };
        assert_eq!(fields["count"], 3);
        assert!(relay.page_ended("main:1", "p1").is_empty());
        relay.on_link_event(now, up(1, &fake));
        assert_eq!(*fake.sent.borrow(), ["pause", "stop"]);
        // Core ends while it has the Stop, and after the page would have given it up. The caller drops the answer, which
        // is for a page that is gone.
        let late = now + Duration::from_millis(HEARTBEAT_TIMEOUT_MS);
        relay.on_link_event(late, down(1));
        assert!(relay.page_ended("main:1", "p1").is_empty());
        let in_time = late + Duration::from_millis(CORE_AWAY_MS - 1);
        relay.on_link_event(in_time, up(2, &fake));
        assert_eq!(*fake.sent.borrow(), ["pause", "stop", "stop"]);
        let out = relay.on_link_event(in_time, response(2, 3));
        assert_eq!(answers(&out), ["main:1 p1 Number(4) ok"]);
    }

    #[test]
    fn the_end_of_a_page_counts_for_its_own_stops_and_plays_also_for_a_stop_that_core_has() {
        let now = Instant::now();
        // What is sent after the main window has pressed Stop, core has ended and the page of the main window too.
        for (label, op, sent) in [
            ("main:1", "play", &[][..]),
            ("main:1", "seek", &["stop"]),
            ("w2:1", "play", &["stop", "play"]),
        ] {
            let (mut relay, _) = connected(now);
            relay.on_page(now, "main:1", "p1", command(1, "stop"));
            relay.on_link_event(now, down(1));
            relay.on_page(now, label, "p1", command(2, op));
            relay.page_ended("main:1", "p1");
            let next = Fake::default();
            relay.on_link_event(now, up(2, &next));
            assert_eq!(*next.sent.borrow(), sent, "{label} {op}");
        }

        // The page ends while core has its Stop and hangs. Nobody has heard that the Stop failed.
        let (mut relay, fake) = connected(now);
        relay.on_page(now, "main:1", "p1", command(1, "stop"));
        assert!(relay.page_ended("main:1", "p1").is_empty());
        let late = now + Duration::from_millis(HEARTBEAT_TIMEOUT_MS + 5000);
        relay.on_link_event(late, down(1));
        relay.on_link_event(late, up(2, &fake));
        assert_eq!(*fake.sent.borrow(), ["stop", "stop"]);
    }

    #[test]
    fn a_message_that_meets_the_end_of_the_connection_waits_for_the_next_one_in_its_place() {
        let now = Instant::now();
        let at = |ms: u64| now + Duration::from_millis(ms);
        let ended = "not sent: the connection to core has ended (the peer closed the pipe)";
        for error in [SendError::Closed, SendError::Error(peer_gone(CORE, ended))] {
            let (mut relay, fake) = connected(now);
            relay.on_page(now, "main:1", "p1", command(1, "stop"));
            // The connection has ended, but the relay has not heard of it yet.
            *fake.fail.borrow_mut() = Some(error);
            for message in [
                command(2, "play"),
                notification(PREVIEW_STOP),
                command(3, "pause"),
            ] {
                assert!(relay.on_page(at(1), "main:1", "p1", message).is_empty());
            }
            assert_eq!(words(&relay.on_link_event(at(3), down(1))), LOST);
            // The next core ends at once too. Each message is there once, and all wait as long as if core had been away.
            relay.on_link_event(at(4), up(2, &fake));
            assert_eq!(words(&relay.on_link_event(at(4), down(2))), LOST);
            let next = Fake::default();
            relay.on_link_event(at(CORE_AWAY_MS), up(3, &next));
            assert_eq!(
                *next.sent.borrow(),
                ["stop", "play", "preview.stop", "pause"]
            );
        }

        // It is given up as any other that waits, before a kept Stop in front of it, which waits anew.
        let pressed = || {
            let (mut relay, fake) = connected(now);
            relay.on_page(now, "main:1", "p1", command(1, "stop"));
            *fake.fail.borrow_mut() = Some(SendError::Closed);
            relay.on_page(at(1), "main:1", "p1", request(2, TASK_LIST));
            relay
        };
        let mut relay = pressed();
        relay.on_link_event(at(3), down(1));
        for (ms, id) in [(1, 2), (3, 1)] {
            let out = relay.on_link_event(at(CORE_AWAY_MS + ms), LinkEvent::Tick);
            assert_eq!(
                answers(&out),
                [format!("main:1 p1 Number({id}) IPC_PEER_GONE")]
            );
        }
        // And with the link when that fails for good.
        let message = "boom".into();
        let out = pressed().on_link_event(at(3), LinkEvent::Failed { message });
        let both = [1, 2].map(|id| format!("main:1 p1 Number({id}) IPC_PEER_GONE"));
        assert_eq!(answers(&out), both);
        assert_eq!(detail(&out[3..]), LINK_FAILED_NOT_SENT);
    }

    #[test]
    fn the_pages_hear_of_the_link_after_the_line_about_it_and_before_their_answers() {
        let now = Instant::now();
        let gone = "main:1 p1 Number(1) IPC_PEER_GONE";
        let hold = || {
            let mut relay = Relay::<Fake>::new(now, None);
            relay.on_page(now, "main:1", "p1", request(1, TASK_LIST));
            relay
        };
        let full = Fake::default();
        *full.fail.borrow_mut() = Some(SendError::NoRoom);
        assert_eq!(
            words(&hold().on_link_event(now, up(1, &full))),
            [
                "core.connected",
                "link up",
                "main:1 p1 Number(1) IPC_TIMEOUT"
            ]
        );
        assert_eq!(
            words(&hold().on_link_event(now, unreachable(missing(), true))),
            [
                "core.unreachable",
                "link starting IPC_CONNECTION_FAILED",
                "main:1 p1 Number(1) IPC_CONNECTION_FAILED"
            ]
        );
        let failed = || LinkEvent::Failed {
            message: "boom".into(),
        };
        assert_eq!(
            words(&hold().on_link_event(now, failed())),
            ["core.linkFailed", "link starting IPC_PEER_GONE", gone]
        );
        let at_core = || {
            let (mut relay, _) = connected(now);
            relay.on_page(now, "main:1", "p1", request(1, TASK_LIST));
            relay
        };
        assert_eq!(
            words(&at_core().on_link_event(now, down(1))),
            [&LOST[..], &[gone]].concat()
        );
        assert_eq!(
            words(&at_core().on_link_event(now, failed())),
            ["core.linkFailed", "link away IPC_PEER_GONE", gone]
        );
    }

    /// What a message says of the link: the state and the code of the error.
    fn link_of(message: &Envelope) -> String {
        let Envelope::Notification { method, params } = message else {
            panic!("{message:?}")
        };
        assert_eq!(method, SHELL_CORE_LINK);
        let link: CoreLink = serde_json::from_value(params.clone()).unwrap();
        let error = link.error.map(|error| format!(" {}", error.code));
        let state = params["state"].as_str().unwrap();
        format!("{state}{}", error.unwrap_or_default())
    }
    fn links(actions: &[Action]) -> Vec<String> {
        let messages = actions.iter().filter_map(|action| match action {
            Action::FanOut { message } => Some(link_of(message)),
            _ => None,
        });
        messages.collect()
    }
    /// All actions in their order: a line by its name, what every page hears of the link, and an answer as above.
    fn words(actions: &[Action]) -> Vec<String> {
        let word = |action: &Action| match action {
            Action::Log { name, .. } => (*name).to_owned(),
            Action::FanOut { message } => format!("link {}", link_of(message)),
            answer => answers(std::slice::from_ref(answer)).concat(),
        };
        actions.iter().map(word).collect()
    }
    /// What the end of a connection gives when no request fails with it.
    const LOST: [&str; 2] = ["core.lost", "link away"];

    #[test]
    fn every_page_hears_of_the_link_and_it_is_away_only_after_it_was_up() {
        let now = Instant::now();
        let fake = Fake::default();
        let mut relay = Relay::new(now, None);
        let refused = || utai_ipc::connection_failed(CORE, 5, "access denied");
        let failed = || LinkEvent::Failed {
            message: "boom".into(),
        };
        assert_eq!(link_of(&relay.core_link()), "starting");
        relay.on_page(now, "main:1", "p1", request(1, TASK_LIST));
        let mut step = |event: LinkEvent<Fake>, all: &[&str], new: &str| {
            let out = relay.on_link_event(now, event);
            assert_eq!(links(&out), all);
            // A page that starts now hears the same.
            assert_eq!(link_of(&relay.core_link()), new);
        };
        let missed = "IPC_CONNECTION_FAILED";
        let (starting, away) = (&*format!("starting {missed}"), &*format!("away {missed}"));
        step(LinkEvent::Tick, &[], "starting");
        step(unreachable(missing(), false), &[starting], starting);
        step(unreachable(missing(), false), &[], starting);
        step(up(1, &fake), &["up"], "up");
        step(down(1), &["away"], "away");
        step(unreachable(missing(), false), &[away], away);
        step(unreachable(missing(), false), &[], away);
        step(unreachable(refused(), true), &[away], away);
        step(up(2, &fake), &["up"], "up");
        step(failed(), &["away IPC_PEER_GONE"], "away IPC_PEER_GONE");

        let mut relay = Relay::<Fake>::new(now, None);
        let out = relay.on_link_event(now, failed());
        assert_eq!(links(&out), ["starting IPC_PEER_GONE"]);
        let relay = Relay::<Fake>::new(now, Some("UTAI_RUN_ID is not set".into()));
        let message = relay.core_link();
        assert_eq!(link_of(&message), "starting IPC_PEER_GONE");
        let Envelope::Notification { params, .. } = message else {
            unreachable!()
        };
        let detail = &params["error"]["englishDetail"];
        assert_eq!(detail, "no core is configured (UTAI_RUN_ID is not set)");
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
        let later = now + Duration::from_millis(CORE_AWAY_MS - 1);
        assert!(answers(&relay.on_link_event(later, LinkEvent::Tick)).is_empty());
        let out = relay.on_link_event(now + Duration::from_millis(CORE_AWAY_MS), LinkEvent::Tick);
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
    fn when_core_stays_off_the_pages_hear_why_and_nothing_waits_for_the_next_one() {
        let now = Instant::now();
        let off = || ErrorObject {
            code: "PROC_STAYS_OFF".into(),
            english_detail: "core stays off".into(),
            ..peer_gone(CORE, "")
        };
        let news = "link away PROC_STAYS_OFF";
        let refused = "main:1 p1 Number(3) PROC_STAYS_OFF";
        let asks = |relay: &mut Relay<Fake>| {
            words(&relay.on_page(now, "main:1", "p1", request(3, TASK_LIST)))
        };

        // The guardian can say it before the link has ended. The Stop would have waited for the next core.
        let (mut relay, fake) = connected(now);
        relay.on_page(now, "main:1", "p1", command(1, "stop"));
        assert_eq!(relay.core_stays_off(off()), []);
        assert_eq!(link_of(&relay.core_link()), "up");
        let lost = relay.on_link_event(now, down(1));
        let gone = "main:1 p1 Number(1) IPC_PEER_GONE";
        assert_eq!(words(&lost), ["core.lost", news, gone]);
        assert!(detail(&lost).ends_with("then core stays off"), "{lost:?}");
        // What the link meets from then on is no news, and a page that starts now hears the same.
        let missed = relay.on_link_event(now, unreachable(missing(), false));
        assert_eq!(words(&missed), ["core.unreachable"]);
        assert_eq!(link_of(&relay.core_link()), "away PROC_STAYS_OFF");
        assert_eq!(asks(&mut relay), [refused]);
        // A core that nobody could end may answer after all.
        assert_eq!(links(&relay.on_link_event(now, up(2, &fake))), ["up"]);
        assert_eq!(asks(&mut relay), [""; 0]);
        let gone = "main:1 p1 Number(3) IPC_PEER_GONE";
        let lost = relay.on_link_event(now, down(2));
        assert_eq!(words(&lost), ["core.lost", news, gone]);

        // Or after it, or to a shell that has never seen a core.
        let (mut seen, _) = connected(now);
        seen.on_link_event(now, down(1));
        for mut relay in [seen, Relay::new(now, None)] {
            assert_eq!(asks(&mut relay), [""; 0]);
            assert_eq!(words(&relay.core_stays_off(off())), [news, refused]);
            assert_eq!(asks(&mut relay), [refused]);
        }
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
        assert!(relay.held.is_empty());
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
    fn a_page_that_starts_later_hears_what_core_last_said_of_audio_and_nothing_old() {
        let now = Instant::now();
        let (mut relay, fake) = connected(now);
        let mut say = |event: LinkEvent<Fake>, all: &[&str]| {
            relay.on_link_event(now, event);
            // Each message by its name without the subsystem, and what it says.
            let words: Vec<_> = relay
                .at_start()
                .iter()
                .map(|message| match message {
                    Envelope::Notification { method, params } => {
                        let state = params["state"].as_str().unwrap();
                        let epoch = params["epoch"].as_u64();
                        let epoch = epoch.map(|epoch| format!(" {epoch}")).unwrap_or_default();
                        format!("{} {state}{epoch}", method.split('.').nth(1).unwrap())
                    }
                    other => panic!("{other:?}"),
                })
                .collect();
            assert_eq!(words, all);
        };
        let from = |generation, method: &str, params: Value| LinkEvent::Core {
            generation,
            event: Event::Message(Envelope::Notification {
                method: method.into(),
                params,
            }),
        };
        let engine = |state: &str| from(1, ENGINE_STATUS, json!({"state": state}));
        let running = |epoch: u32| {
            from(
                1,
                ENGINE_STATUS,
                json!({"state": "running", "epoch": epoch}),
            )
        };
        let transport = |generation, state: &str, epoch: u32| {
            let params = json!({"seq": 1, "state": state, "frame": 0, "epoch": epoch, "stops": 0});
            from(generation, TRANSPORT_STATE_CHANGED, params)
        };
        say(LinkEvent::Tick, &["coreLink up"]);
        say(running(1), &["coreLink up", "status running 1"]);
        let playing = ["coreLink up", "status running 1", "stateChanged playing 1"];
        say(transport(1, "playing", 1), &playing);
        say(from(1, DOC_CHANGED, json!({"revision": 1})), &playing);
        let stopped = ["coreLink up", "status running 1", "stateChanged stopped 1"];
        say(transport(1, "stopped", 1), &stopped);
        // An error of a load says nothing about the transport.
        say(running(1), &stopped);
        // No other status does either. After an end of audio core says once where the transport stands, and that is so until
        // it says another, also while audio stays off and when the next one runs.
        let (away, paused) = ("status restarting", "stateChanged paused 1");
        say(engine("restarting"), &["coreLink up", away, stopped[2]]);
        say(transport(1, "paused", 1), &["coreLink up", away, paused]);
        say(engine("down"), &["coreLink up", "status down", paused]);
        say(running(2), &["coreLink up", "status running 2", paused]);
        let next = ["coreLink up", "status running 2", "stateChanged playing 2"];
        say(transport(1, "playing", 2), &next);
        // Without core nobody knows it, and the next core tells it anew.
        say(down(1), &["coreLink away"]);
        say(up(2, &fake), &["coreLink up"]);
        say(transport(1, "playing", 2), &["coreLink up"]);
        say(
            transport(2, "paused", 3),
            &["coreLink up", "stateChanged paused 3"],
        );
        let failed = LinkEvent::Failed {
            message: "boom".into(),
        };
        say(failed, &["coreLink away"]);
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
