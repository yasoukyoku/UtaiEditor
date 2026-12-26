// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules of the runner, the endpoint and the decoder that need a precise scenario:
//! the order of waiting senders, Until, closing, limits, counters, request ids and
//! the exact bounds of frames and messages.
#[path = "support/rules.rs"]
mod rules;
#[allow(
    dead_code,
    reason = "The common suite is shared by separate test binaries"
)]
#[path = "support/runner.rs"]
mod suite;
mod support;
use rules::{Pair, Peer, heartbeat_seq, join_within, pairs, served, until};
use serde_json::json;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use suite::{fill, heartbeat, hello, run_id};
use utai_ipc::{Endpoint, *};
use utai_protocol::{constants, methods::*, types::*};

#[global_allocator]
static ALLOCATOR: rules::Counting = rules::Counting;

static SERIAL: Mutex<()> = Mutex::new(());
/// Tests that measure time run one at a time; a failed one does not stop the others.
fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|error| error.into_inner())
}
fn soon() -> Instant {
    Instant::now() + Duration::from_secs(5)
}
/// The sequence number of the next event if it is a heartbeat.
fn next_heartbeat(connection: &Connection) -> Option<u64> {
    match connection.next_event(Some(soon()))? {
        ConnectionEvent::Event(event) => heartbeat_seq(&event),
        _ => None,
    }
}

/// Start one sender per sequence number and let each join the line before the next starts.
fn line_up(
    connection: &Arc<Connection>,
    seqs: std::ops::Range<u64>,
) -> Vec<JoinHandle<Result<(), SendError>>> {
    let mut senders = Vec::new();
    for seq in seqs {
        let sender = connection.sender();
        let waiting = connection.counters().waiting_senders;
        senders.push(thread::spawn(move || {
            sender
                .send_notification::<SessionHeartbeatMethod>(&heartbeat(seq, 0), SendWait::UntilEnd)
        }));
        until("the sender joins the line", Duration::from_secs(5), || {
            connection.counters().waiting_senders == waiting + 1
        });
    }
    senders
}
#[test]
fn waiting_senders_take_turns_in_arrival_order() {
    let _serial = serial();
    let _guard = support::Watchdog::new("senders in arrival order", Duration::from_secs(60));
    const SENDERS: u64 = 8;
    let expected: Vec<u64> = (0..SENDERS).collect();
    for (name, pair) in pairs() {
        for round in 0..6 {
            // They wait for readiness; the hello is answered when all stand in line.
            let (client, mut peer, id) = rules::unanswered_client(pair(), 4096, Default::default());
            let senders = line_up(&client, 0..SENDERS);
            rules::answer_hello(&mut peer, id, 4096);
            let order: Vec<u64> = (0..SENDERS)
                .map(|_| heartbeat_seq(&peer.next()).expect("heartbeat"))
                .collect();
            assert_eq!(order, expected, "{name}, round {round}: after readiness");
            for sender in senders {
                sender.join().unwrap().unwrap();
            }
            client.close(Duration::ZERO);

            // They wait for room; the peer reads once all stand in line.
            let (server, mut peer, _) = served(
                pair(),
                4096,
                4096,
                ConnectionOptions {
                    outbound_bytes: Some(8192),
                    ..Default::default()
                },
            );
            assert!(fill(&server, 1000, 3000) > 0);
            let senders = line_up(&server, 0..SENDERS);
            let mut order = Vec::new();
            while order.len() < expected.len() {
                let seq = heartbeat_seq(&peer.next()).expect("heartbeat");
                if seq < 1000 {
                    order.push(seq);
                }
            }
            assert_eq!(order, expected, "{name}, round {round}: after room");
            for sender in senders {
                sender.join().unwrap().unwrap();
            }
            drop(peer);
            server.close(Duration::ZERO);
        }
    }
}

