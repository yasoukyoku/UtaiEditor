// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell's connection to core, on a thread of its own. It connects, says hello, checks that the peer is core, hands
//! what core sends to the main thread one batch at a time, and connects again when core is gone. It sends nothing: the
//! main thread is the only sender on the connection (docs/dev/protocol.md, "Relays").
use crate::SHELL;
use crate::core_relay::{CORE, LinkEvent};
use serde_json::{Value, json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, EndReason, Event, PeerHello, RunId, Sender,
    Transport, malformed, peer_gone,
};
use utai_log::without_system_text;
use utai_protocol::constants::*;
use utai_protocol::types::{ErrorObject, Hello};

/// The link's waits; the shell uses `Timing::default()`, tests shorter ones.
#[derive(Clone)]
pub struct Timing {
    /// Pauses between failed attempts, the last one repeated.
    pub steps: Vec<Duration>,
    /// The pause after a cause that the next attempt will meet again, such as another protocol version.
    pub refused: Duration,
    /// A connection that stayed up this long starts the pauses over.
    pub stable: Duration,
    /// While the link is not up, the main thread hears from it at least this often.
    pub tick: Duration,
    /// Messages of core handed over at once at most. The cap counts messages only, since the connection does not give
    /// their sizes; each is at most MAX_MESSAGE_BYTES.
    pub batch: usize,
    pub options: ConnectionOptions,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            steps: [100, 250, 500, 1000].map(Duration::from_millis).to_vec(),
            refused: Duration::from_millis(5000),
            stable: Duration::from_millis(5000),
            tick: Duration::from_millis(250),
            batch: 64,
            options: ConnectionOptions::default(),
        }
    }
}

/// After a full batch the main thread is left this long with no post queued before the next one comes, so that its
/// event loop serves the windows' input, which Windows hands out only when no posted message waits.
const YIELD: Duration = Duration::from_millis(1);
/// A connection that ended by itself may still be writing its last notice to core (the protocol error of a fatal
/// framing error); it gets this long before it is closed.
const DRAIN: Duration = Duration::from_secs(1);

/// Opens a stream to core: the pipe in the shell, a memory stream in tests.
pub trait Connect: Send + 'static {
    type Stream: Transport;
    fn connect(&mut self) -> Result<Self::Stream, ErrorObject>;
}

/// Hands a batch to the main thread. `release` must be dropped once the batch has been handled, or when it never will be;
/// until then the link hands over nothing else. Returns false when the main thread is gone.
pub trait Post: Send + 'static {
    fn post(&self, batch: Vec<LinkEvent<Sender>>, release: Release) -> bool;
}

