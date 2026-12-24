// SPDX-License-Identifier: MIT OR Apache-2.0
#[allow(
    dead_code,
    reason = "The common suite is shared by separate test binaries"
)]
#[path = "support/runner.rs"]
mod suite;
mod support;
use std::{
    sync::{Arc, Barrier, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    transport::{Transport, TransportParts},
    *,
};
use utai_protocol::{methods::*, types::*};
static SERIAL: Mutex<()> = Mutex::new(());
/// A test that fails must not fail the ones after it.
fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}
type Pair = fn() -> (TransportParts, TransportParts);
fn pairs() -> Vec<Pair> {
    let pairs: Vec<Pair> = vec![|| {
        let (a, b) = MemoryTransport::pair_with_capacity(4096);
        (a.into_parts(), b.into_parts())
    }];
    #[cfg(windows)]
    let pairs = {
        let mut pairs = pairs;
        pairs.push(|| {
            use utai_ipc::pipe::*;
            let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
            let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
            let a = connect(&name, "test", Some("guardian"), None).unwrap();
            let b = listener.accept(None).unwrap().unwrap();
            (a.into_parts(), b.into_parts())
        });
        pairs
    };
    pairs
}
fn until(mut condition: impl FnMut() -> bool, duration: Duration) {
    let deadline = Instant::now() + duration;
    while !condition() {
        assert!(Instant::now() < deadline, "condition deadline exceeded");
        thread::sleep(Duration::from_millis(1));
    }
}
fn fill(connection: &Connection, size: usize) -> u64 {
    let mut count = 0;
    loop {
        match connection
            .sender()
            .send_notification::<SessionHeartbeatMethod>(
                &suite::heartbeat(count, size),
                SendWait::NoWait,
            ) {
            Ok(()) => count += 1,
            Err(SendError::NoRoom) => break,
            error => panic!("fill failed: {error:?}"),
        }
    }
    count
}
#[test]
fn write_timeout_releases_waiting_sender_and_flushes_decoded_events() {
    let _serial = serial();
    let _guard = support::Watchdog::new(
        "write timeout with full inbound queue",
        Duration::from_secs(30),
    );
    for pair in pairs() {
        let (connection, mut raw) = suite::raw_server(
            pair(),
            1024,
            ConnectionOptions {
                inbound_events: 1,
                write_timeout: Duration::from_millis(100),
                outbound_bytes: Some(2048),
                ..Default::default()
            },
        );
        let mut batch = Vec::new();
        for seq in 0..12 {
            batch.extend(
                raw.endpoint
                    .send_notification::<SessionHeartbeatMethod>(&suite::heartbeat(seq, 0))
                    .unwrap(),
            );
        }
        raw.write(&batch);
        until(
            || connection.counters().inbound_waits > 0,
            Duration::from_secs(2),
        );
        let sender = connection.sender();
        let send = thread::spawn(move || {
            loop {
                if let Err(error) = sender.send_notification::<SessionHeartbeatMethod>(
                    &suite::heartbeat(0, 800),
                    SendWait::UntilEnd,
                ) {
                    return error;
                }
            }
        });
        let error = send.join().unwrap();
        let SendError::Error(error) = error else {
            panic!("timeout error")
        };
        assert_eq!(error.code, "IPC_TIMEOUT");
        assert_eq!(error.params["timeout_ms"], 100);
        assert!(
            matches!(connection.sender().send_notification::<SessionHeartbeatMethod>(&suite::heartbeat(0, 0), SendWait::NoWait), Err(SendError::Error(error)) if error.code == "IPC_TIMEOUT")
        );
        let mut messages = 0;
        let mut final_count = 0;
        while let Some(event) = connection.next_event(None) {
            match event {
                ConnectionEvent::Event(Event::Message(_)) => messages += 1,
                ConnectionEvent::Ended(reason) => {
                    assert!(matches!(reason, EndReason::Timeout(_)));
                    final_count += 1;
                }
                other => panic!("unexpected event {other:?}"),
            }
        }
        assert_eq!(messages, 12);
        assert_eq!(final_count, 1);
        let started = Instant::now();
        connection.close(Duration::ZERO);
        assert!(started.elapsed() < Duration::from_secs(1));
        println!(
            "write timeout: decoded messages preserved={messages}, final events={final_count}"
        );
    }
}
#[test]
fn automatic_reply_reserve_is_used_then_drained() {
    let _serial = serial();
    let _guard = support::Watchdog::new("automatic reply reserve drain", Duration::from_secs(30));
    for pair in pairs() {
        let (connection, mut raw) = suite::raw_server(
            pair(),
            1024,
            ConnectionOptions {
                outbound_bytes: Some(2048),
                ..Default::default()
            },
        );
        assert!(fill(&connection, 0) > 0);
        let sender = connection.sender();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let sender_stop = stop.clone();
        let waiter = thread::spawn(move || {
            while !sender_stop.load(std::sync::atomic::Ordering::Acquire) {
                sender.send_notification::<SessionHeartbeatMethod>(
                    &suite::heartbeat(999, 0),
                    SendWait::UntilEnd,
                )?;
            }
            Ok::<_, SendError>(())
        });
        let mut completed = connection.counters().completed_frames;
        let mut stable = Instant::now();
        until(
            || {
                let counters = connection.counters();
                if counters.completed_frames != completed || counters.waiting_senders == 0 {
                    completed = counters.completed_frames;
                    stable = Instant::now();
                }
                counters.waiting_senders > 0 && stable.elapsed() >= Duration::from_millis(20)
            },
            Duration::from_secs(5),
        );
        stop.store(true, std::sync::atomic::Ordering::Release);
        let before = connection.stats();
        assert!(matches!(
            connection
                .sender()
                .send_notification::<SessionHeartbeatMethod>(
                    &suite::heartbeat(0, 0),
                    SendWait::NoWait
                ),
            Err(SendError::NoRoom)
        ));
        assert_eq!(connection.stats(), before);
        // The writer may only have had no processor for the 20 ms. Then it goes on, and the replies follow the
        // notifications into the pipe until that is full: this end reads nothing.
        let mut requests = 0;
        while connection.counters().queued_bytes <= 2048 {
            requests += 1;
            raw.stats(100 + requests);
            until(
                || {
                    connection
                        .stats()
                        .by_method
                        .get(SESSION_STATS)
                        .is_some_and(|row| row.msgs_out >= requests as u64)
                },
                Duration::from_secs(2),
            );
        }
        assert!(requests > 1, "one request does not exercise the reserve");
        assert!(connection.counters().queued_bytes <= 3072);
        let mut answered = std::collections::BTreeSet::new();
        while answered.len() < requests as usize {
            if let Event::Message(Envelope::Response {
                id: Id::Number(id), ..
            }) = raw.next()
            {
                assert!(answered.insert(id));
            }
        }
        // The blocked host sender is behind the queued automatic replies.
        waiter.join().unwrap().unwrap();
        assert!(connection.wait_ready(Some(Instant::now())).is_ok());
        println!(
            "automatic reserve: requests={requests}, answered={}, peak queued bytes={}",
            answered.len(),
            connection.counters().peak_queued_bytes
        );
        drop(raw);
        connection.close(Duration::ZERO);
    }
}
#[test]
fn automatic_reply_reserve_exhaustion_beats_write_timeout() {
    let _serial = serial();
    let _guard = support::Watchdog::new(
        "automatic reply reserve exhaustion",
        Duration::from_secs(20),
    );
    for pair in pairs() {
        let (connection, mut raw) = suite::raw_server(
            pair(),
            1024,
            ConnectionOptions {
                outbound_bytes: Some(2048),
                write_timeout: Duration::from_secs(30),
                ..Default::default()
            },
        );
        fill(&connection, 800);
        let started = Instant::now();
        let mut requests = 0;
        loop {
            requests += 1;
            let bytes = raw
                .endpoint
                .send_request::<SessionStatsMethod>(Id::Number(requests), &Empty {})
                .unwrap();
            if raw
                .parts
                .writer
                .write_all(&bytes, Some(Instant::now() + Duration::from_secs(2)))
                .is_err()
            {
                break;
            }
            if matches!(
                connection
                    .sender()
                    .send_notification::<SessionHeartbeatMethod>(
                        &suite::heartbeat(0, 0),
                        SendWait::NoWait
                    ),
                Err(SendError::Error(_))
            ) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(1));
        }
        let reason = suite::ended(&connection);
        let error = reason.error().unwrap();
        assert_eq!(error.code, "IPC_TIMEOUT");
        assert!(error.english_detail.contains("reserve"));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(connection.counters().peak_queued_bytes <= 3072);
        println!(
            "reserve exhaustion: requests={requests}, peak queued bytes={}, elapsed_ms={}",
            connection.counters().peak_queued_bytes,
            started.elapsed().as_millis()
        );
        connection.close(Duration::ZERO);
    }
}
#[test]
fn fatal_header_ends_promptly_and_reports_to_reading_peer() {
    let _serial = serial();
    let _guard = support::Watchdog::new("fatal framing shutdown", Duration::from_secs(30));
    for pair in pairs() {
        for reads in [false, true] {
            let (connection, mut raw) = suite::raw_server(
                pair(),
                1024,
                ConnectionOptions {
                    inbound_events: 1,
                    outbound_bytes: Some(2048),
                    ..Default::default()
                },
            );
            if !reads {
                fill(&connection, 800);
            }
            let mut bytes = raw
                .endpoint
                .send_notification::<SessionHeartbeatMethod>(&suite::heartbeat(0, 0))
                .unwrap();
            bytes.extend_from_slice(b"Content-Length: bad\r\n\r\n");
            let start = Instant::now();
            raw.write(&bytes);
            if reads {
                loop {
                    if let Event::Message(message) = raw.next()
                        && let Ok(value) =
                            envelope::typed_params::<SessionProtocolErrorMethod>(&message, "test")
                    {
                        assert_eq!(value.error.code, "IPC_FRAME_MALFORMED");
                        break;
                    }
                }
            }
            let reason = suite::ended(&connection);
            assert!(matches!(reason, EndReason::FatalFraming(_)), "{reason:?}");
            assert!(start.elapsed() < Duration::from_millis(1500));
            connection.close(Duration::ZERO);
        }
    }
}
#[test]
fn simultaneous_close_drains_without_inbound_deadlock_and_counts_frames() {
    let _serial = serial();
    let _guard = support::Watchdog::new("simultaneous runner close", Duration::from_secs(30));
    for pair in pairs() {
        let (a, b) = suite::connections(
            pair(),
            32768,
            ConnectionOptions {
                inbound_events: 1,
                ..Default::default()
            },
        );
        suite::ready(&a);
        suite::ready(&b);
        assert!(fill(&a, 30000) > 2);
        assert!(fill(&b, 30000) > 2);
        let barrier = Arc::new(Barrier::new(3));
        let first = {
            let a = a.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                let started = Instant::now();
                let unsent = a.close(Duration::from_secs(10));
                (unsent, started.elapsed())
            })
        };
        let second = {
            let b = b.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                let started = Instant::now();
                let unsent = b.close(Duration::from_secs(10));
                (unsent, started.elapsed())
            })
        };
        barrier.wait();
        let (ua, ta) = first.join().unwrap();
        let (ub, tb) = second.join().unwrap();
        assert!(ta < Duration::from_secs(3) && tb < Duration::from_secs(3));
        assert!(ua == 0 || ub == 0);
        for (c, unsent) in [(&a, ua), (&b, ub)] {
            let counts = c.counters();
            assert_eq!(counts.completed_frames + unsent, counts.queued_frames);
            assert_eq!(c.close(Duration::ZERO), unsent);
        }
        println!(
            "simultaneous close: unsent={ua},{ub}, elapsed_ms={},{}",
            ta.as_millis(),
            tb.as_millis()
        );
    }
}

