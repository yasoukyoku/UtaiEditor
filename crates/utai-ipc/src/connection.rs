// SPDX-License-Identifier: MIT OR Apache-2.0
//! One reader and one writer per connection. Hosts that take events must use
//! SendWait::NoWait when sending: waiting on that thread can deadlock two busy peers.
use crate::{
    envelope::{self, Envelope, Id, RpcError},
    malformed,
    names::RunId,
    peer_gone,
    session::{Clock, Endpoint, Event, Handshake, Negotiated},
    timeout,
    transport::{Transport, TransportParts},
};
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_protocol::{
    constants,
    methods::{self, Method},
    types::{ErrorObject, Hello, HelloResult, ProtocolError},
};

#[derive(Debug, Clone)]
pub enum EndReason {
    LocalClose,
    PeerClosed(ErrorObject),
    TruncatedFrame(ErrorObject),
    Io(ErrorObject),
    FatalFraming(ErrorObject),
    Timeout(ErrorObject),
    Refused(ErrorObject),
}
impl EndReason {
    pub fn error(&self) -> Option<&ErrorObject> {
        match self {
            Self::LocalClose => None,
            Self::PeerClosed(e)
            | Self::TruncatedFrame(e)
            | Self::Io(e)
            | Self::FatalFraming(e)
            | Self::Timeout(e)
            | Self::Refused(e) => Some(e),
        }
    }
}
#[derive(Debug, Clone)]
pub enum SendError {
    NoRoom,
    Error(ErrorObject),
    Closed,
}
#[derive(Debug, Clone, Copy)]
pub enum SendWait {
    NoWait,
    Until(Instant),
    UntilEnd,
}
#[derive(Debug, Clone)]
pub enum PeerHello {
    Client(Hello),
    Server(HelloResult),
}
#[derive(Debug, Clone)]
pub struct Ready {
    pub peer: PeerHello,
    pub negotiated: Negotiated,
    pub peer_process_id: Option<u32>,
}
#[derive(Debug, Clone)]
pub enum ConnectionEvent {
    Ready(Ready),
    Event(Event),
    Ended(EndReason),
}
#[derive(Debug, Clone)]
pub struct ConnectionOptions {
    pub outbound_bytes: Option<usize>,
    pub inbound_events: usize,
    pub inbound_bytes: Option<usize>,
    pub write_timeout: Duration,
}
impl Default for ConnectionOptions {
    fn default() -> Self {
        Self {
            outbound_bytes: None,
            inbound_events: 1024,
            inbound_bytes: None,
            write_timeout: Duration::from_millis(constants::WRITE_TIMEOUT_MS),
        }
    }
}
#[derive(Debug, Clone, Default)]
pub struct ConnectionCounters {
    pub inbound_waits: u64,
    pub discarded_events: u64,
    pub queued_frames: u64,
    pub completed_frames: u64,
    pub unsent_frames: u64,
    pub queued_bytes: usize,
    pub peak_queued_bytes: usize,
    pub waiting_senders: usize,
}
struct Queued {
    wire: Vec<u8>,
    body_bytes: usize,
}
struct State {
    endpoint: Endpoint,
    outbound: VecDeque<Queued>,
    outbound_bytes: usize,
    outbound_bound: usize,
    send_limit: usize,
    inbound: VecDeque<(ConnectionEvent, usize)>,
    inbound_bytes: usize,
    inbound_bound: usize,
    event_bound: usize,
    ready: Option<Ready>,
    end: Option<EndReason>,
    send_failure: Option<ErrorObject>,
    final_ready: bool,
    final_taken: bool,
    closing: bool,
    graceful_deadline: Option<Instant>,
    writer_done: bool,
    tickets: VecDeque<u64>,
    next_ticket: u64,
    counters: ConnectionCounters,
}
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    closer: Arc<dyn crate::transport::Close>,
    write_timeout: Duration,
    ids: AtomicU64,
    local_role: String,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    fn wait<'a>(
        &self,
        guard: MutexGuard<'a, State>,
        deadline: Option<Instant>,
    ) -> MutexGuard<'a, State> {
        match deadline {
            Some(limit) => {
                self.changed
                    .wait_timeout(guard, limit.saturating_duration_since(Instant::now()))
                    .unwrap()
                    .0
            }
            None => self.changed.wait(guard).unwrap(),
        }
    }
}
#[derive(Clone)]
pub struct Sender {
    shared: Arc<Shared>,
}
impl Sender {
    /// Allocate before registering a host-side waiting caller. Allocation never waits for queue room.
    pub fn allocate_request_id(&self) -> Result<Id, ErrorObject> {
        let id = self.shared.ids.fetch_add(1, Ordering::Relaxed);
        if id > 9007199254740991 {
            return Err(malformed(
                &self.shared.local_role,
                "request id space exhausted",
            ));
        }
        Ok(Id::Number(id as i64))
    }
    fn send(
        &self,
        wait: SendWait,
        encode: impl FnOnce(&mut Endpoint) -> Result<Vec<u8>, ErrorObject>,
    ) -> Result<(), SendError> {
        let mut state = self.shared.lock();
        if let Some(error) = sending_error(&state) {
            return Err(error);
        }
        if matches!(wait, SendWait::NoWait)
            && (state.ready.is_none() || !state.tickets.is_empty() || !room(&state))
        {
            return Err(SendError::NoRoom);
        }
        let ticket = state.next_ticket;
        state.next_ticket += 1;
        state.tickets.push_back(ticket);
        loop {
            let error = sending_error(&state);
            if error.is_some() || matches!(wait, SendWait::Until(limit) if Instant::now() >= limit)
            {
                state.tickets.retain(|value| *value != ticket);
                self.shared.changed.notify_all();
                return Err(error.unwrap_or(SendError::NoRoom));
            }
            if state.ready.is_some() && state.tickets.front() == Some(&ticket) && room(&state) {
                break;
            }
            if matches!(wait, SendWait::NoWait) {
                state.tickets.retain(|value| *value != ticket);
                self.shared.changed.notify_all();
                return Err(SendError::NoRoom);
            }
            state = self.shared.wait(
                state,
                match wait {
                    SendWait::Until(limit) => Some(limit),
                    _ => None,
                },
            );
        }
        state.tickets.pop_front();
        let result = encode(&mut state.endpoint)
            .map(|wire| enqueue(&mut state, wire))
            .map_err(SendError::Error);
        self.shared.changed.notify_all();
        result
    }
    pub fn send_request<M: Method>(
        &self,
        id: Id,
        params: &M::Params,
        wait: SendWait,
    ) -> Result<(), SendError> {
        self.send(wait, |endpoint| endpoint.send_request::<M>(id, params))
    }
    pub fn send_notification<M: Method>(
        &self,
        params: &M::Params,
        wait: SendWait,
    ) -> Result<(), SendError> {
        self.send(wait, |endpoint| endpoint.send_notification::<M>(params))
    }
    pub fn send_response<M: Method>(
        &self,
        id: Id,
        result: &M::Result,
        wait: SendWait,
    ) -> Result<(), SendError> {
        self.send(wait, |endpoint| endpoint.send_response::<M>(id, result))
    }
    pub fn send_error(&self, id: Id, error: RpcError, wait: SendWait) -> Result<(), SendError> {
        self.send(wait, |endpoint| endpoint.send_error(id, error))
    }
}
fn room(state: &State) -> bool {
    state.outbound.is_empty()
        || state.outbound_bytes.saturating_add(state.send_limit) <= state.outbound_bound
}
fn sending_error(state: &State) -> Option<SendError> {
    if let Some(end) = &state.end {
        return Some(
            end.error()
                .map_or(SendError::Closed, |e| SendError::Error(e.clone())),
        );
    }
    state
        .send_failure
        .as_ref()
        .map(|e| SendError::Error(e.clone()))
}
fn body_size(wire: &[u8]) -> usize {
    wire.windows(4)
        .position(|b| b == b"\r\n\r\n")
        .map_or(wire.len(), |offset| wire.len() - offset - 4)
}
fn enqueue(state: &mut State, wire: Vec<u8>) {
    let body_bytes = body_size(&wire);
    state.outbound_bytes += body_bytes;
    state.outbound.push_back(Queued { wire, body_bytes });
    state.counters.queued_frames += 1;
    state.counters.peak_queued_bytes = state.counters.peak_queued_bytes.max(state.outbound_bytes);
}
fn drop_outbound(state: &mut State) {
    state.counters.unsent_frames += state.outbound.len() as u64;
    state.outbound.clear();
    state.outbound_bytes = 0;
}
fn decide(state: &mut State, reason: EndReason, drain: bool) {
    if state.end.is_none() {
        state.end = Some(reason);
        if drain {
            state.graceful_deadline = Some(Instant::now() + Duration::from_secs(1));
        }
    }
}
/// Counts what serde_json writes. The peer chose this data, so its size must cost little and cannot fail.
struct Count(usize);
impl io::Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn json_size(value: &impl serde::Serialize) -> usize {
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}
/// What an event holds in the inbound queue, in JSON bytes; the few bytes of an envelope's frame are left out.
fn event_size(event: &ConnectionEvent) -> usize {
    match event {
        ConnectionEvent::Ready(ready) => match &ready.peer {
            PeerHello::Client(hello) => json_size(hello),
            PeerHello::Server(hello) => json_size(hello),
        },
        ConnectionEvent::Event(Event::Message(message) | Event::Reply(message)) => match message {
            Envelope::Request { method, params, .. }
            | Envelope::Notification { method, params } => method.len() + json_size(params),
            Envelope::Response { result, .. } => json_size(result),
            Envelope::Error { error, .. } => json_size(error),
        },
        ConnectionEvent::Event(Event::Clock(_)) => 128,
        ConnectionEvent::Event(Event::ProtocolError(error)) => json_size(error),
        ConnectionEvent::Event(Event::UnknownNotification { method, .. }) => method.len(),
        ConnectionEvent::Ended(_) => 0,
    }
}
fn inbound_room(state: &State, size: usize) -> bool {
    state.inbound.is_empty()
        || (state.inbound.len() < state.event_bound
            && state.inbound_bytes.saturating_add(size) <= state.inbound_bound)
}
fn deliver(shared: &Shared, event: ConnectionEvent, force: bool) {
    let size = event_size(&event);
    let mut state = shared.lock();
    let mut counted = false;
    while !inbound_room(&state, size) && !force && state.end.is_none() {
        if !counted {
            state.counters.inbound_waits += 1;
            counted = true;
        }
        state = shared.wait(state, None);
    }
    if state.closing && !inbound_room(&state, size) {
        state.counters.discarded_events += 1;
        return;
    }
    state.inbound_bytes += size;
    state.inbound.push_back((event, size));
    shared.changed.notify_all();
}
fn automatic(shared: &Shared, reply: Envelope, final_reply: bool) -> Option<ErrorObject> {
    let mut state = shared.lock();
    automatic_locked(shared, &mut state, reply, final_reply)
}
fn automatic_locked(
    shared: &Shared,
    state: &mut State,
    reply: Envelope,
    final_reply: bool,
) -> Option<ErrorObject> {
    if state.closing || state.send_failure.is_some() {
        return None;
    }
    if !final_reply && state.end.is_some() {
        return None;
    }
    let (reply, size) = match state.endpoint.preview_reply(&reply) {
        Ok(size) => (reply, size),
        Err(error) if error.code == constants::IPC_MESSAGE_TOO_LARGE => {
            let id = match reply {
                Envelope::Response { id, .. } => Some(id),
                Envelope::Error { id, .. } => id,
                _ => return Some(error),
            };
            let replacement = Envelope::Error {
                id,
                error: RpcError::protocol(constants::INTERNAL_ERROR, error),
            };
            match state.endpoint.preview_reply(&replacement) {
                Ok(size) => (replacement, size),
                Err(error) => return Some(error),
            }
        }
        Err(error) => return Some(error),
    };
    if state.outbound_bytes.saturating_add(size)
        > state.outbound_bound.saturating_add(state.send_limit)
    {
        let error = timeout(
            state.endpoint.peer_role(),
            millis(shared.write_timeout),
            "automatic reply reserve exhausted: peer asks faster than it reads",
        );
        if !final_reply {
            decide(state, EndReason::Timeout(error.clone()), false);
        }
        shared.changed.notify_all();
        return Some(error);
    }
    match state.endpoint.send_reply(&reply) {
        Ok(wire) => enqueue(state, wire),
        Err(error) => return Some(error),
    }
    shared.changed.notify_all();
    None
}
fn io_detail(error: &io::Error) -> String {
    let number = error.raw_os_error().or_else(|| {
        error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<io::Error>())
            .and_then(io::Error::raw_os_error)
    });
    match number {
        Some(number) => format!("I/O kind {:?}, OS error {number}", error.kind()),
        None => format!("I/O kind {:?}", error.kind()),
    }
}
/// Dates the statistics. Systems without this counter report 0 until a transport exists there.
fn qpc() -> i64 {
    #[cfg(windows)]
    {
        let mut counter = 0;
        // SAFETY: The counter is written into a live, aligned i64; the call cannot fail on supported systems.
        unsafe {
            windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut counter);
        }
        counter
    }
    #[cfg(not(windows))]
    0
}
fn millis(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}