/// One batch at a time: the link thread waits here until the main thread has handled the last one, so that a core that
/// sends faster than the windows take is held back by the connection's queue instead of filling the main thread's.
#[derive(Default)]
struct Gate {
    state: Mutex<GateState>,
    changed: Condvar,
}
#[derive(Default)]
struct GateState {
    busy: bool,
    stopped: bool,
}
impl Gate {
    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn acquire(self: &Arc<Self>) -> Option<Release> {
        let mut state = self.lock();
        while state.busy && !state.stopped {
            state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        if state.stopped {
            return None;
        }
        state.busy = true;
        Some(Release(self.clone()))
    }
    fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }
    fn stopped(&self) -> bool {
        self.lock().stopped
    }
    /// Waits this long unless the link is stopped meanwhile; returns false then.
    fn sleep(&self, pause: Duration) -> bool {
        let until = Instant::now() + pause;
        let mut state = self.lock();
        while !state.stopped {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        false
    }
}
/// Frees the gate when dropped, also when the batch it came with is dropped unhandled.
pub struct Release(Arc<Gate>);
impl Drop for Release {
    fn drop(&mut self) {
        self.0.lock().busy = false;
        self.0.changed.notify_all();
    }
}

/// The connection to core and who ends it. Whoever takes it out of the slot closes it and writes its counts, so that a
/// connection that reached Ready leaves exactly one line, also when the shell ends while the link thread ends it.
struct Current {
    slot: Mutex<Slot>,
    changed: Condvar,
    report: Box<dyn Fn(Value) + Send + Sync>,
}
enum Slot {
    Empty,
    Open(Arc<Connection>, u64),
    Ending,
}
impl Current {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Closes the connection that is open and reports it; true if there was one. If another thread is at it, waits
    /// until that has reported, but not longer than it can take.
    fn end(&self, drain: Duration) -> bool {
        self.end_locked(self.lock(), drain)
    }
    fn end_locked(&self, mut slot: MutexGuard<'_, Slot>, drain: Duration) -> bool {
        match std::mem::replace(&mut *slot, Slot::Ending) {
            Slot::Open(connection, generation) => {
                drop(slot);
                self.close(&connection, generation, drain);
                *self.lock() = Slot::Empty;
                self.changed.notify_all();
                true
            }
            Slot::Empty => {
                *slot = Slot::Empty;
                false
            }
            Slot::Ending => {
                let until = Instant::now() + 2 * DRAIN;
                while matches!(*slot, Slot::Ending) && Instant::now() < until {
                    let left = until.saturating_duration_since(Instant::now());
                    slot = self
                        .changed
                        .wait_timeout(slot, left)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                false
            }
        }
    }
    fn close(&self, connection: &Connection, generation: u64, drain: Duration) {
        connection.close(drain);
        // A handshake that did not finish has no line, as in the other processes.
        if let Ok(ready) = connection.wait_ready(Some(Instant::now())) {
            let (role, pid) = match &ready.peer {
                PeerHello::Server(r) => (&r.role.0, r.pid),
                PeerHello::Client(h) => (&h.role.0, h.pid),
            };
            let mut report = connection.link_report();
            report["peer"] = json!(role);
            report["peerPid"] = json!(pid);
            report["generation"] = json!(generation);
            (self.report)(report);
        }
    }
}

/// What the shell keeps of the link: enough to stop it.
pub struct Handle {
    gate: Arc<Gate>,
    current: Arc<Current>,
}
impl Handle {
    /// Stops the link, closes its connection at once and reports it; true if one was open. The thread itself is not
    /// waited for: it ends with the process.
    pub fn stop(&self) -> bool {
        // The slot is held while the gate is stopped: the link thread, which that wakes, must not take the connection
        // first, or the stop would not know that one was open.
        let slot = self.current.lock();
        self.gate.stop();
        self.current.end_locked(slot, Duration::ZERO)
    }
}
/// Stops the link whose handle is stored there. The handle stays in its place, so that a second caller on another thread
/// waits until the first has closed and reported the connection.
pub fn stop_stored(link: &Mutex<Option<Arc<Handle>>>) -> bool {
    let handle = link.lock().unwrap_or_else(|e| e.into_inner()).clone();
    handle.is_some_and(|handle| handle.stop())
}

/// Starts the link thread. `report` gets the counts of each connection that reached Ready, once, after it was closed; it
/// may be called on any thread.
pub fn start(
    connect: impl Connect,
    post: impl Post,
    report: impl Fn(Value) + Send + Sync + 'static,
    hello: Hello,
    run: RunId,
    timing: Timing,
) -> std::io::Result<Handle> {
    let gate = Arc::new(Gate::default());
    let current = Arc::new(Current {
        slot: Mutex::new(Slot::Empty),
        changed: Condvar::new(),
        report: Box::new(report),
    });
    let link = Link {
        connect,
        post,
        hello,
        run,
        timing,
        gate: gate.clone(),
        current: current.clone(),
    };
    std::thread::Builder::new()
        .name("core-link".into())
        .spawn(move || link.run())?;
    Ok(Handle { gate, current })
}

struct Link<C, P> {
    connect: C,
    post: P,
    hello: Hello,
    run: RunId,
    timing: Timing,
    gate: Arc<Gate>,
    current: Arc<Current>,
}

/// A cause that the next attempt will meet again: another protocol version or a missing capability, a peer that says it
/// is not core or belongs to another run, a malformed handshake, or a pipe of another owner or integrity level.
pub fn permanent(error: &ErrorObject) -> bool {
    match error.code.as_str() {
        PROTOCOL_VERSION_MISMATCH | PROTOCOL_CAPABILITY_MISSING | IPC_FRAME_MALFORMED => true,
        IPC_CONNECTION_FAILED => error.params.get("os_error") == Some(&json!(5)),
        _ => false,
    }
}
/// The pause before the next attempt, and the count of failures after it. `failures` counts the failures since the link
/// was last stable; `stayed_up` is how long the connection that just ended was up, or None after a failed attempt.
pub fn backoff(
    timing: &Timing,
    failures: usize,
    permanent: bool,
    stayed_up: Option<Duration>,
) -> (Duration, usize) {
    let failures = match stayed_up {
        Some(up) if up >= timing.stable => 0,
        _ => failures,
    };
    let last = timing.steps.len().saturating_sub(1);
    let pause = match permanent {
        true => timing.refused,
        false => timing
            .steps
            .get(failures.min(last))
            .copied()
            .unwrap_or_default(),
    };
    (pause, failures + 1)
}
fn reason_name(reason: &EndReason) -> &'static str {
    match reason {
        EndReason::LocalClose => "localClose",
        EndReason::PeerClosed(_) => "peerClosed",
        EndReason::TruncatedFrame(_) => "truncatedFrame",
        EndReason::Io(_) => "io",
        EndReason::FatalFraming(_) => "fatalFraming",
        EndReason::Timeout(_) => "timeout",
        EndReason::Refused(_) => "refused",
    }
}

impl<C: Connect, P: Post> Link<C, P> {
    fn run(mut self) {
        let served = catch_unwind(AssertUnwindSafe(|| self.serve()));
        if let Err(panic) = served {
            let message = panic
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic without a message".into());
            // The message reaches the log and the pages.
            let message = without_system_text(&message);
            self.send(vec![LinkEvent::Failed { message }]);
        }
        self.current.end(Duration::ZERO);
    }

