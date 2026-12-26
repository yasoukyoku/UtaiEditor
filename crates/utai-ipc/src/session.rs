// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::{
    check_error, coded,
    envelope::{self, Envelope, Id},
    framing::{Decoder, Frame},
    malformed, message_too_large, timeout,
};
use std::collections::{BTreeMap, BTreeSet};
use utai_protocol::{
    constants,
    methods::{self, Method},
    types::{ErrorObject, Hello, HelloResult, MethodStats, SessionStatsResult},
};
pub trait Clock {
    fn now_ms(&self) -> u64;
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeState {
    Waiting,
    Ready,
    Refused,
    TimedOut,
}
#[derive(Debug, Clone)]
pub struct Negotiated {
    pub minor: u16,
    pub max_message_bytes: u32,
    pub capabilities: BTreeSet<String>,
    pub missing: Vec<ErrorObject>,
}
pub struct Handshake<C: Clock> {
    clock: C,
    started: u64,
    /// The 5 seconds, unless a connection has other options.
    pub(crate) limit_ms: u64,
    local: Hello,
    required: BTreeSet<String>,
    peer_role: String,
    pub state: HandshakeState,
}
impl<C: Clock> Handshake<C> {
    /// The 5-second limit counts from the clock's current reading.
    pub fn new(
        clock: C,
        local: Hello,
        required: impl IntoIterator<Item = String>,
        expected_peer: Option<&str>,
    ) -> Self {
        let started = clock.now_ms();
        Self::started_at(clock, started, local, required, expected_peer)
    }
    /// The 5-second limit counts from `started`, an earlier reading of `clock`, such as the
    /// moment the stream was created. A start later than the clock's current reading counts
    /// as now.
    pub fn started_at(
        clock: C,
        started: u64,
        local: Hello,
        required: impl IntoIterator<Item = String>,
        expected_peer: Option<&str>,
    ) -> Self {
        let started = started.min(clock.now_ms());
        Self {
            clock,
            started,
            limit_ms: constants::HANDSHAKE_TIMEOUT_MS,
            local,
            required: required.into_iter().collect(),
            peer_role: expected_peer.unwrap_or("unknown").into(),
            state: HandshakeState::Waiting,
        }
    }
    pub fn poll(&mut self) -> Result<(), ErrorObject> {
        if self.state == HandshakeState::Waiting
            && self.clock.now_ms().saturating_sub(self.started) >= self.limit_ms
        {
            self.state = HandshakeState::TimedOut;
            return Err(timeout(
                &self.peer_role,
                self.limit_ms,
                "session handshake deadline exceeded",
            ));
        }
        if self.state == HandshakeState::TimedOut {
            return Err(timeout(
                &self.peer_role,
                self.limit_ms,
                "session handshake timed out",
            ));
        }
        Ok(())
    }
    fn prepare(&mut self, peer: &Hello) -> Result<Negotiated, ErrorObject> {
        if self.state != HandshakeState::Waiting {
            return Err(malformed(&self.local.role.0, "handshake already completed"));
        }
        utai_protocol::runtime::encode("Hello", peer)
            .map_err(|e| malformed(&self.peer_role, e.detail))?;
        self.peer_role = peer.role.0.clone();
        utai_protocol::runtime::encode("Hello", &self.local)
            .map_err(|e| malformed(&self.local.role.0, e.detail))?;
        if self.local.protocol.major != peer.protocol.major {
            self.state = HandshakeState::Refused;
            let e = coded(
                constants::PROTOCOL_VERSION_MISMATCH,
                "peer uses a different major protocol version",
                [
                    ("component", peer.role.0.clone().into()),
                    (
                        "expected_version",
                        self.local.protocol.major.to_string().into(),
                    ),
                    ("actual_version", peer.protocol.major.to_string().into()),
                ],
            );
            return Err(e);
        }
        let peer_caps: BTreeSet<_> = peer.capabilities.iter().cloned().collect();
        let capabilities = self
            .local
            .capabilities
            .iter()
            .filter(|c| peer_caps.contains(*c))
            .cloned()
            .collect();
        let missing = self
            .required
            .difference(&peer_caps)
            .map(|cap| {
                coded(
                    constants::PROTOCOL_CAPABILITY_MISSING,
                    "peer lacks a required capability",
                    [
                        ("component", peer.role.0.clone().into()),
                        ("capability", cap.clone().into()),
                    ],
                )
            })
            .collect();
        Ok(Negotiated {
            minor: self.local.protocol.minor.min(peer.protocol.minor),
            max_message_bytes: self.local.max_message_bytes.min(peer.max_message_bytes),
            capabilities,
            missing,
        })
    }
    pub fn receive(&mut self, peer: &Hello) -> Result<Negotiated, ErrorObject> {
        let negotiated = self.prepare(peer)?;
        self.poll()?;
        self.state = HandshakeState::Ready;
        Ok(negotiated)
    }
    pub fn receive_result(&mut self, peer: &HelloResult) -> Result<Negotiated, ErrorObject> {
        let bytes = utai_protocol::runtime::encode("HelloResult", peer)
            .map_err(|e| malformed(&self.peer_role, e.detail))?;
        let (peer, _) = utai_protocol::runtime::decode::<Hello>("Hello", &bytes)
            .map_err(|e| malformed(&self.peer_role, e.detail))?;
        self.receive(&peer)
    }
    pub fn request(&mut self, id: Id) -> Result<Envelope, ErrorObject> {
        self.poll()?;
        if self.state != HandshakeState::Waiting {
            return Err(malformed(&self.local.role.0, "handshake already completed"));
        }
        envelope::request::<methods::SessionHelloMethod>(id, &self.local, &self.local.role.0)
    }
    pub fn answer(
        &mut self,
        request: &Envelope,
        run_id: String,
    ) -> Result<(Envelope, Negotiated), ErrorObject> {
        self.answer_checked(request, run_id, |_| Ok(()))
    }
    /// The check runs synchronously and must return promptly. It cannot be interrupted;
    /// closing a runner waits for it even beyond the normal close limit.
    pub fn answer_checked(
        &mut self,
        request: &Envelope,
        run_id: String,
        check: impl FnOnce(&Hello) -> Result<(), ErrorObject>,
    ) -> Result<(Envelope, Negotiated), ErrorObject> {
        let peer = envelope::typed_params::<methods::SessionHelloMethod>(request, &self.peer_role)?;
        let id = if let Envelope::Request { id, .. } = request {
            id.clone()
        } else {
            return Err(malformed(&self.peer_role, "handshake requires request"));
        };
        let negotiated = self.prepare(&peer)?;
        let checked = check(&peer);
        self.poll()?;
        if let Err(error) = checked {
            self.state = HandshakeState::Refused;
            return Err(error);
        }
        let mut value = serde_json::to_value(&self.local)
            .map_err(|e| malformed(&self.local.role.0, e.to_string()))?;
        value["runId"] = run_id.into();
        let result: HelloResult = serde_json::from_value(value)
            .map_err(|e| malformed(&self.local.role.0, e.to_string()))?;
        let response =
            envelope::response::<methods::SessionHelloMethod>(id, &result, &self.local.role.0)?;
        self.poll()?;
        self.state = HandshakeState::Ready;
        Ok((response, negotiated))
    }
}
/// The most unknown method names that an endpoint keeps by name: as rows of its statistics, and to set the `first` flag
/// of Event::UnknownNotification once per name. A peer of a newer minor version uses a handful of methods that this
/// side does not know; a peer that sends more names than this cannot make the endpoint keep them.
pub const MAX_UNKNOWN_METHODS: usize = 32;
/// The longest unknown method name, in UTF-8 bytes, that an endpoint keeps by name; generated names are far shorter.
pub const MAX_METHOD_NAME_BYTES: usize = 128;
/// The statistics row of messages without a usable method name. Its brackets keep it apart from every method name.
pub const PROTOCOL_ROW: &str = "<protocol>";
/// The statistics row of the unknown methods whose names are not kept: names longer than MAX_METHOD_NAME_BYTES, names
/// that begin with '<', and every new name once MAX_UNKNOWN_METHODS unknown names have rows.
pub const UNKNOWN_ROW: &str = "<unknown>";
/// Message counters per method, as session.stats reports them.
///
/// Generated methods and the unknown names that are kept (see MAX_UNKNOWN_METHODS) have rows of their own; the rest
/// is counted in the collective rows PROTOCOL_ROW and UNKNOWN_ROW, so a peer cannot make the table grow without bound.
pub struct Stats {
    since_qpc: i64,
    incoming_messages: u64,
    by_method: BTreeMap<String, MethodStats>,
    unknown_rows: usize,
}
impl Stats {
    pub fn new(since_qpc: i64) -> Self {
        Self {
            since_qpc,
            incoming_messages: 0,
            by_method: BTreeMap::new(),
            unknown_rows: 0,
        }
    }
    /// Counts one message of `bytes` body bytes in the row of `method` (see Stats for the rows).
    pub fn record(&mut self, method: &str, incoming: bool, bytes: usize) {
        let row = if self.by_method.contains_key(method)
            || method == PROTOCOL_ROW
            || methods::lookup(method).is_some()
        {
            method
        } else if method.len() <= MAX_METHOD_NAME_BYTES
            && !method.starts_with('<')
            && self.unknown_rows < MAX_UNKNOWN_METHODS
        {
            self.unknown_rows += 1;
            method
        } else {
            UNKNOWN_ROW
        };
        if !self.by_method.contains_key(row) {
            self.by_method.insert(
                row.into(),
                MethodStats {
                    msgs_in: 0,
                    bytes_in: 0,
                    msgs_out: 0,
                    bytes_out: 0,
                    max_bytes: 0,
                },
            );
        }
        let s = self.by_method.get_mut(row).expect("row inserted above");
        let bytes = bytes as u64;
        if incoming {
            self.incoming_messages += 1;
            s.msgs_in += 1;
            s.bytes_in += bytes;
        } else {
            s.msgs_out += 1;
            s.bytes_out += bytes;
        }
        s.max_bytes = s.max_bytes.max(bytes);
    }
    pub fn result(&self) -> SessionStatsResult {
        SessionStatsResult {
            since_qpc: self.since_qpc,
            by_method: self.by_method.clone(),
        }
    }
}
/// What a received frame produced.
#[derive(Debug, Clone)]
pub enum Event {
    /// A valid message for the host: a request, a notification, or the answer to one of its own requests.
    Message(Envelope),
    /// A binary clock record.
    Clock([u8; 128]),
    /// An automatic answer to send back with Endpoint::send_reply: a session.stats result, the error response to an
    /// unknown method or a refused request, or a protocol-error notice.
    Reply(Envelope),
    /// A diagnostic for the host. A message that caused one is not delivered.
    ProtocolError(ErrorObject),
    /// A notification of a method that is not generated. `first` is true for the first notification of each name that
    /// the endpoint keeps (see MAX_UNKNOWN_METHODS), and once more for the first notification whose name it does not
    /// keep; it is false for all others. A host that logs those with `first` set logs a bounded number of lines and
    /// still learns that a peer sends more unknown names than are kept.
    UnknownNotification { method: String, first: bool },
}
/// One side of a session's messages, without transport or threads.
///
/// The peer's role is the expected one, or `unknown`, until the endpoint takes the stated role over. Only the first
/// frame it decodes can give the peer its role, as only that frame can complete a handshake: a valid session.hello
/// request on a side that has not sent its own hello, or the result of its own hello. The role is taken over also when
/// the major version is then refused, so that the errors of later frames name it however the bytes are split. Any other
/// valid session.hello request whose id is not open already is answered with -32600 and an IPC_FRAME_MALFORMED that
/// names the peer, which also comes as a ProtocolError, and is not delivered as a message. A hello with invalid params
/// gets the -32602 of any invalid request, and one whose id is open gets only the duplicate-id diagnostic.
pub struct Endpoint {
    decoder: Decoder,
    max: usize,
    local_role: String,
    peer_role: String,
    first_frame_done: bool,
    pending: BTreeMap<Id, String>,
    incoming: BTreeMap<Id, String>,
    unknown: BTreeSet<String>,
    unknown_overflow: bool,
    pub unknown_fields: u64,
    pub stats: Stats,
    pub uncounted_frames: u64,
    pub uncounted_bytes: u64,
}
impl Endpoint {
    pub fn new(max: usize, since_qpc: i64, local_role: &str, expected_peer: Option<&str>) -> Self {
        Self {
            decoder: Decoder::new(max, expected_peer.unwrap_or("unknown")),
            local_role: local_role.into(),
            peer_role: expected_peer.unwrap_or("unknown").into(),
            first_frame_done: false,
            max,
            pending: BTreeMap::new(),
            incoming: BTreeMap::new(),
            unknown: BTreeSet::new(),
            unknown_overflow: false,
            unknown_fields: 0,
            stats: Stats::new(since_qpc),
            uncounted_frames: 0,
            uncounted_bytes: 0,
        }
    }
    /// Fails with IPC_FRAME_MALFORMED naming the local role for an id that is outstanding already or a string id of
    /// more than MAX_REQUEST_ID_BYTES bytes, which the peer would refuse.
    pub fn send_request<M: Method>(
        &mut self,
        id: Id,
        params: &M::Params,
    ) -> Result<Vec<u8>, ErrorObject> {
        if self.pending.contains_key(&id) {
            return Err(malformed(
                &self.local_role,
                "duplicate outstanding request id",
            ));
        }
        let e = envelope::request::<M>(id.clone(), params, &self.local_role)?;
        let bytes = self.send(&e, M::NAME)?;
        self.pending.insert(id, M::NAME.into());
        Ok(bytes)
    }
    pub fn send_notification<M: Method>(
        &mut self,
        params: &M::Params,
    ) -> Result<Vec<u8>, ErrorObject> {
        self.send(
            &envelope::notification::<M>(params, &self.local_role)?,
            M::NAME,
        )
    }
    pub fn send_response<M: Method>(
        &mut self,
        id: Id,
        result: &M::Result,
    ) -> Result<Vec<u8>, ErrorObject> {
        if self.incoming.get(&id).map(String::as_str) != Some(M::NAME) {
            return Err(malformed(
                &self.local_role,
                "response does not match incoming request",
            ));
        }
        let bytes = self.send(
            &envelope::response::<M>(id.clone(), result, &self.local_role)?,
            M::NAME,
        )?;
        self.incoming.remove(&id);
        Ok(bytes)
    }
    pub fn send_error(&mut self, id: Id, error: crate::RpcError) -> Result<Vec<u8>, ErrorObject> {
        check_error(&error.data, &self.local_role)?;
        let method = self
            .incoming
            .get(&id)
            .cloned()
            .ok_or_else(|| malformed(&self.local_role, "unknown response id"))?;
        let bytes = self.send(
            &Envelope::Error {
                id: Some(id.clone()),
                error,
            },
            &method,
        )?;
        self.incoming.remove(&id);
        Ok(bytes)
    }
    fn send(&mut self, e: &Envelope, method: &str) -> Result<Vec<u8>, ErrorObject> {
        let bytes = envelope::encode(e, &self.local_role)?;
        if bytes.len() > self.max {
            return Err(message_too_large(
                bytes.len(),
                self.max,
                "outbound message exceeds maximum",
            ));
        }
        self.stats.record(method, false, bytes.len());
        Ok(Frame::Json(bytes).encode())
    }
    pub fn local_role(&self) -> &str {
        &self.local_role
    }
    pub fn peer_role(&self) -> &str {
        &self.peer_role
    }
    pub fn is_fatal(&self) -> bool {
        self.decoder.is_fatal()
    }
    /// Only the send limit changes after negotiation; the decoder keeps our advertised limit.
    pub fn set_send_limit(&mut self, max: usize) {
        self.max = max;
    }
    /// Decodes a chunk of the stream, split anywhere. Each JSON body is parsed once.
    ///
    /// A request is registered until it is answered. A request whose id is a string of more than MAX_REQUEST_ID_BYTES
    /// bytes is refused with -32600, a null id and IPC_FRAME_MALFORMED naming the peer, and nothing of it is kept.
    /// Unknown request methods are answered with -32601, session.stats with its result; both as Event::Reply.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        let mut out = Vec::new();
        for frame in self.decoder.feed(bytes) {
            let counted_before = self.stats.incoming_messages;
            let body_len = match &frame {
                Ok(frame) => frame.body_len(),
                Err(error) => error.body_len,
            };
            match frame {
                Err(e) => {
                    let mut e = e.error;
                    if e.code == constants::IPC_FRAME_MALFORMED {
                        e.params
                            .insert("component".into(), self.peer_role.clone().into());
                    }
                    if e.code == constants::IPC_MESSAGE_TOO_LARGE {
                        let notification =
                            envelope::notification::<methods::SessionProtocolErrorMethod>(
                                &utai_protocol::types::ProtocolError { error: e.clone() },
                                &self.local_role,
                            );
                        if let Ok(notification) = notification {
                            out.push(Event::Reply(notification));
                        }
                    }
                    out.push(Event::ProtocolError(e));
                }
                Ok(Frame::Clock(b)) => out.push(Event::Clock(b)),
                Ok(Frame::Json(body)) => self.receive(body, &mut out),
            }
            if self.stats.incoming_messages == counted_before {
                self.uncounted_frames += 1;
                self.uncounted_bytes += body_len as u64;
            }
            self.first_frame_done = true;
        }
        out
    }
    /// Handles one JSON body: parses it once and hands the value to the envelope decoder.
    fn receive(&mut self, body: Vec<u8>, out: &mut Vec<Event>) {
        let size = body.len();
        let parsed = serde_json::from_slice::<serde_json::Value>(&body);
        drop(body);
        let mut response_method = None;
        let (raw, decoded) = match parsed {
            Ok(mut value) => {
                let response_id = Some(&value)
                    .filter(|v| v.get("method").is_none())
                    .and_then(|v| v.get("id"))
                    .and_then(|v| serde_json::from_value::<Id>(v.clone()).ok());
                response_method = response_id
                    .as_ref()
                    .and_then(|id| self.pending.get(id))
                    .cloned();
                let decoded =
                    envelope::decode_value(&mut value, response_method.as_deref(), &self.peer_role);
                (Some(value), decoded)
            }
            Err(e) => (
                None,
                Err(malformed(&self.peer_role, format!("JSON parse error: {e}"))),
            ),
        };
        let decoded = match decoded {
            Ok(decoded) => decoded,
            Err(e) => {
                // Notifications and replies never trigger error-response loops.
                let response = raw
                    .as_ref()
                    .is_some_and(|v| v.get("result").is_some() || v.get("error").is_some());
                let notification = raw
                    .as_ref()
                    .is_some_and(|v| v.get("method").is_some() && v.get("id").is_none());
                if !response && !notification {
                    let name = raw
                        .as_ref()
                        .and_then(|v| v.get("method"))
                        .and_then(|v| v.as_str());
                    let request_id = raw
                        .as_ref()
                        .and_then(|v| v.get("id"))
                        .and_then(envelope::usable_request_id);
                    let rpc_code = if raw.is_none() {
                        constants::PARSE_ERROR
                    } else if name.and_then(methods::lookup).is_some()
                        && raw.as_ref().is_some_and(|v| v["jsonrpc"] == "2.0")
                        && request_id.is_some()
                    {
                        constants::INVALID_PARAMS
                    } else {
                        constants::INVALID_REQUEST
                    };
                    let method = name.unwrap_or(PROTOCOL_ROW);
                    self.stats.record(method, true, size);
                    if let Some(id) = &request_id {
                        self.incoming
                            .entry(id.clone())
                            .or_insert_with(|| method.into());
                    }
                    out.push(Event::Reply(Envelope::Error {
                        id: request_id,
                        error: crate::RpcError::protocol(rpc_code, e.clone()),
                    }));
                }
                out.push(Event::ProtocolError(e));
                return;
            }
        };
        drop(raw);
        self.unknown_fields += decoded.unknown_fields;
        let e = decoded.envelope;
        let hello =
            matches!(&e, Envelope::Request { method, .. } if method == methods::SESSION_HELLO);
        let hello_role = match &e {
            Envelope::Request { params, .. } if hello => {
                params.get("role").and_then(|v| v.as_str())
            }
            Envelope::Response { result, .. }
                if response_method.as_deref() == Some(methods::SESSION_HELLO) =>
            {
                result.get("role").and_then(|v| v.as_str())
            }
            _ => None,
        };
        // Only the first frame can complete a handshake, so only it can give the peer its role. Any other
        // hello request could claim a role that the host never checked.
        let own_hello_pending = self
            .pending
            .values()
            .any(|method| method == methods::SESSION_HELLO);
        let adopts = !self.first_frame_done
            && match &e {
                Envelope::Request { .. } => hello && !own_hello_pending,
                _ => hello_role.is_some(),
            };
        let refused_hello = hello && !adopts;
        if adopts && let Some(role) = hello_role {
            self.peer_role = role.into();
            self.decoder.set_peer_role(role);
        }
        match &e {
            Envelope::Request { id, method, .. } => {
                self.stats.record(method, true, size);
                if self.incoming.contains_key(id) {
                    out.push(Event::ProtocolError(malformed(
                        &self.peer_role,
                        "duplicate incoming request id",
                    )));
                    return;
                }
                self.incoming.insert(id.clone(), method.clone());
                if refused_hello {
                    let error = malformed(
                        &self.peer_role,
                        "session.hello that cannot start the session",
                    );
                    out.push(Event::Reply(Envelope::Error {
                        id: Some(id.clone()),
                        error: crate::RpcError::protocol(constants::INVALID_REQUEST, error.clone()),
                    }));
                    out.push(Event::ProtocolError(error));
                    return;
                }
                if methods::lookup(method).is_none() {
                    out.push(Event::Reply(envelope::unknown_request(
                        id.clone(),
                        method,
                        &self.local_role,
                    )));
                    return;
                }
                if method == methods::SESSION_STATS {
                    match envelope::response::<methods::SessionStatsMethod>(
                        id.clone(),
                        &self.stats.result(),
                        &self.local_role,
                    ) {
                        Ok(reply) => out.push(Event::Reply(reply)),
                        Err(e) => out.push(Event::ProtocolError(e)),
                    }
                    return;
                }
            }
            Envelope::Notification { method, .. } => {
                self.stats.record(method, true, size);
                if methods::lookup(method).is_none() {
                    let first = self.first_unknown(method);
                    out.push(Event::UnknownNotification {
                        method: method.clone(),
                        first,
                    });
                    return;
                }
            }
            Envelope::Response { id, .. } => {
                if let Some(method) = self.pending.remove(id) {
                    self.stats.record(&method, true, size);
                } else {
                    out.push(Event::ProtocolError(malformed(
                        &self.peer_role,
                        "unsolicited response",
                    )));
                    return;
                }
            }
            Envelope::Error { id, .. } => {
                if let Some(id) = id {
                    if let Some(method) = self.pending.remove(id) {
                        self.stats.record(&method, true, size);
                    } else {
                        out.push(Event::ProtocolError(malformed(
                            &self.peer_role,
                            "unsolicited error response",
                        )));
                        return;
                    }
                }
            }
        }
        out.push(Event::Message(e));
    }
    /// Whether an unknown notification of this name sets `first` (see Event::UnknownNotification).
    fn first_unknown(&mut self, method: &str) -> bool {
        if self.unknown.contains(method) {
            return false;
        }
        if method.len() <= MAX_METHOD_NAME_BYTES && self.unknown.len() < MAX_UNKNOWN_METHODS {
            self.unknown.insert(method.into());
            return true;
        }
        !std::mem::replace(&mut self.unknown_overflow, true)
    }
    /// Encode an automatic stats or unknown-request reply, preserving accounting.
    pub fn send_reply(&mut self, reply: &Envelope) -> Result<Vec<u8>, ErrorObject> {
        if let Envelope::Notification { method, .. } = reply {
            return self.send(reply, method);
        }
        let id = match reply {
            Envelope::Response { id, .. } => Some(id),
            Envelope::Error { id, .. } => id.as_ref(),
            _ => return Err(malformed(&self.local_role, "not a reply")),
        };
        let method = id
            .and_then(|id| self.incoming.get(id))
            .cloned()
            .or_else(|| matches!(reply, Envelope::Error { .. }).then(|| PROTOCOL_ROW.into()))
            .ok_or_else(|| malformed(&self.local_role, "unknown reply id"))?;
        let bytes = self.send(reply, &method)?;
        if let Some(id) = id {
            self.incoming.remove(id);
        }
        Ok(bytes)
    }
    pub fn preview_reply(&self, reply: &Envelope) -> Result<usize, ErrorObject> {
        let bytes = envelope::encode(reply, &self.local_role)?;
        if bytes.len() > self.max {
            return Err(message_too_large(
                bytes.len(),
                self.max,
                "automatic reply exceeds maximum",
            ));
        }
        Ok(bytes.len())
    }
    pub fn incoming_method(&self, id: &Id) -> Option<&str> {
        self.incoming.get(id).map(String::as_str)
    }
    /// Forgets an incoming request without answering it, as a runner does when it gives an automatic reply up, so that
    /// its id is not kept for the rest of the connection. Returns whether the request was registered.
    /// Encodes a reply with the rule that a Connection applies to its automatic replies, for a host that drives the
    /// endpoint itself: a reply too large for the peer is replaced by a -32603 error response that carries the size
    /// error, and a request whose reply cannot be sent at all is released (see forget_request), so that a peer cannot
    /// make the endpoint keep it. Returns the frame to send, if any, and the error that the reply met.
    pub fn send_reply_or_replace(
        &mut self,
        reply: &Envelope,
    ) -> (Option<Vec<u8>>, Option<ErrorObject>) {
        let error = match self.send_reply(reply) {
            Ok(bytes) => return (Some(bytes), None),
            Err(error) => error,
        };
        let id = match reply {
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
                error: crate::RpcError::protocol(constants::INTERNAL_ERROR, error.clone()),
            };
            if let Ok(bytes) = self.send_reply(&replacement) {
                return (Some(bytes), Some(error));
            }
        }
        self.forget_request(&id);
        (None, Some(error))
    }
    pub fn forget_request(&mut self, id: &Id) -> bool {
        self.incoming.remove(id).is_some()
    }
    /// Finalizes incoming counts once when the reader ends, with or without an EOF.
    pub fn finish_reader(&mut self) {
        if let Some(bytes) = self.decoder.take_unfinished_frame() {
            self.uncounted_frames += 1;
            self.uncounted_bytes += bytes as u64;
        }
    }
    pub fn eof(&mut self) -> Result<(), ErrorObject> {
        self.decoder.eof().map_err(|mut error| {
            error
                .params
                .insert("component".into(), self.peer_role.clone().into());
            error
        })
    }
}
