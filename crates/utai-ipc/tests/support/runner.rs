// SPDX-License-Identifier: MIT OR Apache-2.0
use serde_json::json;
use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{Endpoint, transport::TransportParts, *};
use utai_protocol::{constants, methods::*, types::*};

pub fn hello(role: &str, max: u32) -> Hello {
    Hello {
        protocol: ProtocolVersion { major: 0, minor: 1 },
        role: Role(role.into()),
        instance: "test".into(),
        pid: std::process::id(),
        process_start_time: "1".into(),
        build_id: "test".into(),
        capabilities: vec!["common".into()],
        max_message_bytes: max,
        qpc_frequency: 10000000,
    }
}
pub fn run_id() -> RunId {
    #[cfg(windows)]
    {
        RunId::generate().unwrap()
    }
    #[cfg(not(windows))]
    {
        RunId::parse("0123456789abcdef0123456789abcdef").unwrap()
    }
}
pub fn heartbeat(seq: u64, size: usize) -> Heartbeat {
    Heartbeat {
        seq,
        sent_qpc: seq as i64,
        busy: Some(Busy {
            reason: "x".repeat(size),
            until_qpc: seq as i64,
        }),
    }
}
/// The options for the tests of the handshake limit: the one of a release.
pub fn five_seconds() -> ConnectionOptions {
    ConnectionOptions {
        handshake_timeout: Duration::from_millis(constants::HANDSHAKE_TIMEOUT_MS),
        ..Default::default()
    }
}
pub fn connections(
    parts: (TransportParts, TransportParts),
    max: u32,
    options: ConnectionOptions,
) -> (Arc<Connection>, Arc<Connection>) {
    let run = run_id();
    let server = Connection::server(
        parts.1,
        hello("guardian", max),
        ["missing".into()],
        Some("test"),
        run.clone(),
        |_, _| Ok(()),
        options.clone(),
    )
    .unwrap();
    let client = Connection::client(
        parts.0,
        hello("test", max),
        [],
        Some("guardian"),
        Some(run),
        options,
    )
    .unwrap();
    (Arc::new(client), Arc::new(server))
}
pub fn ready(connection: &Connection) -> Ready {
    let value = connection
        .wait_ready(Some(Instant::now() + Duration::from_secs(10)))
        .unwrap();
    assert!(matches!(
        connection.next_event(None),
        Some(ConnectionEvent::Ready(_))
    ));
    value
}
pub fn ended(connection: &Connection) -> EndReason {
    loop {
        if let Some(ConnectionEvent::Ended(reason)) =
            connection.next_event(Some(Instant::now() + Duration::from_secs(10)))
        {
            assert!(connection.next_event(Some(Instant::now())).is_none());
            return reason;
        }
    }
}
pub struct Raw {
    pub parts: TransportParts,
    pub endpoint: Endpoint,
    events: std::collections::VecDeque<Event>,
}
impl Raw {
    pub fn write(&mut self, bytes: &[u8]) {
        self.parts
            .writer
            .write_all(bytes, Some(Instant::now() + Duration::from_secs(5)))
            .unwrap();
    }
    pub fn next(&mut self) -> Event {
        loop {
            if let Some(event) = self.events.pop_front() {
                return event;
            }
            let mut bytes = vec![0; 65536];
            let n = self
                .parts
                .reader
                .read(&mut bytes, Some(Instant::now() + Duration::from_secs(10)))
                .unwrap();
            assert_ne!(n, 0, "raw peer ended before expected message");
            self.events.extend(self.endpoint.feed(&bytes[..n]));
        }
    }
    pub fn notify(&mut self, seq: u64, size: usize) {
        let bytes = self
            .endpoint
            .send_notification::<SessionHeartbeatMethod>(&heartbeat(seq, size))
            .unwrap();
        self.write(&bytes);
    }
    pub fn stats(&mut self, id: i64) {
        let bytes = self
            .endpoint
            .send_request::<SessionStatsMethod>(Id::Number(id), &Empty {})
            .unwrap();
        self.write(&bytes);
    }
}
pub fn raw_server(
    parts: (TransportParts, TransportParts),
    max: u32,
    options: ConnectionOptions,
) -> (Arc<Connection>, Raw) {
    let server = Arc::new(
        Connection::server(
            parts.1,
            hello("guardian", max),
            [],
            Some("test"),
            run_id(),
            |_, _| Ok(()),
            options,
        )
        .unwrap(),
    );
    let mut raw = Raw {
        parts: parts.0,
        endpoint: Endpoint::new(max as usize, 0, "test", Some("guardian")),
        events: Default::default(),
    };
    let bytes = raw
        .endpoint
        .send_request::<SessionHelloMethod>(Id::Number(0), &hello("test", max))
        .unwrap();
    raw.write(&bytes);
    assert!(matches!(
        raw.next(),
        Event::Message(Envelope::Response { .. })
    ));
    ready(&server);
    (server, raw)
}
/// What each transport of the tests holds in one direction for a peer that does not read. The pipe asks Windows for
/// as much.
pub const TRANSPORT_BYTES: usize = 65536;
/// A heartbeat in the queue of a connection.
pub struct Queued {
    wire_bytes: usize,
    /// Without the header, as the connection counts.
    body_bytes: usize,
}
/// Queue heartbeats with NoWait until the first NoRoom. Their numbers go on from those `queued` already.
pub fn queue_until_no_room(
    connection: &Connection,
    first_seq: u64,
    size: usize,
    queued: &mut Vec<Queued>,
) {
    let mut encoder = Endpoint::new(TRANSPORT_BYTES, 0, "test", None);
    loop {
        let value = heartbeat(first_seq + queued.len() as u64, size);
        match connection
            .sender()
            .send_notification::<SessionHeartbeatMethod>(&value, SendWait::NoWait)
        {
            Ok(()) => {
                let wire = encoder
                    .send_notification::<SessionHeartbeatMethod>(&value)
                    .unwrap();
                let header = wire.windows(4).position(|it| it == b"\r\n\r\n").unwrap() + 4;
                queued.push(Queued {
                    wire_bytes: wire.len(),
                    body_bytes: wire.len() - header,
                });
            }
            Err(SendError::NoRoom) => return,
            error => panic!("fill failed: {error:?}"),
        }
    }
}
/// Fill the outbound queue behind a peer that has read everything so far and now reads nothing, until nothing more
/// fits and the writer cannot go on: it has taken more from the queue than the transport holds. Returns how many were
/// queued. Time cannot tell this: a writer that does nothing for a while may only lack a processor.
pub fn fill(connection: &Connection, first_seq: u64, size: usize) -> u64 {
    let limit = Instant::now() + Duration::from_secs(20);
    let pause = || {
        assert!(Instant::now() < limit, "the writer is not stuck after 20 s");
        thread::sleep(Duration::from_millis(1));
    };
    // The answer to the hello may have arrived before the writer counted it.
    loop {
        let counters = connection.counters();
        if counters.completed_frames == counters.queued_frames {
            break;
        }
        pause();
    }
    let mut queued = Vec::new();
    loop {
        queue_until_no_room(connection, first_seq, size, &mut queued);
        // The newest ones are still in the queue.
        let mut in_queue = connection.counters().queued_bytes;
        let mut taken = queued.len();
        while in_queue > 0 {
            taken -= 1;
            in_queue -= queued[taken].body_bytes;
        }
        if queued[..taken]
            .iter()
            .map(|it| it.wire_bytes)
            .sum::<usize>()
            > TRANSPORT_BYTES
        {
            break;
        }
        pause();
    }
    // The writer may have taken its last frame after the queue was filled.
    queue_until_no_room(connection, first_seq, size, &mut queued);
    queued.len() as u64
}
#[cfg(windows)]
fn qpc() -> i64 {
    let mut counter = 0;
    // SAFETY: The counter is written into a live, aligned i64.
    let result =
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut counter) };
    assert_ne!(result, 0);
    counter
}
pub fn inbound_bytes_are_bounded(parts: (TransportParts, TransportParts)) {
    let options = ConnectionOptions {
        inbound_bytes: Some(4000),
        ..Default::default()
    };
    let (server, mut raw) = raw_server(parts, 10000, options);
    // Three messages fit, a fourth waits for room although the count bound is far away.
    for seq in 0..3 {
        raw.notify(seq, 1000);
    }
    raw.stats(1);
    assert!(matches!(
        raw.next(),
        Event::Message(Envelope::Response { .. })
    ));
    assert_eq!(server.counters().inbound_waits, 0);
    raw.notify(3, 1000);
    let limit = Instant::now() + Duration::from_secs(10);
    while server.counters().inbound_waits == 0 {
        assert!(Instant::now() < limit, "a fourth message found room");
        thread::sleep(Duration::from_millis(1));
    }
    for seq in 0..4 {
        let Some(ConnectionEvent::Event(Event::Message(message))) = server.next_event(None) else {
            panic!("ordered heartbeat")
        };
        assert_eq!(
            envelope::typed_params::<SessionHeartbeatMethod>(&message, "test").unwrap(),
            heartbeat(seq, 1000)
        );
    }
    server.close(Duration::ZERO);
}
pub fn immediate_sends_stats_and_matching(parts: (TransportParts, TransportParts)) {
    #[cfg(windows)]
    let before = qpc();
    let (client, server) = connections(parts, 10000, ConnectionOptions::default());
    #[cfg(windows)]
    for connection in [&client, &server] {
        assert!((before..=qpc()).contains(&connection.stats().since_qpc));
    }
    let cs = client.sender();
    let ss = server.sender();
    let a = thread::spawn(move || {
        cs.send_notification::<SessionHeartbeatMethod>(&heartbeat(1, 3), SendWait::UntilEnd)
            .unwrap()
    });
    let b = thread::spawn(move || {
        ss.send_notification::<SessionHeartbeatMethod>(&heartbeat(2, 7), SendWait::UntilEnd)
            .unwrap()
    });
    let c_ready = ready(&client);
    let s_ready = ready(&server);
    assert!(matches!(c_ready.peer, PeerHello::Server(_)));
    assert!(matches!(s_ready.peer, PeerHello::Client(_)));
    assert_eq!(
        s_ready.negotiated.missing[0].code,
        "PROTOCOL_CAPABILITY_MISSING"
    );
    for (connection, seq) in [(&client, 2), (&server, 1)] {
        let Some(ConnectionEvent::Event(Event::Message(message))) = connection.next_event(None)
        else {
            panic!("heartbeat event")
        };
        assert_eq!(
            envelope::typed_params::<SessionHeartbeatMethod>(&message, "test")
                .unwrap()
                .seq,
            seq
        );
    }
    a.join().unwrap();
    b.join().unwrap();
    let id = client.sender().allocate_request_id().unwrap();
    client
        .sender()
        .send_request::<SessionStatsMethod>(id.clone(), &Empty {}, SendWait::UntilEnd)
        .unwrap();
    let Some(ConnectionEvent::Event(Event::Message(Envelope::Response {
        id: result_id,
        result,
    }))) = client.next_event(None)
    else {
        panic!("stats response")
    };
    assert_eq!(result_id, id);
    assert!(
        result["byMethod"][SESSION_HEARTBEAT]["msgsIn"]
            .as_u64()
            .unwrap()
            > 0
    );
    client.close(Duration::from_secs(1));
    server.close(Duration::from_secs(1));
}
pub fn duplex_traffic(parts: (TransportParts, TransportParts)) {
    let (client, server) = connections(parts, 262144, ConnectionOptions::default());
    ready(&client);
    ready(&server);
    fn send(connection: Arc<Connection>, seed: u64) -> usize {
        let mut total = 0;
        let mut frames = 0;
        while total < 64 * 1024 * 1024 {
            let size = [31, 4093, 65521, 131071][frames % 4].min(64 * 1024 * 1024 - total);
            connection
                .sender()
                .send_notification::<SessionHeartbeatMethod>(
                    &heartbeat(seed + frames as u64, size),
                    SendWait::UntilEnd,
                )
                .unwrap();
            total += size;
            frames += 1;
        }
        frames
    }
    fn receive(connection: Arc<Connection>, seed: u64) -> usize {
        let mut total = 0;
        let mut frames = 0;
        while total < 64 * 1024 * 1024 {
            let size = [31, 4093, 65521, 131071][frames % 4].min(64 * 1024 * 1024 - total);
            let Some(ConnectionEvent::Event(Event::Message(message))) = connection.next_event(None)
            else {
                panic!("ordered heartbeat")
            };
            assert_eq!(
                envelope::typed_params::<SessionHeartbeatMethod>(&message, "test").unwrap(),
                heartbeat(seed + frames as u64, size)
            );
            total += size;
            frames += 1;
        }
        frames
    }
    let a = {
        let c = client.clone();
        thread::spawn(move || send(c, 0))
    };
    let b = {
        let s = server.clone();
        thread::spawn(move || send(s, 100000))
    };
    let c = {
        let c = client.clone();
        thread::spawn(move || receive(c, 100000))
    };
    let d = {
        let s = server.clone();
        thread::spawn(move || receive(s, 0))
    };
    let sent_a = a.join().unwrap();
    let sent_b = b.join().unwrap();
    assert_eq!(c.join().unwrap(), sent_b);
    assert_eq!(d.join().unwrap(), sent_a);
    println!("runner duplex payload bytes each way=67108864, messages={sent_a},{sent_b}");
    client.close(Duration::from_secs(1));
    server.close(Duration::from_secs(1));
}
pub fn broken_write_keeps_last_messages(parts: (TransportParts, TransportParts)) {
    let (server, mut raw) = raw_server(
        parts,
        10000,
        ConnectionOptions {
            inbound_events: 2,
            ..Default::default()
        },
    );
    for seq in 0..20 {
        raw.notify(seq, 1);
    }
    let done = json!({"jsonrpc":"2.0","method":"session.done","params":{}});
    raw.write(&Frame::Json(serde_json::to_vec(&done).unwrap()).encode());
    drop(raw);
    let send = server.sender();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match send.send_notification::<SessionHeartbeatMethod>(&heartbeat(0, 0), SendWait::NoWait) {
            Err(SendError::Error(error)) => {
                assert_eq!(error.code, "IPC_PEER_GONE");
                break;
            }
            _ => {
                assert!(Instant::now() < deadline);
                thread::yield_now();
            }
        }
    }
    let mut count = 0;
    let mut done = false;
    loop {
        match server.next_event(None).unwrap() {
            ConnectionEvent::Event(Event::Message(Envelope::Notification { method, params }))
                if method == SESSION_HEARTBEAT =>
            {
                assert_eq!(params["seq"], count);
                count += 1;
            }
            ConnectionEvent::Event(Event::Message(Envelope::Notification { method, .. }))
                if method == SESSION_DONE =>
            {
                assert_eq!(count, 20);
                done = true;
            }
            ConnectionEvent::Ended(reason) => {
                assert!(matches!(reason, EndReason::PeerClosed(_)), "{reason:?}");
                break;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert!(done);
    assert!(server.next_event(Some(Instant::now())).is_none());
    server.close(Duration::ZERO);
}
pub fn hello_tail_and_receive_limit(parts: (TransportParts, TransportParts)) {
    let client = Arc::new(
        Connection::client(
            parts.0,
            hello("test", 4096),
            [],
            Some("guardian"),
            None,
            Default::default(),
        )
        .unwrap(),
    );
    let mut raw = Raw {
        parts: parts.1,
        endpoint: Endpoint::new(4096, 0, "guardian", Some("test")),
        events: Default::default(),
    };
    let Event::Message(request @ Envelope::Request { .. }) = raw.next() else {
        panic!("hello request")
    };
    let local = hello("guardian", 1024);
    let mut value = serde_json::to_value(local).unwrap();
    value["runId"] = json!(run_id().to_string());
    let value: HelloResult = serde_json::from_value(value).unwrap();
    let id = match request {
        Envelope::Request { id, .. } => id,
        _ => unreachable!(),
    };
    let mut bytes = raw
        .endpoint
        .send_response::<SessionHelloMethod>(id, &value)
        .unwrap();
    bytes.extend(
        raw.endpoint
            .send_notification::<SessionHeartbeatMethod>(&heartbeat(3, 1500))
            .unwrap(),
    );
    raw.write(&bytes);
    let ready = ready(&client);
    assert_eq!(ready.negotiated.max_message_bytes, 1024);
    assert!(matches!(
        client.next_event(None),
        Some(ConnectionEvent::Event(Event::Message(_)))
    ));
    assert!(
        matches!(client.sender().send_notification::<SessionHeartbeatMethod>(&heartbeat(4, 1500), SendWait::UntilEnd), Err(SendError::Error(error)) if error.code == "IPC_MESSAGE_TOO_LARGE")
    );
    client.close(Duration::ZERO);
}