/// One send with SendWait::Until on its own thread: the result and how long it took.
fn send_until(connection: &Arc<Connection>, wait: Duration) -> (Result<(), SendError>, Duration) {
    let sender = connection.sender();
    let started = Instant::now();
    let limit = started + wait;
    let send = thread::spawn(move || {
        sender.send_notification::<SessionHeartbeatMethod>(&heartbeat(7, 0), SendWait::Until(limit))
    });
    match join_within(send, wait + Duration::from_secs(3)) {
        Some(result) => (result, started.elapsed()),
        None => {
            connection.close(Duration::ZERO);
            panic!("a send with Until({wait:?}) still waited 3 s after its deadline");
        }
    }
}
#[test]
fn until_gives_up_at_its_deadline() {
    let _serial = serial();
    let _guard = support::Watchdog::new("sends with Until", Duration::from_secs(60));
    let wait = Duration::from_millis(100);
    for (name, pair) in pairs() {
        // Waiting for readiness.
        let (client, peer, _) = rules::unanswered_client(pair(), 4096, Default::default());
        let (result, took) = send_until(&client, wait);
        assert!(
            matches!(result, Err(SendError::NoRoom)),
            "{name}: {result:?}"
        );
        assert!(took >= wait, "{name}: gave up after {took:?}");
        let counters = client.counters();
        assert_eq!((counters.waiting_senders, counters.queued_frames), (0, 1));
        drop(peer);
        client.close(Duration::ZERO);

        // Waiting for room, first in line and then behind another sender.
        let (server, mut peer, _) = served(
            pair(),
            4096,
            4096,
            ConnectionOptions {
                outbound_bytes: Some(8192),
                ..Default::default()
            },
        );
        fill(&server, 1000, 3000);
        let queued = server.counters().queued_frames;
        let (result, took) = send_until(&server, wait);
        assert!(
            matches!(result, Err(SendError::NoRoom)),
            "{name}: {result:?}"
        );
        assert!(took >= wait, "{name}: gave up after {took:?}");
        let first = line_up(&server, 1..2);
        let (result, took) = send_until(&server, wait);
        assert!(
            matches!(result, Err(SendError::NoRoom)),
            "{name}: {result:?}"
        );
        assert!(took >= wait, "{name}: gave up after {took:?}");
        let counters = server.counters();
        assert_eq!(
            (counters.waiting_senders, counters.queued_frames),
            (1, queued)
        );
        // The sender in front keeps its turn.
        while heartbeat_seq(&peer.next()) != Some(1) {}
        for sender in first {
            sender.join().unwrap().unwrap();
        }
        drop(peer);
        server.close(Duration::ZERO);
    }
}

#[test]
fn closing_discards_and_counts_events_without_room() {
    let _serial = serial();
    let _guard = support::Watchdog::new("discarded while closing", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, mut peer, _) = served(
            pair(),
            4096,
            4096,
            ConnectionOptions {
                inbound_events: 1,
                ..Default::default()
            },
        );
        let mut bytes = Vec::new();
        for seq in 0..5 {
            bytes.extend(peer.heartbeat_bytes(seq, 10));
        }
        peer.write(&bytes);
        until("the reader waits for room", Duration::from_secs(5), || {
            server.counters().inbound_waits > 0
        });
        server.close(Duration::ZERO);
        let discarded = server.counters().discarded_events;
        let mut messages = 0;
        loop {
            match server.next_event(Some(Instant::now())) {
                Some(ConnectionEvent::Event(Event::Message(_))) => messages += 1,
                Some(ConnectionEvent::Ended(EndReason::LocalClose)) => break,
                other => panic!("{name}: unexpected event {other:?}"),
            }
        }
        assert_eq!(messages, 1, "{name}: one message had room");
        assert!(
            (1..=4).contains(&discarded),
            "{name}: {discarded} discarded events counted"
        );
    }
}

#[test]
fn closing_sends_no_automatic_replies() {
    let _serial = serial();
    let _guard = support::Watchdog::new(
        "no automatic replies while closing",
        Duration::from_secs(30),
    );
    for (name, pair) in pairs() {
        let (server, mut peer, _) = served(
            pair(),
            4096,
            4096,
            ConnectionOptions {
                outbound_bytes: Some(8192),
                ..Default::default()
            },
        );
        fill(&server, 1000, 3000);
        let closing = {
            let server = server.clone();
            thread::spawn(move || server.close(Duration::from_secs(10)))
        };
        rules::until_closing(&server);
        let queued = server.counters().queued_frames;
        let mut bytes = peer
            .endpoint
            .send_request::<SessionStatsMethod>(Id::Number(77), &Empty {})
            .unwrap();
        bytes.extend(
            Frame::Json(
                serde_json::to_vec(
                    &json!({"jsonrpc":"2.0","id":78,"method":"future.method","params":{}}),
                )
                .unwrap(),
            )
            .encode(),
        );
        bytes.extend(peer.heartbeat_bytes(5, 0));
        peer.write(&bytes);
        // The heartbeat follows both requests, so they have been handled when it arrives.
        assert_eq!(next_heartbeat(&server), Some(5), "{name}");
        let stats = server.stats();
        let replies = |method: &str| stats.by_method.get(method).map_or(0, |row| row.msgs_out);
        assert_eq!(stats.by_method[SESSION_STATS].msgs_in, 1, "{name}");
        assert_eq!(
            (replies(SESSION_STATS), replies("future.method")),
            (0, 0),
            "{name}"
        );
        assert_eq!(server.counters().queued_frames, queued, "{name}");
        drop(peer);
        let unsent = join_within(closing, Duration::from_secs(5)).expect("close ends");
        let counters = server.counters();
        assert_eq!(counters.completed_frames + unsent, counters.queued_frames);
    }
}

