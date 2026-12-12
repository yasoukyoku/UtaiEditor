// SPDX-License-Identifier: MIT OR Apache-2.0
//! How a connection ends when something goes wrong: panics in the host's check function and in the
//! runner's threads, a fatal header while closing, a write timeout while the reader is blocked, the
//! handshake limit counted from the stream, durations too long for a deadline, and a hello result
//! larger than the server's own maximum. Tests that assert a time limit take one lock.
#[allow(
    dead_code,
    reason = "Lifecycle helpers are shared by the tests of this binary"
)]
#[path = "support/lifecycle.rs"]
mod lifecycle;
#[allow(
    dead_code,
    reason = "The common suite is shared by separate test binaries"
)]
#[path = "support/runner.rs"]
mod suite;
mod support;
use lifecycle::*;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{Endpoint, transport::TransportParts, *};
use utai_protocol::methods::*;

static SERIAL: Mutex<()> = Mutex::new(());
fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn fatal_header_while_closing_is_discarded() {
    let _serial = serial();
    let _guard = support::Watchdog::new("fatal header while closing", Duration::from_secs(60));
    for (kind, pair) in pairs() {
        let (server, mut raw) = suite::raw_server(pair(), 65536, Default::default());
        // The peer never reads, so close has to wait for the writer for its whole drain time.
        let mut queued = 0;
        for seq in 0..4 {
            if server
                .sender()
                .send_notification::<SessionHeartbeatMethod>(
                    &suite::heartbeat(seq, 60000),
                    SendWait::NoWait,
                )
                .is_ok()
            {
                queued += 1;
            }
        }
        assert!(queued > 0);
        let closing = server.clone();
        let started = Instant::now();
        let close = spawn(move || closing.close(Duration::from_secs(2)));
        thread::sleep(Duration::from_millis(200));
        // The header stops the decoder; the bytes behind it reach the reader in a later read.
        raw.write(b"Content-Length: bad\r\n\r\n");
        thread::sleep(Duration::from_millis(100));
        raw.write(b"more");
        let unsent = match close.wait(Duration::from_secs(8)) {
            Some(Ok(unsent)) => unsent,
            other => panic!("{kind}: close(2 s) returned {other:?}"),
        };
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(3),
            "{kind}: close took {elapsed:?}"
        );
        // A second close is what Drop runs: it returns the first result.
        let again = server.clone();
        assert_eq!(
            within(Duration::from_secs(5), move || again.close(Duration::ZERO)),
            Some(Ok(unsent)),
            "{kind}: second close"
        );
        let counters = server.counters();
        assert_eq!(counters.completed_frames + unsent, counters.queued_frames);
        let (events, reason) = events_until_end(&server, Duration::from_secs(2));
        assert!(
            matches!(reason, Some(EndReason::LocalClose)),
            "{kind}: {reason:?}"
        );
        assert!(
            events
                .iter()
                .all(|event| matches!(event, ConnectionEvent::Event(Event::ProtocolError(_)))),
            "{kind}: {events:?}"
        );
        println!(
            "fatal header while closing, {kind}: queued={queued}, unsent={unsent}, diagnostics={}, close_ms={}",
            events.len(),
            elapsed.as_millis()
        );
        drop(raw);
        assert!(within(Duration::from_secs(5), move || drop(server)).is_some());
    }
}