#[test]
fn fifo_senders_make_progress_while_peer_keeps_reading() {
    let _serial = serial();
    let _guard =
        support::Watchdog::new("FIFO senders beside a slow reader", Duration::from_secs(30));
    let write_timeout = Duration::from_millis(100);
    for pair in pairs() {
        let (connection, mut raw) = suite::raw_server(
            pair(),
            4096,
            ConnectionOptions {
                outbound_bytes: Some(8192),
                write_timeout,
                ..Default::default()
            },
        );
        // About 250 KB in all, enough to keep a line beyond what a pipe buffers.
        let mut senders = Vec::new();
        for group in 0..4 {
            let sender = connection.sender();
            senders.push(thread::spawn(move || {
                for seq in 0..64 {
                    sender
                        .send_notification::<SessionHeartbeatMethod>(
                            &suite::heartbeat(
                                group * 1000 + seq,
                                if group == 0 { 3500 } else { 0 },
                            ),
                            SendWait::UntilEnd,
                        )
                        .unwrap();
                }
            }));
        }
        until(
            || connection.counters().waiting_senders >= 2,
            Duration::from_secs(3),
        );
        let started = Instant::now();
        let mut counts = [0; 4];
        // The peer is slow but never stops reading for long: small pieces with a short
        // pause each, so that every frame write ends far within the write timeout.
        let mut piece = [0; 512];
        let mut events = std::collections::VecDeque::new();
        let mut waiting_after_timeout = 0;
        while counts.iter().sum::<u64>() < 256 {
            let Some(event) = events.pop_front() else {
                thread::sleep(Duration::from_millis(1));
                let n = raw
                    .parts
                    .reader
                    .read(&mut piece, Some(Instant::now() + Duration::from_secs(10)))
                    .unwrap();
                assert_ne!(n, 0, "raw peer ended before expected message");
                events.extend(raw.endpoint.feed(&piece[..n]));
                if started.elapsed() > write_timeout {
                    waiting_after_timeout =
                        waiting_after_timeout.max(connection.counters().waiting_senders);
                }
                continue;
            };
            let Event::Message(message) = event else {
                panic!("heartbeat message")
            };
            let value = envelope::typed_params::<SessionHeartbeatMethod>(&message, "test").unwrap();
            let group = (value.seq / 1000) as usize;
            assert_eq!(value.seq % 1000, counts[group]);
            assert_eq!(
                value.busy.unwrap().reason.len(),
                if group == 0 { 3500 } else { 0 }
            );
            counts[group] += 1;
        }
        for sender in senders {
            sender.join().unwrap();
        }
        assert_eq!(counts, [64, 64, 64, 64]);
        // The connection outlived its write timeout with senders still in line.
        assert!(started.elapsed() > write_timeout);
        assert!(
            waiting_after_timeout >= 2,
            "waiting senders after the write timeout: {waiting_after_timeout}"
        );
        assert!(connection.counters().peak_queued_bytes > 4096);
        assert!(connection.wait_ready(Some(Instant::now())).is_ok());
        println!(
            "FIFO fairness: large=64, small=192, peak queued bytes={}, elapsed_ms={}",
            connection.counters().peak_queued_bytes,
            started.elapsed().as_millis()
        );
        drop(raw);
        connection.close(Duration::ZERO);
    }
}