#[test]
fn protocol_error_notice_follows_queued_frames() {
    let _serial = serial();
    let _guard = support::Watchdog::new("notice behind queued frames", Duration::from_secs(60));
    for (name, pair) in pairs() {
        for round in 0..20 {
            let (server, mut peer, _) = served(pair(), 16384, 16384, Default::default());
            for seq in 0..14 {
                thread::sleep(Duration::from_millis(1));
                let _ = server.sender().send_notification::<SessionHeartbeatMethod>(
                    &heartbeat(seq, 15000),
                    SendWait::NoWait,
                );
            }
            assert!(server.counters().queued_bytes > 0, "{name}: nothing queued");
            peer.write(b"Content-Length: bad\r\n\r\n");
            thread::sleep(Duration::from_millis(5));
            let notice = loop {
                match peer.next_until(soon()) {
                    Some(Event::Message(message)) => {
                        if let Ok(value) =
                            envelope::typed_params::<SessionProtocolErrorMethod>(&message, "test")
                        {
                            break value.error;
                        }
                    }
                    Some(other) => panic!("{name}, round {round}: unexpected event {other:?}"),
                    None => panic!("{name}, round {round}: the stream ended before the notice"),
                }
            };
            assert_eq!(notice.code, constants::IPC_FRAME_MALFORMED);
            let reason = suite::ended(&server);
            assert!(
                matches!(&reason, EndReason::FatalFraming(error) if *error == notice),
                "{name}: {reason:?}"
            );
            server.close(Duration::ZERO);
        }
    }
}

#[test]
fn fatal_header_closes_after_a_second_when_the_peer_never_reads() {
    let _serial = serial();
    let _guard = support::Watchdog::new("close after a fatal header", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, mut peer, _) = served(pair(), 16384, 16384, Default::default());
        fill(&server, 0, 15000);
        assert!(server.counters().queued_bytes > 0, "{name}: nothing queued");
        let started = Instant::now();
        peer.write(b"Content-Length: bad\r\n\r\n");
        // The peer never reads; its writes fail once our end of the transport is gone.
        while peer
            .parts
            .writer
            .write_all(b" ", Some(Instant::now() + Duration::from_secs(1)))
            .is_ok()
        {
            assert!(
                started.elapsed() < Duration::from_secs(3),
                "{name}: the transport is still open 3 s after a fatal header"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let closed = started.elapsed();
        assert!(
            closed >= Duration::from_millis(950),
            "{name}: closed after {closed:?}, before the writer had its second"
        );
        let reason = suite::ended(&server);
        assert!(
            matches!(reason, EndReason::FatalFraming(_)),
            "{name}: {reason:?}"
        );
        assert!(
            server.close(Duration::ZERO) > 0,
            "{name}: no frame was cut off"
        );
    }
}

#[test]
fn broken_pipe_frees_a_waiting_sender_while_the_host_is_idle() {
    let _serial = serial();
    let _guard = support::Watchdog::new("broken pipe and waiting sender", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, mut peer, _) = served(
            pair(),
            16384,
            16384,
            ConnectionOptions {
                inbound_events: 1,
                ..Default::default()
            },
        );
        // The host takes no events, so the reader waits for room and cannot see the peer go.
        let mut bytes = Vec::new();
        for seq in 0..4 {
            bytes.extend(peer.heartbeat_bytes(seq, 1));
        }
        peer.write(&bytes);
        until("the reader waits for room", Duration::from_secs(5), || {
            server.counters().inbound_waits > 0
        });
        let sender = server.sender();
        let waiting = thread::spawn(move || {
            loop {
                if let Err(error) = sender.send_notification::<SessionHeartbeatMethod>(
                    &heartbeat(9, 15000),
                    SendWait::UntilEnd,
                ) {
                    return error;
                }
            }
        });
        until("a sender waits in line", Duration::from_secs(5), || {
            server.counters().waiting_senders > 0
        });
        drop(peer);
        let Some(error) = join_within(waiting, Duration::from_secs(3)) else {
            server.close(Duration::ZERO);
            panic!("{name}: the sender still waits 3 s after the pipe broke");
        };
        assert!(
            matches!(&error, SendError::Error(error) if error.code == constants::IPC_PEER_GONE),
            "{name}: {error:?}"
        );
        server.close(Duration::ZERO);
    }
}

#[test]
fn frames_dropped_after_a_broken_pipe_count_as_unsent() {
    let _serial = serial();
    let _guard = support::Watchdog::new("dropped frames are unsent", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, peer, _) = served(pair(), 16384, 16384, Default::default());
        fill(&server, 0, 15000);
        assert!(
            server.counters().queued_bytes > 15000,
            "{name}: frames wait"
        );
        drop(peer);
        until(
            "senders learn that the peer is gone",
            Duration::from_secs(5),
            || {
                matches!(
                    server.sender().send_notification::<SessionHeartbeatMethod>(
                        &heartbeat(0, 0),
                        SendWait::NoWait
                    ),
                    Err(SendError::Error(_))
                )
            },
        );
        let unsent = server.close(Duration::ZERO);
        let counters = server.counters();
        assert!(unsent >= 2, "{name}: {unsent} unsent");
        assert_eq!(
            counters.completed_frames + unsent,
            counters.queued_frames,
            "{name}: {counters:?}"
        );
    }
}