#[test]
fn check_function_panic_refuses_the_hello() {
    let _serial = serial();
    let _guard = support::Watchdog::new("check function panics", Duration::from_secs(60));
    for (kind, pair) in pairs() {
        let (a, b) = pair();
        let run = suite::run_id();
        let server = Arc::new(
            Connection::server(
                b,
                suite::hello("guardian", 10000),
                [],
                Some("test"),
                run.clone(),
                |_, _| panic!("host check failed"),
                Default::default(),
            )
            .unwrap(),
        );
        let sender = server.sender();
        let waiting = spawn(move || {
            sender.send_notification::<SessionHeartbeatMethod>(
                &suite::heartbeat(1, 1),
                SendWait::UntilEnd,
            )
        });
        let started = Instant::now();
        let client = Connection::client(
            a,
            suite::hello("test", 10000),
            [],
            Some("guardian"),
            Some(run),
            Default::default(),
        )
        .unwrap();
        let (client_events, client_reason) = events_until_end(&client, Duration::from_secs(3));
        assert!(client_events.is_empty(), "{kind}: {client_events:?}");
        let Some(EndReason::Refused(error)) = client_reason else {
            panic!("{kind}: client ended with {client_reason:?}")
        };
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{kind}: the client waited for its handshake limit"
        );
        assert_eq!(error.code, "IPC_FRAME_MALFORMED");
        assert_eq!(error.params["component"], "guardian");
        assert!(error.english_detail.contains("panicked"), "{error:?}");
        let (events, reason) = events_until_end(&server, Duration::from_secs(3));
        assert!(events.is_empty(), "{kind}: {events:?}");
        assert!(
            matches!(&reason, Some(EndReason::Refused(refusal)) if *refusal == error),
            "{kind}: {reason:?}"
        );
        match waiting.wait(Duration::from_secs(3)) {
            Some(Ok(Err(SendError::Error(sent)))) => assert_eq!(sent, error),
            other => panic!("{kind}: waiting sender got {other:?}"),
        }
        let first = server.clone();
        let unsent = within(Duration::from_secs(3), move || first.close(Duration::ZERO));
        let second = server.clone();
        let again = within(Duration::from_secs(3), move || second.close(Duration::ZERO));
        assert!(matches!(unsent, Some(Ok(_))), "{kind}: close {unsent:?}");
        assert_eq!(again, unsent, "{kind}: second close");
        println!("check panic, {kind}: refusal {error:?}");
        assert!(within(Duration::from_secs(3), move || drop(server)).is_some());
        assert!(within(Duration::from_secs(3), move || drop(client)).is_some());
    }
}

#[test]
fn runner_thread_panics_end_the_connection() {
    let _serial = serial();
    let _guard = support::Watchdog::new("runner thread panics", Duration::from_secs(60));
    for (kind, pair) in pairs() {
        for thread_name in ["reader", "writer"] {
            let (mut ours, mut peer) = pair();
            if thread_name == "reader" {
                ours.reader = Box::new(PanicRead);
            } else {
                ours.writer = Box::new(PanicWrite);
            }
            let client = Arc::new(
                Connection::client(
                    ours,
                    suite::hello("test", 10000),
                    [],
                    Some("guardian"),
                    None,
                    Default::default(),
                )
                .unwrap(),
            );
            let sender = client.sender();
            let waiting = spawn(move || {
                sender.send_notification::<SessionHeartbeatMethod>(
                    &suite::heartbeat(1, 1),
                    SendWait::UntilEnd,
                )
            });
            let (events, reason) = events_until_end(&client, Duration::from_secs(3));
            assert!(events.is_empty(), "{kind} {thread_name}: {events:?}");
            let Some(EndReason::Io(error)) = reason else {
                panic!("{kind} {thread_name}: ended with {reason:?}")
            };
            assert_eq!(error.code, "IPC_PEER_GONE");
            assert_eq!(error.params["component"], "guardian");
            assert!(
                error
                    .english_detail
                    .contains(&format!("{thread_name} thread panicked")),
                "{error:?}"
            );
            match waiting.wait(Duration::from_secs(3)) {
                Some(Ok(Err(SendError::Error(sent)))) => assert_eq!(sent, error),
                other => panic!("{kind} {thread_name}: waiting sender got {other:?}"),
            }
            let closing = client.clone();
            let unsent = match within(Duration::from_secs(3), move || {
                closing.close(Duration::ZERO)
            }) {
                Some(Ok(unsent)) => unsent,
                other => panic!("{kind} {thread_name}: close returned {other:?}"),
            };
            let counters = client.counters();
            assert_eq!(counters.queued_frames, 1, "the hello");
            assert_eq!(counters.completed_frames + unsent, counters.queued_frames);
            if thread_name == "writer" {
                // The hello was in the write that panicked.
                assert_eq!(unsent, 1, "{kind} {thread_name}");
            } else {
                // A reader that panics closes the transport at once, before or after the writer
                // has written the hello; either way it is counted once.
                assert!(unsent <= 1, "{kind} {thread_name}: unsent {unsent}");
            }
            assert_eq!(counters.panicked_threads, 1);
            // The peer sees the end of the stream once both halves are gone.
            let peer_end = within(Duration::from_secs(3), move || {
                let mut buffer = [0; 4096];
                loop {
                    match peer.reader.read(&mut buffer, None) {
                        Ok(0) => return Ok(()),
                        Ok(_) => {}
                        Err(error) => return Err(error.kind()),
                    }
                }
            });
            assert_eq!(peer_end, Some(Ok(Ok(()))), "{kind} {thread_name}");
            assert!(within(Duration::from_secs(3), move || drop(client)).is_some());
            println!("runner {thread_name} panic, {kind}: {error:?}, unsent={unsent}");
        }
    }
}