    /// Hands a batch over when the last one has been handled; false when the link is stopped or the main thread gone.
    fn send(&self, batch: Vec<LinkEvent<Sender>>) -> bool {
        self.send_after(batch, Duration::ZERO)
    }
    /// The same, `pause` after the last batch has been handled.
    fn send_after(&self, batch: Vec<LinkEvent<Sender>>, pause: Duration) -> bool {
        let Some(release) = self.gate.acquire() else {
            return false;
        };
        if !pause.is_zero() && !self.gate.sleep(pause) {
            return false;
        }
        self.post.post(batch, release)
    }

    /// Waits, telling the main thread at every tick; false when the link is stopped.
    fn pause(&self, pause: Duration) -> bool {
        let until = Instant::now() + pause;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            if !self.gate.sleep(left.min(self.timing.tick)) || !self.send(vec![LinkEvent::Tick]) {
                return false;
            }
        }
    }

    fn serve(&mut self) {
        let (mut generation, mut failures, mut attempts) = (0, 0, 0);
        while !self.gate.stopped() {
            attempts += 1;
            let (connection, peer) = match self.attempt(generation + 1) {
                Ok(up) => up,
                Err((error, permanent)) => {
                    let pause;
                    (pause, failures) = backoff(&self.timing, failures, permanent, None);
                    let event = LinkEvent::Unreachable {
                        error,
                        permanent,
                        attempts,
                    };
                    if !self.send(vec![event]) || !self.pause(pause) {
                        return;
                    }
                    continue;
                }
            };
            generation += 1;
            let up = LinkEvent::Up {
                generation,
                sender: connection.sender(),
                peer,
                attempts,
            };
            let since = Instant::now();
            attempts = 0;
            if !self.send(vec![up]) {
                return;
            }
            let Some(reason) = self.pump(&connection, generation) else {
                return;
            };
            if matches!(reason, EndReason::LocalClose) || self.gate.stopped() {
                return;
            }
            let pause;
            (pause, failures) = backoff(&self.timing, failures, false, Some(since.elapsed()));
            if !self.pause(pause) {
                return;
            }
        }
    }

    /// One attempt: a stream, a hello, and a peer that says it is core. `generation` is the number the connection gets
    /// if it comes up.
    fn attempt(
        &mut self,
        generation: u64,
    ) -> Result<(Arc<Connection>, Value), (ErrorObject, bool)> {
        let fail = |error: ErrorObject| {
            let permanent = permanent(&error);
            (error, permanent)
        };
        let stream = self.connect.connect().map_err(fail)?;
        let connection = {
            // Made while the slot is held, so that a stop either finds the connection or prevents it.
            let mut slot = self.current.lock();
            if self.gate.stopped() {
                return Err((peer_gone(CORE, "the shell is closing"), false));
            }
            let required: [String; 0] = [];
            let connection = Connection::client(
                stream,
                self.hello.clone(),
                required,
                Some(CORE),
                Some(self.run.clone()),
                self.timing.options.clone(),
            )
            // The hello of this process is refused by its own checks, so it would be at every attempt.
            .map_err(|e| (e, true))?;
            let connection = Arc::new(connection);
            *slot = Slot::Open(connection.clone(), generation);
            connection
        };
        let mut cause = None;
        loop {
            match connection.next_event(Some(Instant::now() + self.timing.tick)) {
                Some(ConnectionEvent::Ready(ready)) => {
                    let (role, instance, build, protocol) = match &ready.peer {
                        PeerHello::Server(r) => (&r.role.0, &r.instance, &r.build_id, &r.protocol),
                        PeerHello::Client(h) => (&h.role.0, &h.instance, &h.build_id, &h.protocol),
                    };
                    if role != CORE {
                        let detail = format!("the peer of the core pipe says that it is {role}");
                        let error = malformed(role, detail);
                        self.current.end(Duration::ZERO);
                        return Err((error, true));
                    }
                    let peer = json!({
                        "role": role,
                        "instance": instance,
                        "buildId": build,
                        "protocol": protocol,
                        "pid": ready.peer_process_id,
                    });
                    return Ok((connection, peer));
                }
                Some(ConnectionEvent::Ended(reason)) => {
                    self.current.end(DRAIN);
                    let error = reason.error().cloned().or(cause).unwrap_or_else(|| {
                        peer_gone(CORE, "the connection ended during the handshake")
                    });
                    return Err(fail(error));
                }
                Some(ConnectionEvent::Event(Event::ProtocolError(error))) => cause = Some(error),
                Some(ConnectionEvent::Event(_)) => {}
                None => {
                    if !self.send(vec![LinkEvent::Tick]) {
                        self.current.end(Duration::ZERO);
                        return Err((peer_gone(CORE, "the shell is closing"), false));
                    }
                }
            }
        }
    }