#[test]
fn a_second_close_waits_for_the_first_and_agrees() {
    let _serial = serial();
    let _guard = support::Watchdog::new("second close", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, peer, _) = served(pair(), 16384, 16384, Default::default());
        fill(&server, 0, 15000);
        let first = {
            let server = server.clone();
            thread::spawn(move || server.close(Duration::from_millis(500)))
        };
        rules::until_closing(&server);
        let second = server.close(Duration::ZERO);
        let unsent = first.join().unwrap();
        assert!(unsent > 0, "{name}: the peer read nothing");
        assert_eq!(second, unsent, "{name}: the second close");
        assert_eq!(
            server.close(Duration::ZERO),
            unsent,
            "{name}: a third close"
        );
        drop(peer);
    }
}

/// A server whose check takes longer than the 5 seconds of the handshake limit; returns its final reason, or none if it is
/// ready then.
fn outlast_the_deadline(
    parts: (transport::TransportParts, transport::TransportParts),
    options: ConnectionOptions,
) -> Option<EndReason> {
    let (client_end, server_end) = parts;
    let server = Connection::server(
        server_end,
        hello("guardian", 4096),
        [],
        Some("test"),
        run_id(),
        |_, _| {
            let wait = constants::HANDSHAKE_TIMEOUT_MS + 300;
            thread::sleep(Duration::from_millis(wait));
            Ok(())
        },
        options,
    )
    .unwrap();
    let endpoint = Endpoint::new(4096, 0, "test", Some("guardian"));
    let mut peer = Peer::new(client_end, endpoint);
    let bytes = peer.hello_bytes(4096);
    peer.write(&bytes);
    let is_ready = server.wait_ready(None).is_ok();
    let reason = (!is_ready).then(|| suite::ended(&server));
    server.close(Duration::ZERO);
    reason
}
#[test]
fn deadline_passing_during_the_check_is_a_timeout() {
    // A time limit is asserted, so the test runs alone among the timing tests of this binary.
    let _serial = serial();
    let _guard = support::Watchdog::new("deadline during the check", Duration::from_secs(30));
    // Both transports at once, as each takes more than five seconds, and beside them the same with a longer limit.
    let longer = ConnectionOptions {
        handshake_timeout: Duration::from_secs(60),
        ..Default::default()
    };
    let run = |pair: Pair, options| {
        let parts = pair();
        thread::spawn(move || outlast_the_deadline(parts, options))
    };
    let runs: Vec<_> = pairs()
        .into_iter()
        .map(|(name, pair)| {
            let limited = run(pair, suite::five_seconds());
            (name, limited, run(pair, longer.clone()))
        })
        .collect();
    for (name, limited, longer) in runs {
        let reason = limited.join().unwrap();
        let timed_out = matches!(
            &reason,
            Some(EndReason::Timeout(error)) if error.code == constants::IPC_TIMEOUT
        );
        assert!(timed_out, "{name}: {reason:?}");
        let reason = longer.join().unwrap();
        assert!(reason.is_none(), "{name}: {reason:?}");
    }
}

/// A ready pair that stays idle beyond the handshake deadline and then talks both ways.
fn idle_past_the_handshake_deadline(
    parts: (transport::TransportParts, transport::TransportParts),
) -> Result<(), String> {
    let (client, server) = suite::connections(parts, 4096, suite::five_seconds());
    suite::ready(&client);
    suite::ready(&server);
    thread::sleep(Duration::from_millis(constants::HANDSHAKE_TIMEOUT_MS + 500));
    for (seq, from, to) in [(1, &client, &server), (2, &server, &client)] {
        let sent = from
            .sender()
            .send_notification::<SessionHeartbeatMethod>(&heartbeat(seq, 0), SendWait::NoWait);
        if sent.is_err() || next_heartbeat(to) != Some(seq) {
            return Err(format!("heartbeat {seq}: {sent:?}"));
        }
    }
    client.close(Duration::ZERO);
    server.close(Duration::ZERO);
    Ok(())
}
#[test]
fn ready_connections_outlive_the_handshake_deadline() {
    // A time limit is asserted, so the test runs alone among the timing tests of this binary.
    let _serial = serial();
    let _guard = support::Watchdog::new("after the handshake deadline", Duration::from_secs(30));
    // Both transports at once, as each takes more than five seconds.
    let runs: Vec<_> = pairs()
        .into_iter()
        .map(|(name, pair)| {
            let parts = pair();
            (
                name,
                thread::spawn(move || idle_past_the_handshake_deadline(parts)),
            )
        })
        .collect();
    for (name, run) in runs {
        if let Err(error) = run.join().unwrap() {
            panic!("{name}: {error}");
        }
    }
}

