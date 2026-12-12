// SPDX-License-Identifier: MIT OR Apache-2.0
//! Transports, a hand-driven peer, bounded waits and an allocation counter for
//! the connection rule tests. Uses the common suite for hellos and heartbeats.
use crate::suite::{heartbeat, hello, ready, run_id};
use serde_json::json;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    collections::VecDeque,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_ipc::{
    Endpoint,
    transport::{Transport, TransportParts},
    *,
};
use utai_protocol::{methods::*, types::*};

pub type Pair = fn() -> (TransportParts, TransportParts);

/// A memory pair with small buffers, so that a peer that does not read stalls the writer soon.
pub fn memory() -> (TransportParts, TransportParts) {
    let (a, b) = MemoryTransport::pair_with_capacity(4096);
    (a.into_parts(), b.into_parts())
}
/// A connected pipe pair; the first part is the client end.
#[cfg(windows)]
pub fn pipe() -> (TransportParts, TransportParts) {
    use utai_ipc::pipe::*;
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let a = connect(&name, "test", Some("guardian"), None).unwrap();
    let b = listener.accept(None).unwrap().unwrap();
    (a.into_parts(), b.into_parts())
}
/// Every transport of this platform, with a name for failure messages.
pub fn pairs() -> Vec<(&'static str, Pair)> {
    let pairs: Vec<(&'static str, Pair)> = vec![("memory", memory)];
    #[cfg(windows)]
    let pairs = {
        let mut pairs = pairs;
        pairs.push(("pipe", pipe));
        pairs
    };
    pairs
}

/// One end of a transport driven by hand: it writes frames and decodes what it reads.
pub struct Peer {
    pub parts: TransportParts,
    pub endpoint: Endpoint,
    events: VecDeque<Event>,
}
impl Peer {
    pub fn new(parts: TransportParts, endpoint: Endpoint) -> Self {
        Self {
            parts,
            endpoint,
            events: VecDeque::new(),
        }
    }
    pub fn write(&mut self, bytes: &[u8]) {
        self.parts
            .writer
            .write_all(bytes, Some(Instant::now() + Duration::from_secs(5)))
            .unwrap();
    }
    /// The next decoded event; None at the end of the stream, after a failed read or at the deadline.
    pub fn next_until(&mut self, deadline: Instant) -> Option<Event> {
        loop {
            if let Some(event) = self.events.pop_front() {
                return Some(event);
            }
            let mut bytes = vec![0; 65536];
            match self.parts.reader.read(&mut bytes, Some(deadline)) {
                Ok(count) if count > 0 => {
                    let events = self.endpoint.feed(&bytes[..count]);
                    self.events.extend(events);
                }
                _ => return None,
            }
        }
    }
    pub fn next(&mut self) -> Event {
        self.next_until(Instant::now() + Duration::from_secs(10))
            .expect("the peer found no further event")
    }
    /// The next message that is not a heartbeat.
    pub fn next_answer(&mut self, deadline: Instant) -> Option<Envelope> {
        loop {
            match self.next_until(deadline)? {
                Event::Message(Envelope::Notification { method, .. })
                    if method == SESSION_HEARTBEAT => {}
                Event::Message(message) => return Some(message),
                other => panic!("unexpected event at the peer: {other:?}"),
            }
        }
    }
    pub fn heartbeat_bytes(&mut self, seq: u64, size: usize) -> Vec<u8> {
        self.endpoint
            .send_notification::<SessionHeartbeatMethod>(&heartbeat(seq, size))
            .unwrap()
    }
    pub fn hello_bytes(&mut self, max: u32) -> Vec<u8> {
        self.endpoint
            .send_request::<SessionHelloMethod>(Id::Number(0), &hello("test", max))
            .unwrap()
    }
}
/// The heartbeat sequence number of a message, if it is a heartbeat.
pub fn heartbeat_seq(event: &Event) -> Option<u64> {
    match event {
        Event::Message(message) => {
            envelope::typed_params::<SessionHeartbeatMethod>(message, "test")
                .ok()
                .map(|value| value.seq)
        }
        _ => None,
    }
}

/// A server connection after its handshake with a raw client that announced `peer_max`.
/// The Ready event has been taken.
pub fn served(
    parts: (TransportParts, TransportParts),
    server_max: u32,
    peer_max: u32,
    options: ConnectionOptions,
) -> (Arc<Connection>, Peer, Ready) {
    let server = Arc::new(
        Connection::server(
            parts.1,
            hello("guardian", server_max),
            [],
            Some("test"),
            run_id(),
            |_, _| Ok(()),
            options,
        )
        .unwrap(),
    );
    let mut peer = Peer::new(
        parts.0,
        Endpoint::new(peer_max as usize, 0, "test", Some("guardian")),
    );
    let bytes = peer.hello_bytes(peer_max);
    peer.write(&bytes);
    assert!(matches!(
        peer.next(),
        Event::Message(Envelope::Response { .. })
    ));
    let value = ready(&server);
    (server, peer, value)
}
/// A client connection whose raw server has read the hello request and not answered it yet.
pub fn unanswered_client(
    parts: (TransportParts, TransportParts),
    max: u32,
    options: ConnectionOptions,
) -> (Arc<Connection>, Peer, Id) {
    let client = Arc::new(
        Connection::client(
            parts.0,
            hello("test", max),
            [],
            Some("guardian"),
            None,
            options,
        )
        .unwrap(),
    );
    let mut peer = Peer::new(
        parts.1,
        Endpoint::new(max as usize, 0, "guardian", Some("test")),
    );
    let Event::Message(Envelope::Request { id, .. }) = peer.next() else {
        panic!("hello request")
    };
    (client, peer, id)
}
/// The raw server answers the client's hello.
pub fn answer_hello(peer: &mut Peer, id: Id, max: u32) {
    let mut value = serde_json::to_value(hello("guardian", max)).unwrap();
    value["runId"] = json!(run_id().to_string());
    let result: HelloResult = serde_json::from_value(value).unwrap();
    let bytes = peer
        .endpoint
        .send_response::<SessionHelloMethod>(id, &result)
        .unwrap();
    peer.write(&bytes);
}

/// Queue heartbeats with NoWait until the first NoRoom; returns how many were queued.
fn queue_until_no_room(connection: &Connection, first_seq: u64, size: usize) -> u64 {
    let mut count = 0;
    loop {
        match connection
            .sender()
            .send_notification::<SessionHeartbeatMethod>(
                &heartbeat(first_seq + count, size),
                SendWait::NoWait,
            ) {
            Ok(()) => count += 1,
            Err(SendError::NoRoom) => return count,
            error => panic!("fill failed: {error:?}"),
        }
    }
}
/// Fill the outbound queue behind a peer that does not read, until the writer is stuck:
/// nothing more fits and nothing has moved for a while. Returns how many were queued.
pub fn fill(connection: &Connection, first_seq: u64, size: usize) -> u64 {
    let mut count = 0;
    let mut last = None;
    loop {
        count += queue_until_no_room(connection, first_seq + count, size);
        let counters = connection.counters();
        let now = (counters.completed_frames, counters.queued_bytes);
        if last == Some(now) {
            return count;
        }
        last = Some(now);
        thread::sleep(Duration::from_millis(30));
    }
}
/// Wait until a NoWait send says the connection is closing.
pub fn until_closing(connection: &Connection) {
    until("close has begun", Duration::from_secs(5), || {
        matches!(
            connection
                .sender()
                .send_notification::<SessionHeartbeatMethod>(&heartbeat(0, 0), SendWait::NoWait),
            Err(SendError::Closed)
        )
    });
}
pub fn until(what: &str, limit: Duration, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !condition() {
        assert!(Instant::now() < deadline, "{what}: not within {limit:?}");
        thread::sleep(Duration::from_millis(1));
    }
}
/// The thread's result if it ends within the limit; None if it still runs.
pub fn join_within<T>(handle: JoinHandle<T>, limit: Duration) -> Option<T> {
    let deadline = Instant::now() + limit;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(1));
    }
    Some(handle.join().unwrap())
}