struct Threads {
    reader: JoinHandle<()>,
    writer: JoinHandle<()>,
}
struct CloseState {
    threads: Option<Threads>,
    started: bool,
    result: Option<u64>,
}
pub struct Connection {
    shared: Arc<Shared>,
    close_state: Mutex<CloseState>,
    close_done: Condvar,
}
type Check = Box<dyn FnOnce(&Hello, Option<u32>) -> Result<(), ErrorObject> + Send>;
enum Side {
    Client(Option<RunId>),
    Server(RunId, Option<Check>),
}
impl Connection {
    pub fn client<T: Transport>(
        transport: T,
        local: Hello,
        required: impl IntoIterator<Item = String>,
        expected_peer: Option<&str>,
        expected_run: Option<RunId>,
        options: ConnectionOptions,
    ) -> Result<Self, ErrorObject> {
        Self::start(
            transport.into_parts(),
            local,
            required.into_iter().collect(),
            expected_peer,
            Side::Client(expected_run),
            options,
        )
    }
    /// The check runs on the reader thread before the hello is answered. It must
    /// return promptly: it cannot be interrupted, and close waits for it beyond its limit.
    pub fn server<T: Transport>(
        transport: T,
        local: Hello,
        required: impl IntoIterator<Item = String>,
        expected_peer: Option<&str>,
        run: RunId,
        check: impl FnOnce(&Hello, Option<u32>) -> Result<(), ErrorObject> + Send + 'static,
        options: ConnectionOptions,
    ) -> Result<Self, ErrorObject> {
        Self::start(
            transport.into_parts(),
            local,
            required.into_iter().collect(),
            expected_peer,
            Side::Server(run, Some(Box::new(check))),
            options,
        )
    }
    fn start(
        parts: TransportParts,
        local: Hello,
        required: Vec<String>,
        expected_peer: Option<&str>,
        side: Side,
        options: ConnectionOptions,
    ) -> Result<Self, ErrorObject> {
        utai_protocol::runtime::encode("Hello", &local)
            .map_err(|e| malformed(&local.role.0, e.detail))?;
        if options.inbound_events == 0 || options.write_timeout.is_zero() {
            return Err(malformed(
                &local.role.0,
                "event bound and write timeout must be positive",
            ));
        }
        let max = local.max_message_bytes as usize;
        let state = State {
            endpoint: Endpoint::new(max, qpc(), &local.role.0, expected_peer),
            outbound: VecDeque::new(),
            outbound_bytes: 0,
            outbound_bound: options.outbound_bytes.unwrap_or(max.saturating_mul(4)),
            send_limit: max,
            inbound: VecDeque::new(),
            inbound_bytes: 0,
            inbound_bound: options.inbound_bytes.unwrap_or(max.saturating_mul(4)),
            event_bound: options.inbound_events,
            ready: None,
            end: None,
            send_failure: None,
            final_ready: false,
            final_taken: false,
            closing: false,
            graceful_deadline: None,
            writer_done: false,
            tickets: VecDeque::new(),
            next_ticket: 0,
            counters: ConnectionCounters::default(),
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            changed: Condvar::new(),
            closer: parts.closer,
            write_timeout: options.write_timeout,
            ids: AtomicU64::new(1),
            local_role: local.role.0.clone(),
        });
        let writer_shared = shared.clone();
        let handshake_deadline =
            parts.created_at + Duration::from_millis(constants::HANDSHAKE_TIMEOUT_MS);
        let writer = thread::Builder::new()
            .name("ipc writer".into())
            .spawn(move || writer_loop(writer_shared, parts.writer, handshake_deadline))
            .map_err(|e| {
                crate::connection_failed(
                    expected_peer.unwrap_or("unknown"),
                    e.raw_os_error().unwrap_or(0) as u32,
                    "start writer thread",
                )
            })?;
        let reader_shared = shared.clone();
        let reader = thread::Builder::new()
            .name("ipc reader".into())
            .spawn(move || {
                reader_loop(
                    reader_shared,
                    parts.reader,
                    parts.created_at,
                    parts.peer_process_id,
                    local,
                    required,
                    side,
                )
            });
        let reader = match reader {
            Ok(reader) => reader,
            Err(error) => {
                let mut state = shared.lock();
                let peer_role = state.endpoint.peer_role().to_owned();
                let reason = EndReason::Io(peer_gone(&peer_role, "could not start reader thread"));
                decide(&mut state, reason, false);
                drop(state);
                shared.closer.close();
                shared.changed.notify_all();
                writer.join().unwrap();
                return Err(crate::connection_failed(
                    &peer_role,
                    error.raw_os_error().unwrap_or(0) as u32,
                    "start reader thread",
                ));
            }
        };
        Ok(Self {
            shared,
            close_state: Mutex::new(CloseState {
                threads: Some(Threads { reader, writer }),
                started: false,
                result: None,
            }),
            close_done: Condvar::new(),
        })
    }
    pub fn sender(&self) -> Sender {
        Sender {
            shared: self.shared.clone(),
        }
    }
    pub fn counters(&self) -> ConnectionCounters {
        let state = self.shared.lock();
        let mut counters = state.counters.clone();
        counters.queued_bytes = state.outbound_bytes;
        counters.waiting_senders = state.tickets.len();
        counters
    }
    pub fn stats(&self) -> utai_protocol::types::SessionStatsResult {
        self.shared.lock().endpoint.stats.result()
    }
    /// Event consumers must send with NoWait, or move sending to a separate thread.
    pub fn next_event(&self, deadline: Option<Instant>) -> Option<ConnectionEvent> {
        let mut state = self.shared.lock();
        loop {
            if let Some((event, size)) = state.inbound.pop_front() {
                state.inbound_bytes -= size;
                self.shared.changed.notify_all();
                return Some(event);
            }
            if state.final_ready && !state.final_taken {
                state.final_taken = true;
                return Some(ConnectionEvent::Ended(state.end.clone().unwrap()));
            }
            if state.final_taken || deadline.is_some_and(|limit| Instant::now() >= limit) {
                return None;
            }
            state = self.shared.wait(state, deadline);
        }
    }
    pub fn wait_ready(&self, deadline: Option<Instant>) -> Result<Ready, SendError> {
        let mut state = self.shared.lock();
        loop {
            if let Some(ready) = &state.ready {
                return Ok(ready.clone());
            }
            if let Some(error) = sending_error(&state) {
                return Err(error);
            }
            if deadline.is_some_and(|limit| Instant::now() >= limit) {
                return Err(SendError::NoRoom);
            }
            state = self.shared.wait(state, deadline);
        }
    }
    /// Stop new sends, drain at most this long, close and join both threads.
    /// Returns frames that did not completely reach the transport; repeated calls agree.
    /// Simultaneous closes may leave unsent frames: confirm required messages beforehand.
    pub fn close(&self, drain: Duration) -> u64 {
        let mut closing = self.close_state.lock().unwrap();
        if closing.started {
            while closing.result.is_none() {
                closing = self.close_done.wait(closing).unwrap();
            }
            return closing.result.unwrap();
        }
        closing.started = true;
        let threads = closing.threads.take().unwrap();
        drop(closing);
        let deadline = Instant::now() + drain;
        let mut state = self.shared.lock();
        state.closing = true;
        decide(&mut state, EndReason::LocalClose, false);
        self.shared.changed.notify_all();
        while !state.writer_done && Instant::now() < deadline {
            state = self.shared.wait(state, Some(deadline));
        }
        drop(state);
        self.shared.closer.close();
        self.shared.changed.notify_all();
        threads.writer.join().expect("IPC writer panicked");
        threads.reader.join().expect("IPC reader panicked");
        let result = self.shared.lock().counters.unsent_frames;
        let mut closing = self.close_state.lock().unwrap();
        closing.result = Some(result);
        self.close_done.notify_all();
        result
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.close(Duration::ZERO);
    }
}
fn writer_loop(
    shared: Arc<Shared>,
    mut writer: Box<dyn crate::transport::DeadlineWrite>,
    handshake_deadline: Instant,
) {
    loop {
        let mut state = shared.lock();
        while state.outbound.is_empty() && state.end.is_none() && state.send_failure.is_none() {
            state = shared.wait(state, None);
        }
        if state.outbound.is_empty() || state.send_failure.is_some() {
            state.writer_done = true;
            let close = state.end.is_some();
            shared.changed.notify_all();
            drop(state);
            if close {
                shared.closer.close();
            }
            return;
        }
        let frame = state.outbound.pop_front().unwrap();
        state.outbound_bytes -= frame.body_bytes;
        shared.changed.notify_all();
        let mut deadline = Instant::now() + shared.write_timeout;
        let handshake_write = state.ready.is_none() && state.end.is_none();
        if handshake_write {
            deadline = deadline.min(handshake_deadline);
        }
        if let Some(limit) = state.graceful_deadline {
            deadline = deadline.min(limit);
        }
        drop(state);
        let result = writer.write_all(&frame.wire, Some(deadline));
        let mut state = shared.lock();
        match result {
            Ok(()) => state.counters.completed_frames += 1,
            Err(error) => {
                state.counters.unsent_frames += 1;
                drop_outbound(&mut state);
                if error.kind() == io::ErrorKind::BrokenPipe && state.end.is_none() {
                    state.send_failure = Some(peer_gone(
                        state.endpoint.peer_role(),
                        format!("peer closed while writing: {}", io_detail(&error)),
                    ));
                    state.writer_done = true;
                    shared.changed.notify_all();
                    return;
                }
                let reason = if error.kind() == io::ErrorKind::TimedOut {
                    EndReason::Timeout(timeout(
                        state.endpoint.peer_role(),
                        if handshake_write {
                            constants::HANDSHAKE_TIMEOUT_MS
                        } else {
                            millis(shared.write_timeout)
                        },
                        "frame write deadline exceeded",
                    ))
                } else {
                    EndReason::Io(peer_gone(
                        state.endpoint.peer_role(),
                        format!("stream write failed: {}", io_detail(&error)),
                    ))
                };
                decide(&mut state, reason, false);
                state.writer_done = true;
                shared.changed.notify_all();
                drop(state);
                shared.closer.close();
                return;
            }
        }
        shared.changed.notify_all();
    }
}
struct Monotonic(Instant);
impl Clock for Monotonic {
    fn now_ms(&self) -> u64 {
        millis(self.0.elapsed())
    }
}
fn protocol_notice(error: ErrorObject, local: &str) -> Envelope {
    envelope::notification::<methods::SessionProtocolErrorMethod>(&ProtocolError { error }, local)
        .expect("protocol error notification")
}
fn finish_reader(shared: &Shared) {
    let mut state = shared.lock();
    state.final_ready = true;
    shared.changed.notify_all();
    if let Some(limit) = state.graceful_deadline {
        while !state.writer_done && Instant::now() < limit {
            state = shared.wait(state, Some(limit));
        }
    }
    drop(state);
    shared.closer.close();
    shared.changed.notify_all();
}
fn refuse(shared: &Shared, error: ErrorObject, reply: Option<Envelope>, reason: Option<EndReason>) {
    let mut state = shared.lock();
    decide(
        &mut state,
        reason.unwrap_or_else(|| EndReason::Refused(error.clone())),
        reply.is_some(),
    );
    let diagnostic = reply.and_then(|reply| automatic_locked(shared, &mut state, reply, true));
    shared.changed.notify_all();
    drop(state);
    if let Some(error) = diagnostic {
        deliver(
            shared,
            ConnectionEvent::Event(Event::ProtocolError(error)),
            true,
        );
    }
}