fn rounds() -> usize {
    std::env::var("UTAI_WRITE_TIMEOUT_ROUNDS")
        .map(|s| {
            s.parse::<usize>()
                .expect("UTAI_WRITE_TIMEOUT_ROUNDS must be a positive integer")
        })
        .unwrap_or(100)
}
#[test]
fn write_timeout_is_the_reason_while_the_reader_is_blocked() {
    let _serial = serial();
    let rounds = rounds();
    assert!(rounds > 0);
    let _guard = support::Watchdog::new(
        "write timeout reason with a blocked reader",
        Duration::from_secs(60 + rounds as u64 / 4),
    );
    let mut failures = Vec::new();
    for (kind, pair) in pairs() {
        let mut reasons = BTreeMap::<String, usize>::new();
        let mut senders = BTreeMap::<String, usize>::new();
        for _ in 0..rounds {
            let (server, raw) = suite::raw_server(
                pair(),
                65536,
                ConnectionOptions {
                    write_timeout: Duration::from_millis(10),
                    outbound_bytes: Some(65536),
                    ..Default::default()
                },
            );
            // The peer sends nothing more and never reads: our reader is blocked in a read
            // while the writer runs into its timeout, and this sender waits for room.
            let sender = server.sender();
            let error = loop {
                if let Err(error) = sender.send_notification::<SessionHeartbeatMethod>(
                    &suite::heartbeat(0, 60000),
                    SendWait::UntilEnd,
                ) {
                    break error;
                }
            };
            let (_, reason) = events_until_end(&server, Duration::from_secs(10));
            let reason = reason.expect("final event");
            *reasons.entry(describe(&reason)).or_default() += 1;
            let error = match error {
                SendError::Error(error) => format!(
                    "{} {}",
                    error.code,
                    error.params.get("timeout_ms").map_or_else(
                        || format!("[{}]", error.english_detail),
                        ToString::to_string
                    )
                ),
                other => format!("{other:?}"),
            };
            *senders.entry(error).or_default() += 1;
            server.close(Duration::ZERO);
            drop(raw);
        }
        println!(
            "write timeout with a blocked reader, {kind}: rounds={rounds}, final reasons {reasons:?}, waiting senders {senders:?}"
        );
        if reasons.get("Timeout IPC_TIMEOUT 10") != Some(&rounds)
            || senders.get("IPC_TIMEOUT 10") != Some(&rounds)
        {
            failures.push(kind);
        }
    }
    assert!(failures.is_empty(), "wrong reasons on {failures:?}");
}