#[test]
fn ready_carries_the_process_id_of_the_transport() {
    let _serial = serial();
    let _guard = support::Watchdog::new("process id in Ready", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (mut client_end, mut server_end) = pair();
        // Memory transports have no process; give them distinct numbers.
        client_end.peer_process_id.get_or_insert(4242);
        server_end.peer_process_id.get_or_insert(4343);
        let (client_sees, server_sees) = (client_end.peer_process_id, server_end.peer_process_id);
        let checked = Arc::new(Mutex::new(None));
        let run = run_id();
        let server = Connection::server(
            server_end,
            hello("guardian", 4096),
            [],
            Some("test"),
            run.clone(),
            {
                let checked = checked.clone();
                move |_, pid| {
                    *checked.lock().unwrap() = Some(pid);
                    Ok(())
                }
            },
            Default::default(),
        )
        .unwrap();
        let client = Connection::client(
            client_end,
            hello("test", 4096),
            [],
            Some("guardian"),
            Some(run),
            Default::default(),
        )
        .unwrap();
        assert_eq!(
            suite::ready(&server).peer_process_id,
            server_sees,
            "{name}: server"
        );
        assert_eq!(
            suite::ready(&client).peer_process_id,
            client_sees,
            "{name}: client"
        );
        assert_eq!(*checked.lock().unwrap(), Some(server_sees), "{name}: check");
        if name == "pipe" {
            assert_eq!(server_sees, Some(std::process::id()));
        }
        client.close(Duration::ZERO);
        server.close(Duration::ZERO);
    }
}

#[test]
fn server_sends_within_the_smaller_limit_of_its_client() {
    let _serial = serial();
    let _guard = support::Watchdog::new("server send limit", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, peer, ready) = served(
            pair(),
            100000,
            1024,
            ConnectionOptions {
                outbound_bytes: Some(4096),
                ..Default::default()
            },
        );
        assert_eq!(ready.negotiated.max_message_bytes, 1024);
        let result = server
            .sender()
            .send_notification::<SessionHeartbeatMethod>(&heartbeat(1, 2000), SendWait::NoWait);
        assert!(
            matches!(&result, Err(SendError::Error(error))
                if error.code == constants::IPC_MESSAGE_TOO_LARGE && error.params["limit_bytes"] == 1024),
            "{name}: {result:?}"
        );
        // Room is kept for one message of the negotiated size, not of our own maximum.
        assert!(fill(&server, 0, 300) > 0);
        let peak = server.counters().peak_queued_bytes;
        assert!(
            peak > 4096 - 1024,
            "{name}: queue never held more than {peak} bytes"
        );
        drop(peer);
        server.close(Duration::ZERO);
    }
}

#[test]
fn answered_request_ids_can_be_used_again() {
    let _serial = serial();
    let _guard = support::Watchdog::new("request ids used again", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, mut peer, _) = served(pair(), 4096, 4096, Default::default());
        for round in 0..2 {
            // The connection answers the statistics itself.
            let bytes = peer
                .endpoint
                .send_request::<SessionStatsMethod>(Id::Number(5), &Empty {})
                .unwrap();
            peer.write(&bytes);
            let answer = peer.next_answer(Instant::now() + Duration::from_secs(2));
            assert!(
                matches!(
                    answer,
                    Some(Envelope::Response {
                        id: Id::Number(5),
                        ..
                    })
                ),
                "{name}, round {round}: {answer:?}"
            );
            // The host answers with a result and with an error.
            for (id, refuse) in [(7, false), (8, true)] {
                let bytes = peer
                    .endpoint
                    .send_request::<TaskCancelMethod>(
                        Id::Number(id),
                        &TaskCancel {
                            task_id: "one".into(),
                        },
                    )
                    .unwrap();
                peer.write(&bytes);
                let event = server.next_event(Some(soon()));
                let Some(ConnectionEvent::Event(Event::Message(Envelope::Request {
                    id: received,
                    ..
                }))) = event
                else {
                    panic!("{name}, round {round}: request {id} arrived as {event:?}")
                };
                let sender = server.sender();
                let sent = if refuse {
                    let error = RpcError::application(peer_gone("test", "refused"));
                    sender.send_error(received, error, SendWait::NoWait)
                } else {
                    let result = TaskCancelResult { accepted: true };
                    sender.send_response::<TaskCancelMethod>(received, &result, SendWait::NoWait)
                };
                sent.unwrap();
                let answer = peer.next_answer(Instant::now() + Duration::from_secs(2));
                assert!(
                    matches!(&answer, Some(Envelope::Response { id: Id::Number(n), .. }) if *n == id && !refuse)
                        || matches!(&answer, Some(Envelope::Error { id: Some(Id::Number(n)), .. }) if *n == id && refuse),
                    "{name}, round {round}: {answer:?}"
                );
            }
        }
        // An answered request cannot be answered again.
        let result = server.sender().send_response::<TaskCancelMethod>(
            Id::Number(7),
            &TaskCancelResult { accepted: true },
            SendWait::NoWait,
        );
        assert!(
            matches!(&result, Err(SendError::Error(error)) if error.code == constants::IPC_FRAME_MALFORMED),
            "{name}: {result:?}"
        );
        drop(peer);
        server.close(Duration::ZERO);
    }
}

