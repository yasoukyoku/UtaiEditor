// SPDX-License-Identifier: MIT OR Apache-2.0
//! One reader and one writer per connection. Hosts that take events must use
//! SendWait::NoWait when sending: waiting on that thread can deadlock two busy peers.
use crate::{
    envelope::{self, Envelope, Id, RpcError},
    malformed, message_too_large,
    names::RunId,
    peer_gone,
    session::{Clock, Endpoint, Event, Handshake, Negotiated},
    timeout,
    transport::{Transport, TransportParts},
};
use std::{
    collections::VecDeque,
    io,
    panic::{self, AssertUnwindSafe},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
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
/// How long a send may wait. Senders take turns in the order in which they started to wait, and
/// a send waits also for the handshake to complete and for room in the outbound queue.
#[derive(Debug, Clone, Copy)]
pub enum SendWait {
    /// Never wait: `NoRoom` when the connection is not ready yet, another sender waits, or the
    /// queue has no room. The only mode for a thread that takes events.
    NoWait,
    /// Wait until this instant at most, then return `NoRoom`, also before the connection is ready.
    /// A send that needs no wait goes even when the instant has passed. A send that gives up
    /// leaves no turn and no counter behind.
    Until(Instant),
    /// Wait until the frame is queued or the connection ends.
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
    /// The process id that the transport reported for the peer: on a pipe, the client's on the
    /// server side and the server's on the client side. None for a transport without one, such as
    /// MemoryTransport.
    pub peer_process_id: Option<u32>,
}
/// What the host takes from [`Connection::next_event`]: first `Ready`, then the peer's messages
/// and diagnostics, and exactly one `Ended` at the end.
///
/// No message of a peer whose handshake did not complete is delivered. When the hello is refused,
/// times out or meets a fatal framing error before `Ready`, the host gets only
/// `Event::ProtocolError` diagnostics and the final `Ended`; the peer's other messages, also those
/// that arrived in the same read behind its hello, are discarded and counted in
/// [`ConnectionCounters::discarded_events`].
#[derive(Debug, Clone)]
pub enum ConnectionEvent {
    Ready(Ready),
    Event(Event),
    Ended(EndReason),
}
/// How long a handshake may take unless the options say otherwise. A release has the time of the
/// contract. Tests run debug builds of the programs, and few of them are about this limit, so
/// these have more: a busy machine must not decide those tests.
pub const HANDSHAKE_LIMIT: Duration = if cfg!(debug_assertions) {
    Duration::from_secs(90)
} else {
    Duration::from_millis(constants::HANDSHAKE_TIMEOUT_MS)
};
#[derive(Debug, Clone)]
pub struct ConnectionOptions {
    pub outbound_bytes: Option<usize>,
    pub inbound_events: usize,
    pub inbound_bytes: Option<usize>,
    /// Bounds the handshake from the creation of the stream. Only a test of this limit has a
    /// reason to change it.
    pub handshake_timeout: Duration,
    /// Bounds the write of one frame; must be positive. A duration too long to add to the
    /// current time, such as `Duration::MAX`, means that writes have no deadline.
    pub write_timeout: Duration,
}
impl Default for ConnectionOptions {
    fn default() -> Self {
        Self {
            outbound_bytes: None,
            inbound_events: 1024,
            inbound_bytes: None,
            handshake_timeout: HANDSHAKE_LIMIT,
            write_timeout: Duration::from_millis(constants::WRITE_TIMEOUT_MS),
        }
    }
}
#[derive(Debug, Clone, Default)]
pub struct ConnectionCounters {
    pub inbound_waits: u64,
    /// Events that were not delivered: those that found no room while closing, and the messages
    /// of a peer whose handshake did not complete.
    pub discarded_events: u64,
    /// Runner threads that ended by a panic. The panicking thread ends the connection, with
    /// `EndReason::Io` and `IPC_PEER_GONE` unless an end was already decided, and closes the
    /// transport; `close` joins it without panicking.
    pub panicked_threads: u64,
    pub queued_frames: u64,
    pub completed_frames: u64,
    /// Frames that did not completely reach the transport: those dropped when a write failed or
    /// the connection ended, the one being written then, and those still queued when close
    /// returned. close returns this number.
    pub unsent_frames: u64,
    pub queued_bytes: usize,
    pub peak_queued_bytes: usize,
    /// Senders that wait for their turn or for room when the counters are taken.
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
    handshake_timeout: Duration,
    write_timeout: Duration,
    ids: AtomicU64,
    local_role: String,
}
impl Shared {
    /// A poisoned lock is taken over. The state is still consistent then: the code that holds
    /// this lock changes queues, tickets and counters only in steps that cannot panic, and the
    /// part that can panic, encoding and decoding in `Endpoint`, at most leaves a statistics row
    /// or a request id behind, never a frame half queued. A runner thread that panics decides an
    /// end in its guard, so the endpoint is not fed again and senders fail; a host thread that
    /// panics while its send encodes has already given up its turn, and wakes the next sender.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => self
                .changed
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner),
        }
    }
}
/// Wakes every waiter when dropped, also when a panic unwinds through its owner.
struct WakeOnDrop<'a>(&'a Condvar);
impl Drop for WakeOnDrop<'_> {
    fn drop(&mut self) {
        self.0.notify_all();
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
            if error.is_none()
                && state.ready.is_some()
                && state.tickets.front() == Some(&ticket)
                && room(&state)
            {
                break;
            }
            // A deadline limits the wait only: a send that finds its turn and room goes, even when the deadline has
            // just passed.
            if error.is_some()
                || matches!(wait, SendWait::NoWait)
                || matches!(wait, SendWait::Until(limit) if Instant::now() >= limit)
            {
                state.tickets.retain(|value| *value != ticket);
                self.shared.changed.notify_all();
                return Err(error.unwrap_or(SendError::NoRoom));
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
        // The next sender in line is woken also when the encoder panics.
        let _wake = WakeOnDrop(&self.shared.changed);
        encode(&mut state.endpoint)
            .map(|wire| enqueue(&mut state, wire))
            .map_err(SendError::Error)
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
    /// False once nothing more can be sent: the connection has ended or a write failed. A send that failed with
    /// `SendError::Error` was not sent for that reason when this is false; while it is true, the message itself was
    /// refused.
    pub fn can_send(&self) -> bool {
        sending_error(&self.shared.lock()).is_none()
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
/// Queues an automatic reply, or gives it up. A reply that is given up releases the request it answers, so that the
/// endpoint does not keep that request id for the rest of the connection.
fn automatic_locked(
    shared: &Shared,
    state: &mut State,
    reply: Envelope,
    final_reply: bool,
) -> Option<ErrorObject> {
    fn give_up(
        state: &mut State,
        request: Option<&Id>,
        error: Option<ErrorObject>,
    ) -> Option<ErrorObject> {
        if let Some(id) = request {
            state.endpoint.forget_request(id);
        }
        error
    }
    let request = match &reply {
        Envelope::Response { id, .. } => Some(id.clone()),
        Envelope::Error { id, .. } => id.clone(),
        _ => None,
    };
    let request = request.as_ref();
    if state.closing || state.send_failure.is_some() {
        return give_up(state, request, None);
    }
    if !final_reply && state.end.is_some() {
        return give_up(state, request, None);
    }
    let (reply, size) = match state.endpoint.preview_reply(&reply) {
        Ok(size) => (reply, size),
        Err(error) if error.code == constants::IPC_MESSAGE_TOO_LARGE => {
            let id = match reply {
                Envelope::Response { id, .. } => Some(id),
                Envelope::Error { id, .. } => id,
                _ => return give_up(state, request, Some(error)),
            };
            let replacement = Envelope::Error {
                id,
                error: RpcError::protocol(constants::INTERNAL_ERROR, error),
            };
            match state.endpoint.preview_reply(&replacement) {
                Ok(size) => (replacement, size),
                Err(error) => return give_up(state, request, Some(error)),
            }
        }
        Err(error) => return give_up(state, request, Some(error)),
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
        return give_up(state, request, Some(error));
    }
    match state.endpoint.send_reply(&reply) {
        Ok(wire) => enqueue(state, wire),
        Err(error) => return give_up(state, request, Some(error)),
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
/// Milliseconds for an error parameter, at most the largest integer that JSON carries exactly:
/// a duration that long means no deadline, and the reason must still encode.
fn millis(duration: Duration) -> u64 {
    duration.as_millis().min(9_007_199_254_740_991) as u64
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
    /// An error it returns refuses the hello and is sent to the peer; an error object that
    /// lacks a declared parameter is replaced by the `IPC_FRAME_MALFORMED` object of that check.
    /// A check that panics refuses the hello as well, with `IPC_FRAME_MALFORMED` naming the
    /// local role. The handshake limit counts from the creation of the stream, so a
    /// connection constructed late has less of it left.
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
            handshake_timeout: options.handshake_timeout,
            write_timeout: options.write_timeout,
            ids: AtomicU64::new(1),
            local_role: local.role.0.clone(),
        });
        let writer_shared = shared.clone();
        let handshake_deadline = parts.created_at.checked_add(options.handshake_timeout);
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
                // A writer that panicked has already ended the connection; joining only reaps it.
                let _ = writer.join();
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
    /// Link counts, final only after the connection has ended and `close` has returned.
    /// Outbound rows include queued frames; `unsentFrames` counts those never fully sent.
    /// Uncounted frames include unfinished frames at reader end, using received body bytes
    /// (zero for a partial header); oversized frames use their already counted announced size.
    pub fn link_report(&self) -> serde_json::Value {
        let counters = self.counters();
        let state = self.shared.lock();
        serde_json::json!({
            "stats": state.endpoint.stats.result(),
            "unsentFrames": counters.unsent_frames,
            "inboundWaits": counters.inbound_waits,
            "discardedEvents": counters.discarded_events,
            "panickedThreads": counters.panicked_threads,
            "uncountedFrames": state.endpoint.uncounted_frames,
            "uncountedBytes": state.endpoint.uncounted_bytes,
        })
    }
    /// Whether a call to `close` has returned. Does not wait for a close in progress.
    pub fn is_closed(&self) -> bool {
        self.close_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .result
            .is_some()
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
    /// A drain too long to add to the current time, such as `Duration::MAX`, waits until the
    /// writer has emptied the queue or its write has failed. Close does not panic: a runner
    /// thread that panicked is joined and counted in [`ConnectionCounters::panicked_threads`].
    pub fn close(&self, drain: Duration) -> u64 {
        // Computed before the close counts as started, so that nothing between the two can fail.
        let deadline = Instant::now().checked_add(drain);
        let mut closing = self
            .close_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if closing.started {
            loop {
                if let Some(result) = closing.result {
                    return result;
                }
                closing = self
                    .close_done
                    .wait(closing)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
        closing.started = true;
        let threads = closing.threads.take();
        drop(closing);
        let mut record = CloseRecord {
            connection: self,
            result: None,
        };
        let mut state = self.shared.lock();
        state.closing = true;
        decide(&mut state, EndReason::LocalClose, false);
        self.shared.changed.notify_all();
        while !state.writer_done && deadline.is_none_or(|limit| Instant::now() < limit) {
            state = self.shared.wait(state, deadline);
        }
        drop(state);
        self.shared.closer.close();
        self.shared.changed.notify_all();
        if let Some(threads) = threads {
            // A thread that panicked has ended the connection in its guard and counted itself.
            let _ = threads.writer.join();
            let _ = threads.reader.join();
        }
        // Nothing writes any more. A frame still queued, such as a last notice queued after the
        // writer had finished, did not leave.
        drop_outbound(&mut self.shared.lock());
        record.record()
    }
}
/// Records the result of the first close on every path, so that later calls and Drop never wait for ever.
struct CloseRecord<'a> {
    connection: &'a Connection,
    result: Option<u64>,
}
impl CloseRecord<'_> {
    fn record(&mut self) -> u64 {
        let result = self.connection.shared.lock().counters.unsent_frames;
        let mut closing = self
            .connection
            .close_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        closing.result = Some(result);
        self.connection.close_done.notify_all();
        self.result = Some(result);
        result
    }
}
impl Drop for CloseRecord<'_> {
    fn drop(&mut self) {
        if self.result.is_none() {
            self.record();
        }
    }
}
impl Drop for Connection {
    /// A close without draining. It never panics and waits only for the runner's threads,
    /// which the closed transport releases, and for a check function that is still running.
    fn drop(&mut self) {
        self.close(Duration::ZERO);
    }
}
/// Ends the connection when a runner thread unwinds, so that no waiter is left without an end.
struct RunnerGuard<'a> {
    shared: &'a Shared,
    reader: bool,
    /// The writer has taken a frame from the queue and not yet learned how its write ended.
    in_flight: bool,
}
impl RunnerGuard<'_> {
    fn new(shared: &Shared, reader: bool) -> RunnerGuard<'_> {
        RunnerGuard {
            shared,
            reader,
            in_flight: false,
        }
    }
}
impl Drop for RunnerGuard<'_> {
    fn drop(&mut self) {
        if !thread::panicking() {
            return;
        }
        // Lock guards of the panicking code are already gone: they were dropped further in.
        let mut state = self.shared.lock();
        state.counters.panicked_threads += 1;
        let thread = if self.reader { "reader" } else { "writer" };
        let error = peer_gone(
            state.endpoint.peer_role(),
            format!("connection {thread} thread panicked"),
        );
        decide(&mut state, EndReason::Io(error), false);
        if self.reader {
            state.endpoint.finish_reader();
            state.final_ready = true;
        } else {
            if self.in_flight {
                state.counters.unsent_frames += 1;
            }
            drop_outbound(&mut state);
            state.writer_done = true;
        }
        self.shared.changed.notify_all();
        drop(state);
        self.shared.closer.close();
        self.shared.changed.notify_all();
    }
}
fn writer_loop(
    shared: Arc<Shared>,
    mut writer: Box<dyn crate::transport::DeadlineWrite>,
    handshake_deadline: Option<Instant>,
) {
    let mut guard = RunnerGuard::new(&shared, false);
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
        // A deadline too far away to represent is no deadline. Before Ready the handshake limit
        // may come first; a timeout names the limit that expired.
        let mut deadline = Instant::now().checked_add(shared.write_timeout);
        let mut limit_ms = millis(shared.write_timeout);
        let handshake_write = state.ready.is_none() && state.end.is_none();
        if handshake_write
            && let Some(handshake) = handshake_deadline
            && deadline.is_none_or(|limit| handshake < limit)
        {
            deadline = Some(handshake);
            limit_ms = millis(shared.handshake_timeout);
        }
        if let Some(graceful) = state.graceful_deadline {
            // An end is already decided, so this limit cannot change the reason.
            deadline = Some(deadline.map_or(graceful, |limit| limit.min(graceful)));
        }
        guard.in_flight = true;
        drop(state);
        let result = writer.write_all(&frame.wire, deadline);
        guard.in_flight = false;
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
                        limit_ms,
                        "frame write deadline exceeded",
                    ))
                } else {
                    EndReason::Io(peer_gone(
                        state.endpoint.peer_role(),
                        format!("stream write failed: {}", io_detail(&error)),
                    ))
                };
                // The transport does not close itself on a failed write. The reason is decided
                // first and the transport closed afterwards, so the read that this close releases
                // finds the end decided and cannot report its own error instead.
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
    state.endpoint.finish_reader();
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
    let _guard = RunnerGuard::new(&shared, true);
    let expected_peer = shared.lock().endpoint.peer_role().to_owned();
    // A deadline too far away to represent is no deadline.
    let deadline = created.checked_add(shared.handshake_timeout);
    // This clock reads 0 when the stream was created: the limit counts from there, not from
    // the start of this thread.
    let mut handshake = Handshake::started_at(
        Monotonic(created),
        0,
        local.clone(),
        required,
        Some(&expected_peer),
    );
    handshake.limit_ms = millis(shared.handshake_timeout);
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
    // The handshake failed: no later message of this peer reaches the host.
    let mut refused = false;
    // The decoder stopped at a fatal framing error. Only a local close keeps this thread
    // reading then, so that the peer can drain; what it reads is discarded without decoding.
    let mut stopped = false;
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
        let read = reader.read(&mut buffer, if ready { None } else { deadline });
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
                        millis(shared.handshake_timeout),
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
        if stopped {
            continue;
        }
        let (events, fatal, diagnostic) = {
            let mut state = shared.lock();
            let events = state.endpoint.feed(&buffer[..count]);
            // The decoder was running before this feed, so a fatal error now is one that this
            // feed produced, and it is handled exactly once.
            let fatal = state.endpoint.is_fatal();
            let diagnostic = if fatal {
                stopped = true;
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
                    .unwrap_or_else(|| {
                        malformed(state.endpoint.peer_role(), "fatal framing error")
                    });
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
        for event in events {
            if !ready && !fatal && !refused {
                match handshake_event(&shared, &mut handshake, &mut side, &local, pid, event) {
                    Ok(Some(value)) => {
                        ready = true;
                        deliver(&shared, ConnectionEvent::Ready(value), false);
                    }
                    Ok(None) => {}
                    Err(()) => refused = true,
                }
            } else if !ready {
                // The handshake failed or the stream broke before it completed: of this peer the
                // host gets diagnostics only. Its automatic replies are not sent either.
                match event {
                    Event::ProtocolError(error) => deliver(
                        &shared,
                        ConnectionEvent::Event(Event::ProtocolError(error)),
                        true,
                    ),
                    Event::Reply(_) => {}
                    Event::Message(_) | Event::Clock(_) | Event::UnknownNotification { .. } => {
                        shared.lock().counters.discarded_events += 1;
                    }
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
                let id = match request {
                    Envelope::Request { id, .. } => id.clone(),
                    _ => unreachable!(),
                };
                let result = handshake.answer_checked(request, run.to_string(), |hello| {
                    // A panic is the host's fault, like an invalid error object: the hello is
                    // refused with an error naming the local role. The check is consumed here,
                    // so nothing observes its state after the panic.
                    let error = panic::catch_unwind(AssertUnwindSafe(|| check(hello, pid)))
                        .unwrap_or_else(|_| {
                            Err(malformed(&local.role.0, "hello check function panicked"))
                        });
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
                        // The hello result is never replaced by an error response. When it does
                        // not fit our own maximum or the one the client announced, both sides end
                        // with that error; the small error response still reaches the client.
                        let client_max = peer.max_message_bytes as usize;
                        let preview = shared.lock().endpoint.preview_reply(&reply).and_then(
                            |size| match size > client_max {
                                true => Err(message_too_large(
                                    size,
                                    client_max,
                                    "hello result exceeds the peer's maximum",
                                )),
                                false => Ok(size),
                            },
                        );
                        if let Err(error) = preview {
                            let refusal = Envelope::Error {
                                id: Some(id),
                                error: RpcError::protocol(constants::INTERNAL_ERROR, error.clone()),
                            };
                            refuse(shared, error, Some(refusal), None);
                            return Err(());
                        }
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
                        let is_timeout = handshake.state == crate::HandshakeState::TimedOut;
                        let reason = is_timeout.then(|| EndReason::Timeout(error.clone()));
                        let reply = (!is_timeout).then(|| Envelope::Error {
                            id: Some(id),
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

    fn test_hello(role: &str) -> Hello {
        Hello {
            protocol: utai_protocol::types::ProtocolVersion { major: 0, minor: 1 },
            role: utai_protocol::types::Role(role.into()),
            instance: "test".into(),
            pid: std::process::id(),
            process_start_time: "1".into(),
            build_id: "test".into(),
            capabilities: vec![],
            max_message_bytes: 10000,
            qpc_frequency: 10000000,
        }
    }

    #[test]
    fn link_report_preserves_each_distinct_counter() {
        let (ours, _peer) = crate::MemoryTransport::pair();
        let connection = Connection::client(
            ours,
            test_hello("test"),
            [],
            Some("guardian"),
            None,
            ConnectionOptions::default(),
        )
        .unwrap();
        {
            let mut state = connection.shared.lock();
            state.counters.unsent_frames = 11;
            state.counters.inbound_waits = 22;
            state.counters.discarded_events = 33;
            state.counters.panicked_threads = 44;
        }
        let report = connection.link_report();
        assert_eq!(report["unsentFrames"], 11);
        assert_eq!(report["inboundWaits"], 22);
        assert_eq!(report["discardedEvents"], 33);
        assert_eq!(report["panickedThreads"], 44);
        connection.close(Duration::ZERO);
    }

    #[test]
    fn is_closed_waits_for_a_close_in_progress_to_return() {
        use std::sync::mpsc;
        let (ours, peer) = crate::MemoryTransport::pair();
        let (entered, entering) = mpsc::channel();
        let (release, releasing) = mpsc::channel();
        let server = Arc::new(
            Connection::server(
                ours,
                test_hello("guardian"),
                [],
                Some("test"),
                crate::RunId::parse("0123456789abcdef0123456789abcdef").unwrap(),
                move |_, _| {
                    entered.send(()).unwrap();
                    releasing
                        .recv_timeout(Duration::from_secs(10))
                        .expect("release hello check deadline");
                    Ok(())
                },
                ConnectionOptions::default(),
            )
            .unwrap(),
        );
        let client = Connection::client(
            peer,
            test_hello("test"),
            [],
            Some("guardian"),
            None,
            ConnectionOptions::default(),
        )
        .unwrap();
        entering
            .recv_timeout(Duration::from_secs(5))
            .expect("hello check entry deadline");
        assert!(!server.is_closed(), "close has not started");
        let closing = server.clone();
        let (done, finished) = mpsc::channel();
        let closer = thread::spawn(move || {
            closing.close(Duration::ZERO);
            done.send(()).unwrap();
        });
        let until = Instant::now() + Duration::from_secs(5);
        while !server.close_state.lock().unwrap().started {
            assert!(Instant::now() < until, "close started deadline");
            thread::sleep(Duration::from_millis(1));
        }
        assert!(
            !server.is_closed(),
            "close in progress must not count as closed"
        );
        assert!(matches!(
            finished.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        release.send(()).unwrap();
        finished
            .recv_timeout(Duration::from_secs(5))
            .expect("close returned deadline");
        closer.join().unwrap();
        assert!(server.is_closed(), "close returned");
        client.close(Duration::ZERO);
    }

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

    #[test]
    fn reported_limits_stay_within_safe_json_integers() {
        let limit = millis(Duration::MAX);
        assert_eq!(limit, 9_007_199_254_740_991);
        let reason = timeout("test", limit, "no deadline");
        let notice = protocol_notice(reason, "guardian");
        assert!(envelope::encode(&notice, "guardian").is_ok());
    }

    #[test]
    fn poisoned_state_lock_is_recovered() {
        use utai_protocol::types::{Heartbeat, ProtocolVersion, Role};
        let local = Hello {
            protocol: ProtocolVersion { major: 0, minor: 1 },
            role: Role("test".into()),
            instance: "test".into(),
            pid: std::process::id(),
            process_start_time: "1".into(),
            build_id: "test".into(),
            capabilities: vec![],
            max_message_bytes: 10000,
            qpc_frequency: 10000000,
        };
        let (ours, peer) = crate::MemoryTransport::pair();
        let connection = Connection::client(
            ours,
            local,
            [],
            Some("guardian"),
            None,
            ConnectionOptions::default(),
        )
        .unwrap();
        let shared = connection.shared.clone();
        let poisoner = thread::spawn(move || {
            let _state = shared.lock();
            panic!("poison the state lock");
        });
        assert!(poisoner.join().is_err());
        assert!(connection.shared.state.is_poisoned());
        // Every entry point still works, and the peer's close ends the connection as usual.
        let _ = connection.counters();
        let _ = connection.stats();
        let heartbeat = Heartbeat {
            seq: 1,
            sent_qpc: 0,
            busy: None,
        };
        assert!(matches!(
            connection
                .sender()
                .send_notification::<methods::SessionHeartbeatMethod>(&heartbeat, SendWait::NoWait),
            Err(SendError::NoRoom)
        ));
        drop(peer);
        let deadline = Instant::now() + Duration::from_secs(5);
        assert!(matches!(
            connection.next_event(Some(deadline)),
            Some(ConnectionEvent::Ended(EndReason::PeerClosed(_)))
        ));
        let unsent = connection.close(Duration::ZERO);
        assert_eq!(connection.close(Duration::ZERO), unsent);
    }
}