fn hello_request() -> Vec<u8> {
    Endpoint::new(10000, 0, "test", Some("guardian"))
        .send_request::<SessionHelloMethod>(Id::Number(0), &suite::hello("test", 10000))
        .unwrap()
}
/// A server constructed `delay` after its stream, with the hello already waiting.
fn late_server(pair: Pair, delay: Duration, check: Duration) -> (bool, Option<EndReason>) {
    let (mut peer, ours): (TransportParts, TransportParts) = pair();
    let created = ours.created_at;
    peer.writer.write_all(&hello_request(), None).unwrap();
    thread::sleep((created + delay).saturating_duration_since(Instant::now()));
    let ran = Arc::new(AtomicBool::new(false));
    let checked = ran.clone();
    let server = Connection::server(
        ours,
        suite::hello("guardian", 10000),
        [],
        Some("test"),
        suite::run_id(),
        move |_, _| {
            thread::sleep(check);
            checked.store(true, Ordering::Release);
            Ok(())
        },
        Default::default(),
    )
    .unwrap();
    let (events, reason) = events_until_end(&server, Duration::from_secs(10));
    assert!(events.is_empty(), "no Ready after the limit: {events:?}");
    server.close(Duration::ZERO);
    drop(peer);
    (ran.load(Ordering::Acquire), reason)
}
#[test]
fn handshake_limit_counts_from_the_stream() {
    let _serial = serial();
    let _guard = support::Watchdog::new("handshake limit from the stream", Duration::from_secs(40));
    let mut cases = Vec::new();
    for (kind, pair) in pairs() {
        // The stream is 3 s old when the connection starts, and the check takes 2.5 s.
        cases.push((
            format!("{kind}: started after 3 s, check of 2.5 s"),
            thread::spawn(move || {
                late_server(pair, Duration::from_secs(3), Duration::from_millis(2500))
            }),
        ));
        // The hello waits in the stream, and the connection starts after the limit.
        cases.push((
            format!("{kind}: started after 5.2 s"),
            thread::spawn(move || late_server(pair, Duration::from_millis(5200), Duration::ZERO)),
        ));
    }
    // Control: a hello that cannot be written is bounded by the handshake limit, which is
    // shorter than the default write timeout, and the error names that limit.
    let control = thread::spawn(|| {
        let (a, b) = MemoryTransport::pair_with_capacity(16);
        let started = Instant::now();
        let client = Connection::client(
            a,
            suite::hello("test", 10000),
            [],
            Some("guardian"),
            None,
            Default::default(),
        )
        .unwrap();
        let (_, reason) = events_until_end(&client, Duration::from_secs(10));
        let elapsed = started.elapsed();
        drop(b);
        (reason, elapsed)
    });
    for (label, case) in cases {
        let (ran, reason) = case.join().unwrap();
        println!("late server, {label}: check ran={ran}, {reason:?}");
        let Some(EndReason::Timeout(error)) = &reason else {
            panic!("{label}: ended with {reason:?}")
        };
        assert_eq!(error.code, "IPC_TIMEOUT");
        assert_eq!(error.params["timeout_ms"], 5000);
        if label.contains("check of") {
            assert!(ran, "{label}: the check did not run");
        }
    }
    let (reason, elapsed) = control.join().unwrap();
    println!("unwritable hello with the default write timeout: {reason:?} after {elapsed:?}");
    let Some(EndReason::Timeout(error)) = &reason else {
        panic!("control ended with {reason:?}")
    };
    assert_eq!(error.params["timeout_ms"], 5000);
    assert!(elapsed < Duration::from_secs(6));
}

#[test]
fn handshake_write_names_the_write_timeout_when_it_expires_first() {
    let _serial = serial();
    let _guard = support::Watchdog::new("handshake write timeout", Duration::from_secs(30));
    let mut seen = BTreeMap::<String, u32>::new();
    for _ in 0..5 {
        // Sixteen bytes of room: the hello cannot be written, and the peer never reads.
        let (a, b) = MemoryTransport::pair_with_capacity(16);
        let started = Instant::now();
        let client = Connection::client(
            a,
            suite::hello("test", 10000),
            [],
            Some("guardian"),
            None,
            ConnectionOptions {
                write_timeout: Duration::from_millis(100),
                ..Default::default()
            },
        )
        .unwrap();
        let (_, reason) = events_until_end(&client, Duration::from_secs(3));
        let reason = reason.expect("final event");
        assert!(started.elapsed() < Duration::from_secs(1));
        *seen.entry(describe(&reason)).or_default() += 1;
        client.close(Duration::ZERO);
        drop(b);
    }
    println!("hello that cannot be written, write timeout 100 ms: {seen:?}");
    assert_eq!(seen.get("Timeout IPC_TIMEOUT 100"), Some(&5), "{seen:?}");
}

#[test]
fn durations_too_long_for_a_deadline_mean_no_deadline() {
    let _serial = serial();
    let _guard = support::Watchdog::new("longest durations", Duration::from_secs(60));
    for (kind, pair) in pairs() {
        let (server, raw) = suite::raw_server(pair(), 10000, Default::default());
        let first = server.clone();
        let unsent = within(Duration::from_secs(3), move || first.close(Duration::MAX));
        assert_eq!(unsent, Some(Ok(0)), "{kind}: close(Duration::MAX)");
        let second = server.clone();
        let again = within(Duration::from_secs(3), move || second.close(Duration::ZERO));
        assert_eq!(again, Some(Ok(0)), "{kind}: second close");
        drop(raw);

        let exchange = within(Duration::from_secs(10), move || {
            let (client, server) = suite::connections(
                pair(),
                10000,
                ConnectionOptions {
                    write_timeout: Duration::MAX,
                    ..Default::default()
                },
            );
            suite::ready(&client);
            suite::ready(&server);
            for (from, to, seq) in [(&client, &server, 1), (&server, &client, 2)] {
                from.sender()
                    .send_notification::<SessionHeartbeatMethod>(
                        &suite::heartbeat(seq, 10),
                        SendWait::UntilEnd,
                    )
                    .unwrap();
                let Some(ConnectionEvent::Event(Event::Message(message))) = to.next_event(None)
                else {
                    panic!("heartbeat")
                };
                assert_eq!(
                    envelope::typed_params::<SessionHeartbeatMethod>(&message, "test")
                        .unwrap()
                        .seq,
                    seq
                );
            }
            (client.close(Duration::MAX), server.close(Duration::MAX))
        });
        assert_eq!(
            exchange,
            Some(Ok((0, 0))),
            "{kind}: write timeout of Duration::MAX"
        );
        println!("{kind}: close(Duration::MAX) and a write timeout of Duration::MAX work");
    }
}