#[test]
fn an_empty_queue_takes_a_message_above_its_byte_bound() {
    let _serial = serial();
    let _guard = support::Watchdog::new("empty queue and a tiny bound", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, mut peer, _) = served(
            pair(),
            4096,
            4096,
            ConnectionOptions {
                outbound_bytes: Some(1),
                ..Default::default()
            },
        );
        for seq in 0..3 {
            // Each one finds room once the writer has taken the one before.
            until(
                "an empty queue takes the message",
                Duration::from_secs(5),
                || {
                    server
                        .sender()
                        .send_notification::<SessionHeartbeatMethod>(
                            &heartbeat(seq, 3000),
                            SendWait::NoWait,
                        )
                        .is_ok()
                },
            );
            assert_eq!(heartbeat_seq(&peer.next()), Some(seq), "{name}");
        }
        drop(peer);
        server.close(Duration::ZERO);
    }
}

#[test]
fn taken_events_give_their_bytes_back() {
    let _serial = serial();
    let _guard = support::Watchdog::new("inbound bytes given back", Duration::from_secs(30));
    for (name, pair) in pairs() {
        let (server, mut peer, _) = served(
            pair(),
            10000,
            10000,
            ConnectionOptions {
                inbound_bytes: Some(4000),
                ..Default::default()
            },
        );
        for round in 0..3 {
            // Three messages of about 1000 bytes fit at once, round after round. The answer
            // to the statistics request behind them shows that the reader got past them.
            let mut bytes = Vec::new();
            for seq in 0..3 {
                bytes.extend(peer.heartbeat_bytes(round * 10 + seq, 1000));
            }
            bytes.extend(
                peer.endpoint
                    .send_request::<SessionStatsMethod>(Id::Number(round as i64 + 1), &Empty {})
                    .unwrap(),
            );
            peer.write(&bytes);
            let answer = peer.next_answer(soon());
            assert!(
                matches!(answer, Some(Envelope::Response { .. })),
                "{name}, round {round}: {answer:?}"
            );
            assert_eq!(server.counters().inbound_waits, 0, "{name}, round {round}");
            for seq in 0..3 {
                assert_eq!(next_heartbeat(&server), Some(round * 10 + seq), "{name}");
            }
        }
        drop(peer);
        server.close(Duration::ZERO);
    }
}

fn task_cancel(endpoint: &mut Endpoint, id: i64) -> Result<Vec<u8>, ErrorObject> {
    endpoint.send_request::<TaskCancelMethod>(
        Id::Number(id),
        &TaskCancel {
            task_id: "one".into(),
        },
    )
}
fn request_frame(id: i64, method: &str) -> Vec<u8> {
    let value = json!({"jsonrpc":"2.0","id":id,"method":method,"params":{}});
    Frame::Json(serde_json::to_vec(&value).unwrap()).encode()
}
fn is_request(events: &[Event]) -> bool {
    matches!(events, [Event::Message(Envelope::Request { .. })])
}
fn is_diagnostic(events: &[Event]) -> bool {
    matches!(events, [Event::ProtocolError(error)] if error.code == constants::IPC_FRAME_MALFORMED)
}
#[test]
fn endpoint_frees_answered_ids_and_refuses_open_duplicates() {
    let _guard = support::Watchdog::new("endpoint request ids", Duration::from_secs(20));
    let mut core = Endpoint::new(10000, 0, "core", Some("shell"));
    let mut shell = Endpoint::new(10000, 0, "shell", Some("core"));
    // An open id is refused a second time on both sides.
    let request = task_cancel(&mut shell, 1).unwrap();
    assert!(is_request(&core.feed(&request)));
    let error = task_cancel(&mut shell, 1).unwrap_err();
    assert_eq!(error.code, constants::IPC_FRAME_MALFORMED);
    let events = core.feed(&request);
    assert!(is_diagnostic(&events), "{events:?}");
    // A response closes the request on both sides, once.
    let result = TaskCancelResult { accepted: true };
    let answer = core
        .send_response::<TaskCancelMethod>(Id::Number(1), &result)
        .unwrap();
    assert!(
        core.send_response::<TaskCancelMethod>(Id::Number(1), &result)
            .is_err()
    );
    assert!(matches!(
        &shell.feed(&answer)[..],
        [Event::Message(Envelope::Response { .. })]
    ));
    let request = task_cancel(&mut shell, 1).unwrap();
    assert!(is_request(&core.feed(&request)));
    // So does an error response.
    let refusal = || RpcError::application(peer_gone("shell", "refused"));
    let answer = core.send_error(Id::Number(1), refusal()).unwrap();
    assert!(core.send_error(Id::Number(1), refusal()).is_err());
    assert!(matches!(
        &shell.feed(&answer)[..],
        [Event::Message(Envelope::Error { .. })]
    ));
    let request = task_cancel(&mut shell, 1).unwrap();
    assert!(is_request(&core.feed(&request)));
    // And an automatic reply, for a known and an unknown method.
    for round in 0..2 {
        for frame in [
            request_frame(2, SESSION_STATS),
            request_frame(3, "future.method"),
        ] {
            let events = core.feed(&frame);
            let [Event::Reply(reply)] = &events[..] else {
                panic!("round {round}: {events:?}")
            };
            core.send_reply(reply).unwrap();
        }
    }
    let events = core.feed(&request_frame(2, SESSION_STATS));
    let [Event::Reply(reply)] = &events[..] else {
        panic!("{events:?}")
    };
    core.send_reply(reply).unwrap();
    assert!(core.send_reply(reply).is_err());
}