#[cfg(windows)]
#[test]
fn silent_and_trickling_clients_do_not_delay_next_handshake() {
    use utai_ipc::pipe::*;
    let _serial = serial();
    let _guard = support::Watchdog::new(
        "fixed handshake deadline and listener progress",
        Duration::from_secs(20),
    );
    let run = suite::run_id();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let silent = connect(&name, "test", Some("guardian"), None).unwrap();
    let silent_server = Connection::server(
        listener.accept(None).unwrap().unwrap(),
        suite::hello("guardian", 10000),
        [],
        None,
        run.clone(),
        |_, _| Ok(()),
        Default::default(),
    )
    .unwrap();
    let silent_start = Instant::now();
    let slow = connect(&name, "test", Some("guardian"), None).unwrap();
    let slow_server = Connection::server(
        listener.accept(None).unwrap().unwrap(),
        suite::hello("guardian", 10000),
        [],
        None,
        run.clone(),
        |_, _| Ok(()),
        Default::default(),
    )
    .unwrap();
    let slow_start = Instant::now();
    let mut parts = slow.into_parts();
    let trickle = thread::spawn(move || {
        let mut endpoint = utai_ipc::Endpoint::new(10000, 0, "test", Some("guardian"));
        let bytes = endpoint
            .send_request::<SessionHelloMethod>(Id::Number(0), &suite::hello("test", 10000))
            .unwrap();
        let mut sent = 0;
        for byte in bytes {
            if parts.writer.write_all(&[byte], None).is_err() {
                break;
            }
            sent += 1;
            thread::sleep(Duration::from_millis(50));
        }
        sent
    });
    let fast_start = Instant::now();
    let fast_io = connect(&name, "test", Some("guardian"), None).unwrap();
    let fast_server = Connection::server(
        listener.accept(None).unwrap().unwrap(),
        suite::hello("guardian", 10000),
        [],
        None,
        run.clone(),
        |_, _| Ok(()),
        Default::default(),
    )
    .unwrap();
    let fast = Connection::client(
        fast_io,
        suite::hello("test", 10000),
        [],
        Some("guardian"),
        Some(run),
        Default::default(),
    )
    .unwrap();
    suite::ready(&fast);
    suite::ready(&fast_server);
    assert!(fast_start.elapsed() < Duration::from_secs(1));
    for (connection, started) in [(&silent_server, silent_start), (&slow_server, slow_start)] {
        let reason = suite::ended(connection);
        assert!(matches!(reason, EndReason::Timeout(_)));
        assert_eq!(reason.error().unwrap().params["timeout_ms"], 5000);
        assert!(started.elapsed() < Duration::from_secs(6));
        connection.close(Duration::ZERO);
    }
    let sent = trickle.join().unwrap();
    assert!(sent > 1);
    drop(silent);
    fast.close(Duration::ZERO);
    fast_server.close(Duration::ZERO);
    println!(
        "handshake deadlines: silent=1, trickling=1, trickle bytes={sent}, concurrent ready=1"
    );
}