thread_local! {
    static ALLOCATED: Cell<isize> = const { Cell::new(0) };
}
fn count_allocation(change: isize) {
    let _ = ALLOCATED.try_with(|net| net.set(net.get() + change));
}
/// Net bytes this thread has allocated and not freed while `Counting` is the global allocator.
pub fn allocated_by_this_thread() -> isize {
    ALLOCATED.with(Cell::get)
}
/// The system allocator, counting the bytes each thread allocates and frees.
pub struct Counting;
// SAFETY: Every call goes unchanged to the system allocator; the counter only records sizes
// in a constant-initialized thread local, which never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller upholds the contract of GlobalAlloc::alloc, which System shares.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            count_allocation(layout.size() as isize);
        }
        pointer
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: The caller upholds the contract of GlobalAlloc::alloc_zeroed, which System shares.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            count_allocation(layout.size() as isize);
        }
        pointer
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: The pointer came from this allocator, that is from System, with this layout.
        unsafe { System.dealloc(pointer, layout) };
        count_allocation(-(layout.size() as isize));
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: The pointer came from System with this layout; the caller checked new_size.
        let moved = unsafe { System.realloc(pointer, layout, new_size) };
        if !moved.is_null() {
            count_allocation(new_size as isize - layout.size() as isize);
        }
        moved
    }
}