#[test]
fn responses_are_accepted_once() {
    let _guard = support::Watchdog::new("responses once", Duration::from_secs(20));
    let mut core = Endpoint::new(10000, 0, "core", Some("shell"));
    let mut shell = Endpoint::new(10000, 0, "shell", Some("core"));
    for id in [1, 2] {
        core.feed(&task_cancel(&mut shell, id).unwrap());
    }
    let answer = core
        .send_response::<TaskCancelMethod>(Id::Number(1), &TaskCancelResult { accepted: true })
        .unwrap();
    let refusal = core
        .send_error(
            Id::Number(2),
            RpcError::application(peer_gone("shell", "refused")),
        )
        .unwrap();
    assert!(matches!(
        &shell.feed(&answer)[..],
        [Event::Message(Envelope::Response { .. })]
    ));
    assert!(matches!(
        &shell.feed(&refusal)[..],
        [Event::Message(Envelope::Error { .. })]
    ));
    // The same answers again and one for an id never asked are diagnostics only.
    let stranger = Frame::Json(
        serde_json::to_vec(&json!({"jsonrpc":"2.0","id":99,"result":{"accepted":true}})).unwrap(),
    )
    .encode();
    for bytes in [answer, refusal, stranger] {
        let events = shell.feed(&bytes);
        assert!(is_diagnostic(&events), "{events:?}");
    }
}

#[test]
fn messages_of_exactly_the_limit_pass() {
    let _guard = support::Watchdog::new("message limit", Duration::from_secs(20));
    let value = heartbeat(1, 100);
    let body = envelope::encode(
        &envelope::notification::<SessionHeartbeatMethod>(&value, "core").unwrap(),
        "core",
    )
    .unwrap();
    let size = body.len();
    let wire = Endpoint::new(size, 0, "core", Some("shell"))
        .send_notification::<SessionHeartbeatMethod>(&value)
        .unwrap();
    assert_eq!(wire, Frame::Json(body).encode());
    let error = Endpoint::new(size - 1, 0, "core", Some("shell"))
        .send_notification::<SessionHeartbeatMethod>(&value)
        .unwrap_err();
    assert_eq!(error.code, constants::IPC_MESSAGE_TOO_LARGE);
    assert_eq!(
        (&error.params["size_bytes"], &error.params["limit_bytes"]),
        (&json!(size), &json!(size - 1))
    );
    // A receiver with exactly that limit takes it; one byte less refuses it and goes on.
    let events = Endpoint::new(size, 0, "shell", Some("core")).feed(&wire);
    assert!(matches!(&events[..], [Event::Message(_)]), "{events:?}");
    let mut smaller = Endpoint::new(size - 1, 0, "shell", Some("core"));
    let events = smaller.feed(&wire);
    assert!(
        matches!(&events[..], [Event::Reply(_), Event::ProtocolError(error)] if error.code == constants::IPC_MESSAGE_TOO_LARGE),
        "{events:?}"
    );
    let events = smaller.feed(&request_frame(4, SESSION_STATS));
    assert!(matches!(&events[..], [Event::Reply(_)]), "{events:?}");
}