fn reader_loop(
    shared: Arc<Shared>,
    mut reader: Box<dyn crate::transport::DeadlineRead>,
    created: Instant,
    pid: Option<u32>,
    local: Hello,
    required: Vec<String>,
    mut side: Side,
) {
    let expected_peer = shared.lock().endpoint.peer_role().to_owned();
    let deadline = created + Duration::from_millis(constants::HANDSHAKE_TIMEOUT_MS);
    let mut handshake = Handshake::new(
        Monotonic(created),
        local.clone(),
        required,
        Some(&expected_peer),
    );
    if matches!(side, Side::Client(_)) {
        let mut state = shared.lock();
        match state
            .endpoint
            .send_request::<methods::SessionHelloMethod>(Id::Number(0), &local)
        {
            Ok(wire) => enqueue(&mut state, wire),
            Err(error) => decide(&mut state, EndReason::Refused(error), false),
        }
        shared.changed.notify_all();
    }
    let mut ready = false;
    let mut buffer = vec![0; 65536];
    loop {
        {
            let state = shared.lock();
            if state
                .end
                .as_ref()
                .is_some_and(|end| !matches!(end, EndReason::LocalClose))
            {
                break;
            }
        }
        let read = reader.read(&mut buffer, (!ready).then_some(deadline));
        let count = match read {
            Ok(0) => {
                let mut state = shared.lock();
                let reason = match state.endpoint.eof() {
                    Ok(()) => EndReason::PeerClosed(peer_gone(
                        state.endpoint.peer_role(),
                        "peer closed between frames",
                    )),
                    Err(error) => EndReason::TruncatedFrame(peer_gone(
                        state.endpoint.peer_role(),
                        error.english_detail,
                    )),
                };
                decide(&mut state, reason, false);
                shared.changed.notify_all();
                break;
            }
            Ok(count) => count,
            Err(error) => {
                let mut state = shared.lock();
                let reason = if error.kind() == io::ErrorKind::TimedOut {
                    EndReason::Timeout(timeout(
                        state.endpoint.peer_role(),
                        constants::HANDSHAKE_TIMEOUT_MS,
                        "session handshake deadline exceeded",
                    ))
                } else {
                    EndReason::Io(peer_gone(
                        state.endpoint.peer_role(),
                        format!("stream read failed: {}", io_detail(&error)),
                    ))
                };
                decide(&mut state, reason, false);
                shared.changed.notify_all();
                break;
            }
        };
        let (events, fatal, diagnostic) = {
            let mut state = shared.lock();
            let events = state.endpoint.feed(&buffer[..count]);
            let fatal = state.endpoint.is_fatal();
            let diagnostic = if fatal {
                let error = events
                    .iter()
                    .rev()
                    .find_map(|event| {
                        if let Event::ProtocolError(error) = event {
                            Some(error.clone())
                        } else {
                            None
                        }
                    })
                    .expect("fatal decoder diagnostic");
                decide(&mut state, EndReason::FatalFraming(error.clone()), true);
                let reply = protocol_notice(error, &local.role.0);
                let diagnostic = automatic_locked(&shared, &mut state, reply, true);
                shared.changed.notify_all();
                diagnostic
            } else {
                None
            };
            (events, fatal, diagnostic)
        };
        if let Some(error) = diagnostic {
            deliver(
                &shared,
                ConnectionEvent::Event(Event::ProtocolError(error)),
                true,
            );
        }
        let mut handshake_failed = false;
        for event in events {
            if !ready && !fatal && !handshake_failed {
                match handshake_event(&shared, &mut handshake, &mut side, &local, pid, event) {
                    Ok(Some(value)) => {
                        ready = true;
                        deliver(&shared, ConnectionEvent::Ready(value), false);
                    }
                    Ok(None) => {}
                    Err(()) => handshake_failed = true,
                }
            } else {
                match event {
                    Event::Reply(reply) => {
                        if !fatal && let Some(error) = automatic(&shared, reply, false) {
                            deliver(
                                &shared,
                                ConnectionEvent::Event(Event::ProtocolError(error)),
                                false,
                            );
                        }
                    }
                    event => deliver(&shared, ConnectionEvent::Event(event), fatal),
                }
            }
        }
    }
    finish_reader(&shared);
}
fn handshake_event(
    shared: &Shared,
    handshake: &mut Handshake<Monotonic>,
    side: &mut Side,
    local: &Hello,
    pid: Option<u32>,
    event: Event,
) -> Result<Option<Ready>, ()> {
    let peer_role = shared.lock().endpoint.peer_role().to_owned();
    match side {
        Side::Server(run, check) => {
            if let Event::Message(ref request @ Envelope::Request { ref method, .. }) = event
                && method == methods::SESSION_HELLO
            {
                let peer =
                    envelope::typed_params::<methods::SessionHelloMethod>(request, &peer_role)
                        .unwrap();
                let check = check.take().expect("single hello check");
                let result = handshake.answer_checked(request, run.to_string(), |hello| {
                    let error = check(hello, pid);
                    match error {
                        Err(error) => match crate::check_error(&error, &local.role.0) {
                            Ok(()) => Err(error),
                            Err(invalid) => Err(invalid),
                        },
                        Ok(()) => Ok(()),
                    }
                });
                match result {
                    Ok((reply, negotiated)) => {
                        if let Some(error) = automatic(shared, reply, true) {
                            refuse(shared, error, None, None);
                            return Err(());
                        }
                        let ready = Ready {
                            peer: PeerHello::Client(peer),
                            negotiated,
                            peer_process_id: pid,
                        };
                        let mut state = shared.lock();
                        if state.end.is_some() {
                            return Err(());
                        }
                        state.send_limit = ready.negotiated.max_message_bytes as usize;
                        let limit = state.send_limit;
                        state.endpoint.set_send_limit(limit);
                        state.ready = Some(ready.clone());
                        shared.changed.notify_all();
                        Ok(Some(ready))
                    }
                    Err(error) => {
                        let id = if let Envelope::Request { id, .. } = request {
                            Some(id.clone())
                        } else {
                            unreachable!()
                        };
                        let is_timeout = handshake.state == crate::HandshakeState::TimedOut;
                        let reason = is_timeout.then(|| EndReason::Timeout(error.clone()));
                        let reply = (!is_timeout).then(|| Envelope::Error {
                            id,
                            error: RpcError::protocol(constants::INVALID_REQUEST, error.clone()),
                        });
                        refuse(shared, error, reply, reason);
                        Err(())
                    }
                }
            } else {
                let error = malformed(&peer_role, "first message must be session.hello");
                let reply = match event {
                    Event::Reply(Envelope::Error { id, error: rpc })
                        if rpc.code == constants::INVALID_PARAMS
                            && id.as_ref().is_some_and(|id| {
                                shared.lock().endpoint.incoming_method(id)
                                    == Some(methods::SESSION_HELLO)
                            }) =>
                    {
                        let error = rpc.data.clone();
                        refuse(
                            shared,
                            error,
                            Some(Envelope::Error { id, error: rpc }),
                            None,
                        );
                        return Err(());
                    }
                    Event::Message(Envelope::Request { id, .. })
                    | Event::Reply(Envelope::Response { id, .. }) => Envelope::Error {
                        id: Some(id),
                        error: RpcError::protocol(constants::INVALID_REQUEST, error.clone()),
                    },
                    Event::Reply(Envelope::Error { id: Some(id), .. }) => Envelope::Error {
                        id: Some(id),
                        error: RpcError::protocol(constants::INVALID_REQUEST, error.clone()),
                    },
                    _ => protocol_notice(error.clone(), &local.role.0),
                };
                refuse(shared, error, Some(reply), None);
                Err(())
            }
        }
        Side::Client(expected_run) => match event {
            Event::Message(Envelope::Response {
                id: Id::Number(0),
                result,
            }) => {
                let peer: HelloResult =
                    serde_json::from_value(result).expect("validated hello result");
                if expected_run
                    .as_ref()
                    .is_some_and(|expected| expected.as_str() != peer.run_id)
                {
                    let error = malformed(
                        &peer_role,
                        format!(
                            "server run id {} differs from expected {}",
                            peer.run_id,
                            expected_run.as_ref().unwrap()
                        ),
                    );
                    refuse(shared, error, None, None);
                    return Err(());
                }
                match handshake.receive_result(&peer) {
                    Ok(negotiated) => {
                        let ready = Ready {
                            peer: PeerHello::Server(peer),
                            negotiated,
                            peer_process_id: pid,
                        };
                        let mut state = shared.lock();
                        if state.end.is_some() {
                            return Err(());
                        }
                        state.send_limit = ready.negotiated.max_message_bytes as usize;
                        let limit = state.send_limit;
                        state.endpoint.set_send_limit(limit);
                        state.ready = Some(ready.clone());
                        shared.changed.notify_all();
                        Ok(Some(ready))
                    }
                    Err(error) => {
                        let reason = (handshake.state == crate::HandshakeState::TimedOut)
                            .then(|| EndReason::Timeout(error.clone()));
                        refuse(shared, error, None, reason);
                        Err(())
                    }
                }
            }
            Event::Message(Envelope::Error { error, .. }) => {
                refuse(shared, error.data, None, None);
                Err(())
            }
            Event::Message(message @ Envelope::Notification { .. }) => {
                if let Ok(value) = envelope::typed_params::<methods::SessionProtocolErrorMethod>(
                    &message, &peer_role,
                ) {
                    refuse(shared, value.error, None, None);
                } else {
                    refuse(
                        shared,
                        malformed(&peer_role, "expected hello result"),
                        None,
                        None,
                    );
                }
                Err(())
            }
            _ => {
                refuse(
                    shared,
                    malformed(&peer_role, "expected hello result"),
                    None,
                    None,
                );
                Err(())
            }
        },
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_count_the_bytes_of_their_message() {
        let text = "x".repeat(5000);
        let error = malformed("test", text.clone());
        let messages = [
            Envelope::Notification {
                method: methods::SESSION_HEARTBEAT.into(),
                params: json!({"seq": 1, "sentQpc": 2, "busy": {"reason": text, "untilQpc": 3}}),
            },
            Envelope::Request {
                id: Id::Number(1),
                method: methods::SETTINGS_SET.into(),
                params: json!({"key": "k", "value": [text, "\u{3042}\n"]}),
            },
            Envelope::Response {
                id: Id::Number(1),
                result: json!({"value": text}),
            },
            Envelope::Error {
                id: None,
                error: RpcError::protocol(constants::INVALID_REQUEST, error),
            },
        ];
        for message in messages {
            let body = envelope::encode(&message, "test").unwrap().len();
            let size = event_size(&ConnectionEvent::Event(Event::Message(message.clone())));
            assert!(
                size <= body && size + 100 > body,
                "{size} of {body}: {message:?}"
            );
        }
    }
}