    /// Hands core's messages over until the connection ends; None when the link is stopped or the main thread gone.
    fn pump(&mut self, connection: &Arc<Connection>, generation: u64) -> Option<EndReason> {
        let mut pause = Duration::ZERO;
        loop {
            let mut batch = Vec::new();
            let mut end = None;
            let mut next = connection.next_event(None);
            while let Some(event) = next.take() {
                match event {
                    ConnectionEvent::Event(event) => {
                        batch.push(LinkEvent::Core { generation, event })
                    }
                    ConnectionEvent::Ended(reason) => {
                        end = Some(reason);
                        break;
                    }
                    ConnectionEvent::Ready(_) => {}
                }
                if batch.len() < self.timing.batch {
                    next = connection.next_event(Some(Instant::now()));
                }
            }
            if let Some(reason) = end {
                self.current.end(DRAIN);
                batch.push(LinkEvent::Down {
                    generation,
                    reason: reason_name(&reason).into(),
                    error: reason.error().cloned(),
                });
                return self.send_after(batch, pause).then_some(reason);
            }
            let full = batch.len() >= self.timing.batch;
            if !batch.is_empty() && !self.send_after(batch, pause) {
                return None;
            }
            pause = if full { YIELD } else { Duration::ZERO };
        }
    }
}