/// A header of exactly `total` bytes that announces a body of two bytes.
fn padded_header(total: usize) -> Vec<u8> {
    let end = b"\r\n\r\n";
    let mut header = b"Content-Length: 2\r\nX-Padding: ".to_vec();
    header.resize(total - end.len(), b'p');
    header.extend_from_slice(end);
    header
}
#[test]
fn decoder_bounds_are_exact() {
    let _guard = support::Watchdog::new("decoder bounds", Duration::from_secs(20));
    let good = Frame::Json(b"{}".to_vec()).encode();
    // A body of exactly the limit is a frame; one byte more is skipped and reported.
    for (limit, accepted) in [(10, true), (9, false)] {
        let mut bytes = Frame::Json(vec![b' '; 10]).encode();
        bytes.extend_from_slice(&good);
        let mut decoder = Decoder::new(limit, "test");
        let events = decoder.feed(&bytes);
        if accepted {
            assert_eq!(
                events,
                [
                    Ok(Frame::Json(vec![b' '; 10])),
                    Ok(Frame::Json(b"{}".to_vec()))
                ]
            );
        } else {
            assert!(
                matches!(&events[..], [Err(error), Ok(Frame::Json(_))] if !error.fatal && error.code == constants::IPC_MESSAGE_TOO_LARGE),
                "{events:?}"
            );
        }
    }
    // A header of 8192 bytes is read, one of 8193 bytes is fatal, in any chunking.
    for (total, accepted) in [(8192, true), (8193, false)] {
        let mut bytes = padded_header(total);
        assert_eq!(bytes.len(), total);
        bytes.extend_from_slice(b"{}");
        for width in [1, 7, 4096, bytes.len()] {
            let mut decoder = Decoder::new(128, "test");
            let events: Vec<_> = bytes.chunks(width).flat_map(|b| decoder.feed(b)).collect();
            if accepted {
                assert_eq!(events, [Ok(Frame::Json(b"{}".to_vec()))], "width {width}");
            } else {
                assert!(
                    matches!(&events[..], [Err(error)] if error.fatal && error.code == constants::IPC_FRAME_MALFORMED),
                    "{total} bytes, width {width}: {events:?}"
                );
                assert!(decoder.is_fatal());
            }
        }
    }
}
#[test]
fn oversized_bodies_are_skipped_without_buffering() {
    let _guard = support::Watchdog::new("oversized body memory", Duration::from_secs(20));
    let size = 16 << 20;
    let chunk = vec![b' '; 65536];
    let mut decoder = Decoder::new(1024, "test");
    let header = format!("Content-Length: {size}\r\n\r\n");
    let before = rules::allocated_by_this_thread();
    let mut events = decoder.feed(header.as_bytes());
    // Measured before the last piece: a finished body would be freed again.
    for _ in 1..size / chunk.len() {
        events.extend(decoder.feed(&chunk));
    }
    let kept = rules::allocated_by_this_thread() - before;
    assert!(
        kept < 1 << 20,
        "{kept} bytes kept while skipping a body of {size} bytes"
    );
    events.extend(decoder.feed(&chunk));
    events.extend(decoder.feed(&Frame::Json(b"{}".to_vec()).encode()));
    assert!(
        matches!(&events[..], [Err(error), Ok(Frame::Json(body))] if !error.fatal && error.code == constants::IPC_MESSAGE_TOO_LARGE && body == b"{}"),
        "{events:?}"
    );
}
#[test]
fn duplicate_content_type_is_fatal() {
    let _guard = support::Watchdog::new("duplicate content type", Duration::from_secs(20));
    let mut decoder = Decoder::new(128, "test");
    let events = decoder.feed(
        b"Content-Length: 2\r\nContent-Type: application/json\r\ncontent-type: application/json\r\n\r\n{}",
    );
    assert!(
        matches!(&events[..], [Err(error)] if error.fatal && error.code == constants::IPC_FRAME_MALFORMED),
        "{events:?}"
    );
    assert!(decoder.is_fatal());
}
#[test]
fn empty_body_is_complete_without_another_byte() {
    let _guard = support::Watchdog::new("empty body", Duration::from_secs(20));
    let bytes = b"Content-Length: 0\r\n\r\n";
    for split in 0..bytes.len() {
        let mut decoder = Decoder::new(128, "test");
        let mut events = decoder.feed(&bytes[..split]);
        assert!(events.is_empty());
        events.extend(decoder.feed(&bytes[split..]));
        assert_eq!(events, [Ok(Frame::Json(Vec::new()))], "split {split}");
        decoder.eof().unwrap();
    }
    // The endpoint answers it at once as unparsable.
    let events = Endpoint::new(128, 0, "core", Some("shell")).feed(bytes);
    assert!(
        matches!(&events[..], [Event::Reply(Envelope::Error { error, .. }), Event::ProtocolError(_)] if error.code == constants::PARSE_ERROR),
        "{events:?}"
    );
}