#[test]
fn oversized_hello_result_refuses_both_sides() {
    let _serial = serial();
    let _guard = support::Watchdog::new("oversized hello result", Duration::from_secs(30));
    for (kind, pair) in pairs() {
        let (a, b) = pair();
        let run = suite::run_id();
        // The hello result carries the run id too, so it is larger than this server's maximum.
        let mut local = suite::hello("guardian", 300);
        local.capabilities = vec!["x".repeat(120)];
        let server = Connection::server(
            b,
            local,
            [],
            Some("test"),
            run.clone(),
            |_, _| Ok(()),
            Default::default(),
        )
        .unwrap();
        let client = Connection::client(
            a,
            suite::hello("test", 10000),
            [],
            Some("guardian"),
            Some(run),
            Default::default(),
        )
        .unwrap();
        let (events, reason) = events_until_end(&server, Duration::from_secs(3));
        assert!(events.is_empty(), "{kind}: server events {events:?}");
        let Some(EndReason::Refused(error)) = reason else {
            panic!("{kind}: server ended with {reason:?}")
        };
        assert_eq!(error.code, "IPC_MESSAGE_TOO_LARGE");
        assert_eq!(error.params["limit_bytes"], 300);
        assert!(error.params["size_bytes"].as_u64().unwrap() > 300);
        let (client_events, client_reason) = events_until_end(&client, Duration::from_secs(3));
        assert!(client_events.is_empty(), "{kind}: {client_events:?}");
        assert!(
            matches!(&client_reason, Some(EndReason::Refused(refusal)) if *refusal == error),
            "{kind}: client ended with {client_reason:?}"
        );
        println!("oversized hello result, {kind}: both sides refused with {error:?}");
        client.close(Duration::ZERO);
        server.close(Duration::ZERO);
    }
}

#[test]
fn hello_result_over_the_client_maximum_refuses_both_sides() {
    let _serial = serial();
    let _guard = support::Watchdog::new(
        "hello result over the client maximum",
        Duration::from_secs(30),
    );
    for (kind, pair) in pairs() {
        let (a, b) = pair();
        let run = suite::run_id();
        // The result fits this server's own maximum but not the 400 bytes its client announced.
        let mut local = suite::hello("guardian", 10000);
        local.capabilities = vec!["x".repeat(600)];
        let server = Connection::server(
            b,
            local,
            [],
            Some("test"),
            run.clone(),
            |_, _| Ok(()),
            Default::default(),
        )
        .unwrap();
        let client = Connection::client(
            a,
            suite::hello("test", 400),
            [],
            Some("guardian"),
            Some(run),
            Default::default(),
        )
        .unwrap();
        let (events, reason) = events_until_end(&server, Duration::from_secs(3));
        assert!(events.is_empty(), "{kind}: server events {events:?}");
        let Some(EndReason::Refused(error)) = reason else {
            panic!("{kind}: server ended with {reason:?}")
        };
        assert_eq!(error.code, "IPC_MESSAGE_TOO_LARGE");
        assert_eq!(error.params["limit_bytes"], 400);
        assert!(error.params["size_bytes"].as_u64().unwrap() > 400);
        let (client_events, client_reason) = events_until_end(&client, Duration::from_secs(3));
        assert!(client_events.is_empty(), "{kind}: {client_events:?}");
        assert!(
            matches!(&client_reason, Some(EndReason::Refused(refusal)) if *refusal == error),
            "{kind}: client ended with {client_reason:?}"
        );
        client.close(Duration::ZERO);
        server.close(Duration::ZERO);
    }
}