/// The pipe to core of this run.
pub struct PipeToCore {
    pub name: utai_ipc::pipe::PipeName,
    /// How long a busy pipe is waited for; a missing one fails at once, and the link tries again later either way.
    pub wait: Duration,
}
impl Connect for PipeToCore {
    type Stream = utai_ipc::pipe::PipeStream;
    fn connect(&mut self) -> Result<Self::Stream, ErrorObject> {
        let deadline = Instant::now() + self.wait;
        utai_ipc::pipe::connect(&self.name, SHELL, Some(CORE), Some(deadline))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use utai_ipc::{Envelope, MemoryTransport, SendWait, connection_failed};
    use utai_protocol::methods::SettingsChangedMethod;
    use utai_protocol::types::{ProtocolVersion, Role, SettingsChanged};

    /// Ends the test process when a test hangs, so that a deadlock fails instead of stopping the run.
    struct Watchdog(Option<mpsc::Sender<()>>);
    impl Watchdog {
        fn new(name: &'static str) -> Self {
            let (tx, rx) = mpsc::channel::<()>();
            std::thread::spawn(move || {
                if let Err(mpsc::RecvTimeoutError::Timeout) =
                    rx.recv_timeout(Duration::from_secs(60))
                {
                    // Not eprintln: the test harness captures that, and the exit would lose it.
                    use std::io::Write;
                    let _ = writeln!(std::io::stderr(), "watchdog expired: {name}");
                    std::process::exit(1);
                }
            });
            Self(Some(tx))
        }
    }
    impl Drop for Watchdog {
        fn drop(&mut self) {
            self.0.take();
        }
    }

    fn hello(role: &str) -> Hello {
        Hello {
            protocol: ProtocolVersion {
                major: PROTOCOL_MAJOR as u16,
                minor: PROTOCOL_MINOR as u16,
            },
            role: Role(role.into()),
            instance: "test".into(),
            pid: std::process::id(),
            process_start_time: "1".into(),
            build_id: "test".into(),
            capabilities: vec![],
            max_message_bytes: MAX_MESSAGE_BYTES as u32,
            qpc_frequency: 10_000_000,
        }
    }
    fn timing() -> Timing {
        Timing {
            steps: vec![Duration::from_millis(10)],
            refused: Duration::from_millis(20),
            stable: Duration::from_secs(60),
            tick: Duration::from_millis(20),
            batch: 4,
            options: ConnectionOptions::default(),
        }
    }

    /// Hands out the streams that the test makes; without one, the attempt fails like a missing pipe.
    struct Streams(mpsc::Receiver<MemoryTransport>);
    impl Connect for Streams {
        type Stream = MemoryTransport;
        fn connect(&mut self) -> Result<MemoryTransport, ErrorObject> {
            self.0
                .recv_timeout(Duration::from_millis(5))
                .map_err(|_| connection_failed(CORE, 2, "no stream"))
        }
    }
    type Batch = (Vec<LinkEvent<Sender>>, Release);
    struct Channel(mpsc::Sender<Batch>);
    impl Post for Channel {
        fn post(&self, batch: Vec<LinkEvent<Sender>>, release: Release) -> bool {
            self.0.send((batch, release)).is_ok()
        }
    }

    struct Test {
        streams: mpsc::Sender<MemoryTransport>,
        batches: mpsc::Receiver<Batch>,
        reports: mpsc::Receiver<Value>,
        handle: Arc<Handle>,
        run: RunId,
        _watchdog: Watchdog,
    }
    fn start_test(name: &'static str) -> Test {
        start_with(name, Channel, || {})
    }
    /// `post` makes the way to the main thread; `before` runs before a report is taken.
    fn start_with<P: Post>(
        name: &'static str,
        post: impl FnOnce(mpsc::Sender<Batch>) -> P,
        before: impl Fn() + Send + Sync + 'static,
    ) -> Test {
        let watchdog = Watchdog::new(name);
        let (streams, given) = mpsc::channel();
        let (posts, batches) = mpsc::channel();
        let (reporter, reports) = mpsc::channel();
        let run = RunId::generate().unwrap();
        let handle = start(
            Streams(given),
            post(posts),
            move |report| {
                before();
                let _ = reporter.send(report);
            },
            hello("shell"),
            run.clone(),
            timing(),
        )
        .map(Arc::new)
        .unwrap();
        Test {
            streams,
            batches,
            reports,
            handle,
            run,
            _watchdog: watchdog,
        }
    }
    impl Test {
        /// A peer on a new stream, announcing the given role.
        fn serve(&self, role: &str) -> Connection {
            self.serve_hello(hello(role))
        }
        fn serve_hello(&self, hello: Hello) -> Connection {
            let (client, server) = MemoryTransport::pair();
            let required: [String; 0] = [];
            let peer = Connection::server(
                server,
                hello,
                required,
                Some(SHELL),
                self.run.clone(),
                |_, _| Ok(()),
                ConnectionOptions::default(),
            )
            .unwrap();
            self.streams.send(client).unwrap();
            peer
        }
        /// The counts of the next connection that was closed: generation, peer and messages of core, after a check of
        /// the rest.
        fn report(&self) -> (u64, String, u64) {
            let report = self.reports.recv_timeout(Duration::from_secs(20)).unwrap();
            assert_eq!(report["peerPid"], std::process::id(), "{report}");
            assert_eq!(report["uncountedFrames"], 0, "{report}");
            let rows = &report["stats"]["byMethod"];
            assert!(
                rows["session.hello"]["bytesOut"].as_u64() > Some(0),
                "{report}"
            );
            (
                report["generation"].as_u64().unwrap(),
                report["peer"].as_str().unwrap().into(),
                rows["settings.changed"]["msgsIn"].as_u64().unwrap_or(0),
            )
        }
        /// Waits until the link thread has ended; then nothing can report any more.
        fn finish(self) {
            let Self {
                batches,
                reports,
                handle,
                ..
            } = self;
            loop {
                match batches.recv_timeout(Duration::from_secs(20)) {
                    Ok(_) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => panic!("the link thread did not end"),
                }
            }
            drop(handle);
            assert_eq!(reports.recv().ok(), None, "a connection was reported twice");
        }
        /// The next event that is not a tick or an unreachable attempt, with the batches before it released.
        fn next(&self) -> LinkEvent<Sender> {
            loop {
                let (batch, _release) = self.batches.recv_timeout(Duration::from_secs(20)).unwrap();
                let wanted = batch
                    .into_iter()
                    .find(|e| !matches!(e, LinkEvent::Tick | LinkEvent::Unreachable { .. }));
                if let Some(event) = wanted {
                    return event;
                }
            }
        }
    }
    fn name(event: &LinkEvent<Sender>) -> String {
        match event {
            LinkEvent::Up { generation, .. } => format!("up {generation}"),
            LinkEvent::Core { generation, event } => match event {
                Event::Message(Envelope::Notification { method, .. }) => {
                    format!("core {generation} {method}")
                }
                other => format!("core {generation} {other:?}"),
            },
            LinkEvent::Down {
                generation, reason, ..
            } => format!("down {generation} {reason}"),
            LinkEvent::Unreachable {
                error, permanent, ..
            } => format!("unreachable {} {permanent}", error.code),
            LinkEvent::Tick => "tick".into(),
            LinkEvent::Failed { message } => format!("failed {message}"),
        }
    }
    fn notify(peer: &Connection, n: u64) {
        let params = SettingsChanged {
            key: "core".into(),
            value: json!(n),
        };
        peer.sender()
            .send_notification::<SettingsChangedMethod>(&params, SendWait::UntilEnd)
            .unwrap();
    }

    #[test]
    fn the_link_hands_core_s_messages_over_and_connects_again_after_a_loss() {
        let test = start_test("link: connect again");
        let peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        notify(&peer, 1);
        assert_eq!(name(&test.next()), "core 1 settings.changed");
        peer.close(Duration::ZERO);
        assert!(name(&test.next()).starts_with("down 1"));
        assert_eq!(test.report(), (1, CORE.into(), 1));
        let again = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 2");
        notify(&again, 2);
        assert_eq!(name(&test.next()), "core 2 settings.changed");
        notify(&again, 3);
        assert_eq!(name(&test.next()), "core 2 settings.changed");
        assert!(test.handle.stop());
        assert_eq!(test.report(), (2, CORE.into(), 2));
        test.finish();
    }

    #[test]
    fn a_stop_after_core_is_gone_still_leaves_one_report() {
        let test = start_test("link: stop after loss");
        let peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        notify(&peer, 1);
        // The main thread is busy with this batch, so it never hears that the connection ended.
        let held = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
        peer.close(Duration::ZERO);
        assert_eq!(test.report(), (1, CORE.into(), 1));
        assert!(!test.handle.stop(), "the link thread has closed it");
        drop(held);
        test.finish();
    }

    #[test]
    fn a_stop_while_the_link_waits_for_the_main_thread_leaves_one_report() {
        for _ in 0..50 {
            let test = start_test("link: stop at the gate");
            let peer = test.serve(CORE);
            assert_eq!(name(&test.next()), "up 1");
            notify(&peer, 1);
            let held = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            // Both threads may now end the connection.
            peer.close(Duration::ZERO);
            test.handle.stop();
            // Nothing is waited for: the shell ends right after the stop.
            assert_eq!(test.reports.try_iter().count(), 1);
            drop(held);
            test.finish();
        }
    }

    #[test]
    fn a_stop_holds_the_connection_before_it_wakes_the_link_thread() {
        let test = start_test("link: order of a stop");
        let _peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        let handle = &test.handle;
        std::thread::scope(|scope| {
            // Taken in here: a failed assertion then frees it before the scope waits for the thread.
            let slot = handle.current.lock();
            let (begin, begun) = mpsc::channel();
            let stop = scope.spawn(move || {
                begin.send(()).unwrap();
                handle.stop()
            });
            begun.recv_timeout(Duration::from_secs(20)).unwrap();
            std::thread::sleep(Duration::from_millis(50));
            assert!(!handle.gate.stopped(), "the link thread could end it first");
            drop(slot);
            assert!(stop.join().unwrap());
        });
        assert_eq!(test.reports.try_iter().count(), 1);
        test.finish();
    }

    #[test]
    fn a_second_stop_waits_for_the_report_of_the_first() {
        let (entered, at_report) = mpsc::channel();
        let slow = move || {
            let _ = entered.send(());
            std::thread::sleep(Duration::from_millis(300));
        };
        let test = start_with("link: two stops", Channel, slow);
        let _peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        let stored = Mutex::new(Some(test.handle.clone()));
        std::thread::scope(|scope| {
            let first = scope.spawn(|| stop_stored(&stored));
            at_report.recv_timeout(Duration::from_secs(20)).unwrap();
            assert!(!stop_stored(&stored), "the first has ended it");
            // Nothing is waited for: the process may end now.
            assert_eq!(test.reports.try_iter().count(), 1);
            assert!(first.join().unwrap());
        });
        drop(stored);
        test.finish();
    }

    #[test]
    fn a_stop_while_the_pipe_opens_prevents_the_connection() {
        struct Slow(mpsc::Sender<()>, mpsc::Receiver<MemoryTransport>);
        impl Connect for Slow {
            type Stream = MemoryTransport;
            fn connect(&mut self) -> Result<MemoryTransport, ErrorObject> {
                self.0.send(()).unwrap();
                Ok(self.1.recv_timeout(Duration::from_secs(20)).unwrap())
            }
        }
        let _watchdog = Watchdog::new("link: stop while the pipe opens");
        let (opening, opens) = mpsc::channel();
        let (stream, given) = mpsc::channel();
        let (posts, batches) = mpsc::channel();
        let run = RunId::generate().unwrap();
        let none = |report| panic!("{report}");
        let connect = Slow(opening, given);
        let handle = start(connect, Channel(posts), none, hello("shell"), run, timing()).unwrap();
        opens.recv_timeout(Duration::from_secs(20)).unwrap();
        // While the slot is held nothing may be made of the stream: no hello comes.
        let slot = handle.current.lock();
        let (client, server) = MemoryTransport::pair();
        let mut reader = server.into_parts().reader;
        stream.send(client).unwrap();
        let until = Some(Instant::now() + Duration::from_millis(300));
        let early = reader.read(&mut [0; 16], until);
        assert_eq!(early.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        handle.gate.stop();
        drop(slot);
        // The link thread finds the gate stopped, drops the stream and ends.
        while !matches!(
            batches.recv_timeout(Duration::from_secs(20)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ) {}
        assert!(!handle.stop(), "there was no connection");
        let until = Some(Instant::now() + Duration::from_secs(20));
        assert_eq!(reader.read(&mut [0; 16], until).unwrap_or(0), 0);
    }

    #[test]
    fn a_stop_waits_until_the_link_thread_has_reported() {
        let (entered, at_report) = mpsc::channel();
        let slow = move || {
            let _ = entered.send(());
            std::thread::sleep(Duration::from_millis(300));
        };
        let test = start_with("link: stop during a report", Channel, slow);
        let peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        peer.close(Duration::ZERO);
        at_report.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(!test.handle.stop(), "the link thread is closing it");
        assert_eq!(test.reports.try_iter().count(), 1);
        test.finish();
    }

    #[test]
    fn an_unfinished_handshake_is_not_reported() {
        let test = start_test("link: no handshake");
        let (client, _silent) = MemoryTransport::pair();
        test.streams.send(client).unwrap();
        // The link waits until each batch has been handled, so take them until the attempt is open.
        let until = Instant::now() + Duration::from_secs(20);
        while !matches!(*test.handle.current.lock(), Slot::Open(..)) {
            assert!(Instant::now() < until, "no attempt");
            drop(test.batches.recv_timeout(Duration::from_millis(20)));
        }
        assert!(test.handle.stop());
        test.finish();
    }

    #[test]
    fn a_peer_that_is_not_core_is_refused_for_good() {
        let test = start_test("link: wrong role");
        let _peer = test.serve("audio");
        loop {
            let (batch, _release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            let named: Vec<_> = batch.iter().map(name).collect();
            assert!(!named.iter().any(|n| n.starts_with("up")), "{named:?}");
            if let Some(seen) = named
                .iter()
                .find(|n| n.starts_with("unreachable IPC_FRAME_MALFORMED"))
            {
                assert_eq!(seen, "unreachable IPC_FRAME_MALFORMED true");
                break;
            }
        }
    }

    #[test]
    fn a_peer_of_another_protocol_version_is_refused_for_good() {
        let test = start_test("link: other version");
        let mut other = hello(CORE);
        other.protocol.major += 1;
        let _peer = test.serve_hello(other);
        loop {
            let (batch, _release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            let named: Vec<_> = batch.iter().map(name).collect();
            assert!(!named.iter().any(|n| n.starts_with("up")), "{named:?}");
            if let Some(seen) = named
                .iter()
                .find(|n| n.starts_with("unreachable PROTOCOL_VERSION_MISMATCH"))
            {
                assert_eq!(seen, "unreachable PROTOCOL_VERSION_MISMATCH true");
                break;
            }
        }
    }

    #[test]
    fn a_pipe_of_another_owner_is_permanent_and_a_missing_pipe_is_not() {
        assert!(permanent(&connection_failed(CORE, 5, "access denied")));
        assert!(!permanent(&connection_failed(CORE, 2, "no pipe")));
        assert!(!permanent(&connection_failed(
            CORE,
            231,
            "all instances busy"
        )));
    }

    #[test]
    fn the_pauses_grow_to_the_last_step_and_start_over_after_a_stable_connection() {
        let ms = Duration::from_millis;
        let timing = Timing {
            steps: vec![ms(1), ms(2), ms(3)],
            refused: ms(50),
            stable: ms(100),
            ..timing()
        };
        let (mut failures, mut pauses) = (0, Vec::new());
        for _ in 0..5 {
            let pause;
            (pause, failures) = backoff(&timing, failures, false, None);
            pauses.push(pause);
        }
        assert_eq!(pauses, [ms(1), ms(2), ms(3), ms(3), ms(3)]);
        assert_eq!(backoff(&timing, failures, true, None), (ms(50), 6));
        // A connection that ended before it was stable goes on with the count; a stable one starts it over.
        assert_eq!(backoff(&timing, 2, false, Some(ms(99))), (ms(3), 3));
        assert_eq!(backoff(&timing, 2, false, Some(ms(100))), (ms(1), 1));
    }

    #[test]
    fn a_stop_wakes_a_link_that_waits_for_the_main_thread() {
        let test = start_test("link: stop while held");
        // Without core the link reports an attempt, then ticks; while this batch is held, the next one waits.
        let (_batch, release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        test.handle.stop();
        // The thread ends with the batch still held, and its end drops the channel.
        match test.batches.recv_timeout(Duration::from_secs(5)) {
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => panic!("the link did not end"),
            Ok(_) => panic!("a batch while the last one was held"),
        }
        drop(release);
    }

    #[test]
    fn after_a_full_batch_the_main_thread_gets_a_moment_before_the_next() {
        let test = start_test("link: yield");
        let peer = test.serve(CORE);
        let up = loop {
            let (batch, release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            if batch.iter().any(|e| matches!(e, LinkEvent::Up { .. })) {
                break release;
            }
        };
        // Queued while the main thread holds a batch, so that full batches follow.
        for n in 0..12 {
            notify(&peer, n);
        }
        std::thread::sleep(Duration::from_millis(100));
        drop(up);
        loop {
            let (batch, release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            if batch.len() < timing().batch {
                continue;
            }
            // The main thread is busy with the full batch for longer than the pause: the pause must still come after
            // the batch is handled, not while it is being handled.
            std::thread::sleep(YIELD * 20);
            let handled = Instant::now();
            drop(release);
            let (next, _release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            assert!(handled.elapsed() >= YIELD, "{:?}", handled.elapsed());
            assert!(!next.is_empty());
            break;
        }
    }

    #[test]
    fn the_pipe_of_core_is_found_when_it_is_there_and_again_after_it_was_gone() {
        use utai_ipc::pipe::{PipeListener, PipeName, PipeSuffix};
        let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Core);
        let mut pipe = PipeToCore {
            name: name.clone(),
            wait: Duration::from_millis(500),
        };
        let missing = pipe.connect().err().unwrap();
        assert_eq!(missing.code, IPC_CONNECTION_FAILED);
        assert_eq!(missing.params["os_error"], json!(2));
        assert!(!permanent(&missing));
        for round in 0..2 {
            let mut listener = PipeListener::new(name.clone(), CORE, Some(SHELL)).unwrap();
            let server = std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(10);
                listener
                    .accept(Some(deadline))
                    .map(|stream| stream.is_some())
            });
            let stream = pipe.connect();
            assert!(stream.is_ok(), "round {round}: {:?}", stream.err());
            assert_eq!(server.join().unwrap().ok(), Some(true), "round {round}");
        }
    }

    #[test]
    fn without_core_the_link_keeps_trying_and_the_main_thread_hears_from_it() {
        let test = start_test("link: no core");
        let mut seen = Vec::new();
        while seen.len() < 6 {
            let (batch, _release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            seen.extend(batch.iter().map(name));
        }
        assert!(
            seen.contains(&"unreachable IPC_CONNECTION_FAILED false".to_string()),
            "{seen:?}"
        );
        assert!(seen.contains(&"tick".to_string()), "{seen:?}");
        let peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        drop(peer);
    }

    #[test]
    fn one_batch_at_a_time() {
        let test = start_test("link: one batch");
        let peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        for n in 0..10 {
            notify(&peer, n);
        }
        let (first, release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!((1..=4).contains(&first.len()), "{}", first.len());
        // While the main thread holds a batch, nothing else comes.
        assert!(
            test.batches
                .recv_timeout(Duration::from_millis(300))
                .is_err()
        );
        drop(release);
        let mut count = first.len();
        while count < 10 {
            let (batch, _release) = test.batches.recv_timeout(Duration::from_secs(20)).unwrap();
            assert!(batch.len() <= 4);
            count += batch.len();
        }
        assert_eq!(count, 10);
    }

    #[test]
    fn a_stop_closes_the_connection_and_ends_the_thread() {
        let test = start_test("link: stop");
        let peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        assert!(test.handle.stop(), "an open connection is closed");
        assert_eq!(test.report(), (1, CORE.into(), 0));
        // The thread ends and drops its end of the channel; what it still had is not handed over.
        loop {
            match test.batches.recv_timeout(Duration::from_secs(20)) {
                Ok((batch, _)) => assert!(
                    batch.iter().all(|e| !matches!(e, LinkEvent::Up { .. })),
                    "no new connection"
                ),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => panic!("the link thread did not end"),
            }
        }
        drop(peer);
    }

    #[test]
    fn the_report_of_a_stop_has_the_frames_that_never_left() {
        let test = start_test("link: unsent");
        // The peer's events are not taken, so its queue, the stream and then the shell's queue fill up.
        let _peer = test.serve(CORE);
        let LinkEvent::Up { sender, .. } = test.next() else {
            panic!("not up");
        };
        let params = SettingsChanged {
            key: "x".repeat(100_000),
            value: json!(1),
        };
        let wait = || SendWait::Until(Instant::now() + Duration::from_millis(300));
        while sender
            .send_notification::<SettingsChangedMethod>(&params, wait())
            .is_ok()
        {}
        assert!(test.handle.stop());
        let report = test.reports.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(report["unsentFrames"].as_u64() > Some(0), "{report}");
        test.finish();
    }

    #[test]
    fn a_fault_of_the_link_is_reported() {
        struct Broken;
        impl Connect for Broken {
            type Stream = MemoryTransport;
            fn connect(&mut self) -> Result<MemoryTransport, ErrorObject> {
                panic!(
                    "broken: {}",
                    r#"Os { code: 5, kind: Other, message: "the system's text" }"#
                )
            }
        }
        let _watchdog = Watchdog::new("link: fault");
        let (posts, batches) = mpsc::channel();
        let run = RunId::generate().unwrap();
        let none = |report| panic!("{report}");
        let _handle = start(Broken, Channel(posts), none, hello("shell"), run, timing()).unwrap();
        let (batch, _release) = batches.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(
            batch.iter().map(name).collect::<Vec<_>>(),
            ["failed broken: Os { code: 5, kind: Other }"]
        );
    }

    #[test]
    fn a_fault_while_the_connection_is_up_still_leaves_its_report() {
        struct Faulty(mpsc::Sender<Batch>);
        impl Post for Faulty {
            fn post(&self, batch: Vec<LinkEvent<Sender>>, release: Release) -> bool {
                let fault = matches!(batch[0], LinkEvent::Core { .. });
                assert!(!fault, "broken on purpose");
                self.0.send((batch, release)).is_ok()
            }
        }
        let test = start_with("link: fault while up", Faulty, || {});
        let peer = test.serve(CORE);
        assert_eq!(name(&test.next()), "up 1");
        notify(&peer, 1);
        assert_eq!(name(&test.next()), "failed broken on purpose");
        assert_eq!(test.report(), (1, CORE.into(), 1));
        test.finish();
    }
}
