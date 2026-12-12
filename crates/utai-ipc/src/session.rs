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
            local,
            required: required.into_iter().collect(),
            peer_role: expected_peer.unwrap_or("unknown").into(),
            state: HandshakeState::Waiting,
        }
    }
    pub fn poll(&mut self) -> Result<(), ErrorObject> {
        if self.state == HandshakeState::Waiting
            && self.clock.now_ms().saturating_sub(self.started) >= constants::HANDSHAKE_TIMEOUT_MS
        {
            self.state = HandshakeState::TimedOut;
            return Err(timeout(
                &self.peer_role,
                constants::HANDSHAKE_TIMEOUT_MS,
                "session handshake deadline exceeded",
            ));
        }
        if self.state == HandshakeState::TimedOut {
            return Err(timeout(
                &self.peer_role,
                constants::HANDSHAKE_TIMEOUT_MS,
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
pub struct Stats {
    since_qpc: i64,
    by_method: BTreeMap<String, MethodStats>,
}
impl Stats {
    pub fn new(since_qpc: i64) -> Self {
        Self {
            since_qpc,
            by_method: BTreeMap::new(),
        }
    }
    pub fn record(&mut self, method: &str, incoming: bool, bytes: usize) {
        let s = self.by_method.entry(method.into()).or_insert(MethodStats {
            msgs_in: 0,
            bytes_in: 0,
            msgs_out: 0,
            bytes_out: 0,
            max_bytes: 0,
        });
        let bytes = bytes as u64;
        if incoming {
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
#[derive(Debug, Clone)]
pub enum Event {
    Message(Envelope),
    Clock([u8; 128]),
    Reply(Envelope),
    ProtocolError(ErrorObject),
    UnknownNotification { method: String, first: bool },
}
pub struct Endpoint {
    decoder: Decoder,
    max: usize,
    local_role: String,
    peer_role: String,
    pending: BTreeMap<Id, String>,
    incoming: BTreeMap<Id, String>,
    unknown: BTreeSet<String>,
    pub unknown_fields: u64,
    pub stats: Stats,
}
impl Endpoint {
    pub fn new(max: usize, since_qpc: i64, local_role: &str, expected_peer: Option<&str>) -> Self {
        Self {
            decoder: Decoder::new(max, expected_peer.unwrap_or("unknown")),
            local_role: local_role.into(),
            peer_role: expected_peer.unwrap_or("unknown").into(),
            max,
            pending: BTreeMap::new(),
            incoming: BTreeMap::new(),
            unknown: BTreeSet::new(),
            unknown_fields: 0,
            stats: Stats::new(since_qpc),
        }
    }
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
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        let mut out = Vec::new();
        for frame in self.decoder.feed(bytes) {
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
                Ok(Frame::Json(body)) => {
                    let raw: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
                    let response_id = raw
                        .as_ref()
                        .filter(|v| v.get("method").is_none())
                        .and_then(|v| v.get("id"))
                        .and_then(|v| serde_json::from_value::<Id>(v.clone()).ok());
                    let response_method = response_id
                        .as_ref()
                        .and_then(|id| self.pending.get(id))
                        .cloned();
                    match envelope::decode(&body, response_method.as_deref(), &self.peer_role) {
                        Err(e) => {
                            // Notifications and replies never trigger error-response loops.
                            let response = raw.as_ref().is_some_and(|v| {
                                v.get("result").is_some() || v.get("error").is_some()
                            });
                            let notification = raw.as_ref().is_some_and(|v| {
                                v.get("method").is_some() && v.get("id").is_none()
                            });
                            if !response && !notification {
                                let name = raw
                                    .as_ref()
                                    .and_then(|v| v.get("method"))
                                    .and_then(|v| v.as_str());
                                let request_id = raw
                                    .as_ref()
                                    .and_then(|v| v.get("id"))
                                    .and_then(|v| serde_json::from_value::<Id>(v.clone()).ok())
                                    .filter(|id| match id {
                                        Id::Number(n) => {
                                            (-9007199254740991..=9007199254740991).contains(n)
                                        }
                                        Id::String(_) => true,
                                    });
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
                                let method = name.unwrap_or("<protocol>");
                                self.stats.record(method, true, body.len());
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
                        }
                        Ok(decoded) => {
                            self.unknown_fields += decoded.unknown_fields;
                            let e = decoded.envelope;
                            let hello_role = match &e {
                                Envelope::Request { method, params, .. }
                                    if method == methods::SESSION_HELLO =>
                                {
                                    params.get("role").and_then(|v| v.as_str())
                                }
                                Envelope::Response { result, .. }
                                    if response_method.as_deref()
                                        == Some(methods::SESSION_HELLO) =>
                                {
                                    result.get("role").and_then(|v| v.as_str())
                                }
                                _ => None,
                            };
                            if let Some(role) = hello_role {
                                self.peer_role = role.into();
                                self.decoder.set_peer_role(role);
                            }
                            match &e {
                                Envelope::Request { id, method, .. } => {
                                    self.stats.record(method, true, body.len());
                                    if self.incoming.contains_key(id) {
                                        out.push(Event::ProtocolError(malformed(
                                            &self.peer_role,
                                            "duplicate incoming request id",
                                        )));
                                        continue;
                                    }
                                    self.incoming.insert(id.clone(), method.clone());
                                    if methods::lookup(method).is_none() {
                                        out.push(Event::Reply(envelope::unknown_request(
                                            id.clone(),
                                            method,
                                            &self.local_role,
                                        )));
                                        continue;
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
                                        continue;
                                    }
                                }
                                Envelope::Notification { method, .. } => {
                                    self.stats.record(method, true, body.len());
                                    if methods::lookup(method).is_none() {
                                        let first = self.unknown.insert(method.clone());
                                        out.push(Event::UnknownNotification {
                                            method: method.clone(),
                                            first,
                                        });
                                        continue;
                                    }
                                }
                                Envelope::Response { id, .. } => {
                                    if let Some(method) = self.pending.remove(id) {
                                        self.stats.record(&method, true, body.len());
                                    } else {
                                        out.push(Event::ProtocolError(malformed(
                                            &self.peer_role,
                                            "unsolicited response",
                                        )));
                                        continue;
                                    }
                                }
                                Envelope::Error { id, .. } => {
                                    if let Some(id) = id {
                                        if let Some(method) = self.pending.remove(id) {
                                            self.stats.record(&method, true, body.len());
                                        } else {
                                            out.push(Event::ProtocolError(malformed(
                                                &self.peer_role,
                                                "unsolicited error response",
                                            )));
                                            continue;
                                        }
                                    }
                                }
                            }
                            out.push(Event::Message(e));
                        }
                    }
                }
            }
        }
        out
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
            .or_else(|| matches!(reply, Envelope::Error { .. }).then(|| "<protocol>".into()))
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
    pub fn eof(&mut self) -> Result<(), ErrorObject> {
        self.decoder.eof().map_err(|mut error| {
            error
                .params
                .insert("component".into(), self.peer_role.clone().into());
            error
        })
    }
}
