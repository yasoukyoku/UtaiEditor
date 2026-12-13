// SPDX-License-Identifier: MIT OR Apache-2.0
#[allow(
    dead_code,
    reason = "The common suite is shared by separate test binaries"
)]
#[path = "support/runner.rs"]
mod suite;
mod support;
use std::time::Duration;
use utai_ipc::{
    MemoryTransport,
    transport::{Transport, TransportParts},
};
fn memory() -> (TransportParts, TransportParts) {
    let (a, b) = MemoryTransport::pair();
    (a.into_parts(), b.into_parts())
}
#[cfg(windows)]
fn pipe() -> (TransportParts, TransportParts) {
    use utai_ipc::pipe::*;
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let a = connect(&name, "test", Some("guardian"), None).unwrap();
    let b = listener.accept(None).unwrap().unwrap();
    (a.into_parts(), b.into_parts())
}
fn all_pairs() -> Vec<fn() -> (TransportParts, TransportParts)> {
    let pairs: Vec<fn() -> (TransportParts, TransportParts)> = vec![memory];
    #[cfg(windows)]
    let pairs = {
        let mut pairs = pairs;
        pairs.push(pipe);
        pairs
    };
    pairs
}
#[test]
fn a_sender_tells_an_ended_connection_from_a_refused_message() {
    use utai_ipc::{SendError, SendWait};
    use utai_protocol::methods::SessionHeartbeatMethod;
    let _guard = support::Watchdog::new("sender can send", Duration::from_secs(30));
    for pair in all_pairs() {
        let (client, server) = suite::connections(pair(), 65536, Default::default());
        suite::ready(&client);
        suite::ready(&server);
        let sender = client.sender();
        assert!(sender.can_send());
        // Larger than the peer takes: the message is refused, the connection goes on.
        let refused = sender.send_notification::<SessionHeartbeatMethod>(
            &suite::heartbeat(1, 70_000),
            SendWait::NoWait,
        );
        assert!(matches!(refused, Err(SendError::Error(_))), "{refused:?}");
        assert!(sender.can_send());
        server.close(Duration::ZERO);
        suite::ended(&client);
        assert!(!sender.can_send());
        let lost = sender.send_notification::<SessionHeartbeatMethod>(
            &suite::heartbeat(2, 10),
            SendWait::NoWait,
        );
        assert!(matches!(lost, Err(SendError::Error(_))), "{lost:?}");
    }
}

#[test]
fn a_deadline_that_has_passed_does_not_stop_a_send_that_needs_no_wait() {
    use utai_ipc::SendWait;
    use utai_protocol::methods::SessionHeartbeatMethod;
    let _guard = support::Watchdog::new("deadline in the past", Duration::from_secs(30));
    for pair in all_pairs() {
        let (client, server) = suite::connections(pair(), 65536, Default::default());
        suite::ready(&client);
        suite::ready(&server);
        let past = std::time::Instant::now();
        std::thread::sleep(Duration::from_millis(2));
        let sent = client.sender().send_notification::<SessionHeartbeatMethod>(
            &suite::heartbeat(1, 10),
            SendWait::Until(past),
        );
        // Without room it gives up at once: until_gives_up_at_its_deadline (connection_rules.rs).
        assert!(sent.is_ok(), "{sent:?}");
        client.close(Duration::ZERO);
        server.close(Duration::ZERO);
    }
}

#[test]
fn immediate_sends_stats_and_matching() {
    let _guard = support::Watchdog::new("runner immediate sends", Duration::from_secs(30));
    for pair in all_pairs() {
        suite::immediate_sends_stats_and_matching(pair());
    }
}
#[test]
fn inbound_bytes_are_bounded() {
    let _guard = support::Watchdog::new("runner inbound bytes", Duration::from_secs(30));
    for pair in all_pairs() {
        suite::inbound_bytes_are_bounded(pair());
    }
}
#[test]
fn simultaneous_mixed_size_duplex_traffic() {
    let _guard = support::Watchdog::new("runner 64 MiB duplex", Duration::from_secs(180));
    for pair in all_pairs() {
        suite::duplex_traffic(pair());
    }
}
#[test]
fn broken_write_keeps_last_messages() {
    let _guard =
        support::Watchdog::new("runner broken write last messages", Duration::from_secs(30));
    for pair in all_pairs() {
        suite::broken_write_keeps_last_messages(pair());
    }
}
#[test]
fn hello_tail_and_receive_limit() {
    let _guard = support::Watchdog::new("hello result plus next frame", Duration::from_secs(30));
    for pair in all_pairs() {
        suite::hello_tail_and_receive_limit(pair());
    }
}

#[test]
fn handshake_refusals_and_wrong_run_id() {
    use utai_ipc::*;
    use utai_protocol::types::ErrorObject;
    let _guard = support::Watchdog::new("runner handshake refusals", Duration::from_secs(30));
    for pair in all_pairs() {
        for which in 0..4 {
            let (a, b) = pair();
            let mut local = suite::hello("guardian", 10000);
            if which == 0 {
                local.protocol.major = 1;
            }
            let server_run = suite::run_id();
            let server = Connection::server(
                b,
                local,
                [],
                Some("test"),
                server_run.clone(),
                move |_, _| {
                    if which == 1 {
                        Err(peer_gone("test", "policy refused"))
                    } else if which == 2 {
                        Err(ErrorObject {
                            code: "IPC_TIMEOUT".into(),
                            params: Default::default(),
                            english_detail: "invalid check object".into(),
                        })
                    } else {
                        Ok(())
                    }
                },
                Default::default(),
            )
            .unwrap();
            let expected = if which == 3 {
                Some(suite::run_id())
            } else {
                Some(server_run)
            };
            let client = Connection::client(
                a,
                suite::hello("test", 10000),
                [],
                Some("guardian"),
                expected,
                Default::default(),
            )
            .unwrap();
            let client_reason = suite::ended(&client);
            let error = client_reason.error().unwrap();
            let expected_code = [
                "PROTOCOL_VERSION_MISMATCH",
                "IPC_PEER_GONE",
                "IPC_FRAME_MALFORMED",
                "IPC_FRAME_MALFORMED",
            ][which];
            assert_eq!(error.code, expected_code);
            if which != 3 {
                let server_reason = suite::ended(&server);
                assert_eq!(server_reason.error().unwrap(), error);
            }
            if which == 3 {
                assert!(error.english_detail.contains("differs from expected"));
            }
            client.close(Duration::ZERO);
            server.close(Duration::ZERO);
        }
    }
}
#[test]
fn first_message_refusals_and_oversized_body_recovery() {
    use utai_ipc::*;
    use utai_protocol::methods::*;
    let _guard = support::Watchdog::new(
        "first message refusal and oversize recovery",
        Duration::from_secs(30),
    );
    for pair in all_pairs() {
        for first in [
            b"Content-Length: bad\r\n\r\n".to_vec(),
            Frame::Json(
                br#"{"jsonrpc":"2.0","id":1,"method":"session.stats","params":{}}"#.to_vec(),
            )
            .encode(),
            Frame::Json(
                br#"{"jsonrpc":"2.0","id":1,"method":"session.hello","params":{}}"#.to_vec(),
            )
            .encode(),
        ] {
            let (mut raw, b) = pair();
            let server = Connection::server(
                b,
                suite::hello("guardian", 10000),
                [],
                None,
                suite::run_id(),
                |_, _| Ok(()),
                Default::default(),
            )
            .unwrap();
            raw.writer.write_all(&first, None).unwrap();
            let mut decoder = Decoder::new(10000, "guardian");
            let mut buffer = [0; 8192];
            let mut replies = Vec::new();
            while replies.is_empty() {
                let n = raw.reader.read(&mut buffer, None).unwrap();
                assert_ne!(n, 0);
                replies.extend(decoder.feed(&buffer[..n]));
            }
            let Frame::Json(body) = replies.remove(0).unwrap() else {
                panic!("JSON refusal")
            };
            let reply = envelope::decode(&body, None, "test").unwrap().envelope;
            let carried = match reply {
                Envelope::Error { error, .. } => {
                    assert!(
                        [
                            utai_protocol::constants::INVALID_REQUEST,
                            utai_protocol::constants::INVALID_PARAMS
                        ]
                        .contains(&error.code)
                    );
                    error.data
                }
                message => {
                    envelope::typed_params::<SessionProtocolErrorMethod>(&message, "test")
                        .unwrap()
                        .error
                }
            };
            let reason = suite::ended(&server);
            assert_eq!(reason.error().unwrap(), &carried);
            assert_eq!(carried.code, "IPC_FRAME_MALFORMED");
            server.close(Duration::ZERO);
        }
        let (server, mut raw) = suite::raw_server(pair(), 1024, Default::default());
        let mut bytes = Frame::Json(vec![b'x'; 1100]).encode();
        bytes.extend(
            raw.endpoint
                .send_notification::<SessionHeartbeatMethod>(&suite::heartbeat(1, 0))
                .unwrap(),
        );
        raw.write(&bytes);
        assert!(
            matches!(server.next_event(None),Some(ConnectionEvent::Event(Event::ProtocolError(error))) if error.code=="IPC_MESSAGE_TOO_LARGE")
        );
        assert!(matches!(
            server.next_event(None),
            Some(ConnectionEvent::Event(Event::Message(_)))
        ));
        assert!(server.wait_ready(Some(std::time::Instant::now())).is_ok());
        raw.write(b"Content-Length: 4294967296\r\n\r\n");
        assert!(matches!(suite::ended(&server), EndReason::FatalFraming(_)));
        server.close(Duration::ZERO);
    }
}

#[test]
fn client_accepts_null_id_and_protocol_error_refusals() {
    use utai_ipc::*;
    use utai_protocol::{constants, methods::*, types::ProtocolError};
    let _guard = support::Watchdog::new("client refusal envelopes", Duration::from_secs(20));
    for pair in all_pairs() {
        for notification in [false, true] {
            let (a, mut raw) = pair();
            let client = Connection::client(
                a,
                suite::hello("test", 10000),
                [],
                Some("guardian"),
                None,
                Default::default(),
            )
            .unwrap();
            let error = peer_gone("originalPerspective", "policy refusal");
            let reply = if notification {
                envelope::notification::<SessionProtocolErrorMethod>(
                    &ProtocolError {
                        error: error.clone(),
                    },
                    "guardian",
                )
                .unwrap()
            } else {
                Envelope::Error {
                    id: None,
                    error: RpcError::protocol(constants::INVALID_REQUEST, error.clone()),
                }
            };
            let bytes = Frame::Json(envelope::encode(&reply, "guardian").unwrap()).encode();
            raw.writer.write_all(&bytes, None).unwrap();
            assert_eq!(suite::ended(&client).error().unwrap(), &error);
            client.close(Duration::ZERO);
        }
    }
}
#[test]
fn automatic_oversized_stats_response_becomes_internal_error() {
    use utai_ipc::*;
    let _guard = support::Watchdog::new("oversized automatic stats reply", Duration::from_secs(20));
    for pair in all_pairs() {
        let (server, mut raw) = suite::raw_server(pair(), 512, Default::default());
        let mut bytes = Vec::new();
        for i in 0..20 {
            bytes.extend(Frame::Json(serde_json::to_vec(&serde_json::json!({"jsonrpc":"2.0","method":format!("future.method{i}"),"params":{}})).unwrap()).encode());
        }
        raw.write(&bytes);
        raw.stats(1);
        loop {
            if let Event::Message(Envelope::Error { error, .. }) = raw.next() {
                assert_eq!(error.code, -32603);
                assert_eq!(error.data.code, "IPC_MESSAGE_TOO_LARGE");
                assert_eq!(error.data.params["limit_bytes"], 512);
                assert!(error.data.params["size_bytes"].as_u64().unwrap() > 512);
                break;
            }
        }
        assert!(server.wait_ready(Some(std::time::Instant::now())).is_ok());
        drop(raw);
        server.close(Duration::ZERO);
    }
}
#[cfg(windows)]
#[test]
fn separate_run_ids_keep_parallel_connections_isolated() {
    use utai_ipc::{pipe::*, *};
    use utai_protocol::methods::*;
    let _guard = support::Watchdog::new("parallel run id isolation", Duration::from_secs(30));
    let mut runs = Vec::new();
    for group in 0..2 {
        runs.push(std::thread::spawn(move || {
            let run = RunId::generate().unwrap();
            let name = PipeName::new(&run, PipeSuffix::Guardian);
            let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
            for seq in 0..4 {
                let io = connect(&name, "test", Some("guardian"), None).unwrap();
                let server = Connection::server(
                    listener.accept(None).unwrap().unwrap(),
                    suite::hello("guardian", 1024),
                    [],
                    None,
                    run.clone(),
                    |_, _| Ok(()),
                    Default::default(),
                )
                .unwrap();
                let client = Connection::client(
                    io,
                    suite::hello("test", 1024),
                    [],
                    Some("guardian"),
                    Some(run.clone()),
                    Default::default(),
                )
                .unwrap();
                suite::ready(&client);
                suite::ready(&server);
                client
                    .sender()
                    .send_notification::<SessionHeartbeatMethod>(
                        &suite::heartbeat(group * 100 + seq, 0),
                        SendWait::UntilEnd,
                    )
                    .unwrap();
                let Some(ConnectionEvent::Event(Event::Message(message))) = server.next_event(None)
                else {
                    panic!("run-local message")
                };
                assert_eq!(
                    envelope::typed_params::<SessionHeartbeatMethod>(&message, "guardian")
                        .unwrap()
                        .seq,
                    group * 100 + seq
                );
                client.close(Duration::from_secs(1));
                server.close(Duration::ZERO);
            }
            4
        }));
    }
    assert_eq!(
        runs.into_iter().map(|run| run.join().unwrap()).sum::<u32>(),
        8
    );
    println!("isolated runs=2, verified connections=8");
}

#[test]
fn refused_handshake_delivers_only_diagnostics_and_the_final_event() {
    use utai_ipc::*;
    use utai_protocol::{
        methods::*,
        types::{Empty, TaskCancel},
    };
    let _guard = support::Watchdog::new(
        "refused hello drops the peer's messages",
        Duration::from_secs(20),
    );
    for pair in all_pairs() {
        for (refusal, expected) in [
            ("major version", "PROTOCOL_VERSION_MISMATCH"),
            ("check function", "IPC_PEER_GONE"),
        ] {
            let (mut raw, server_io) = pair();
            let mut local = suite::hello("guardian", 10000);
            if refusal == "major version" {
                local.protocol.major = 1;
            }
            let server = Connection::server(
                server_io,
                local,
                [],
                Some("test"),
                suite::run_id(),
                move |_, _| {
                    if refusal == "check function" {
                        Err(peer_gone("test", "not our process"))
                    } else {
                        Ok(())
                    }
                },
                Default::default(),
            )
            .unwrap();
            let mut endpoint = Endpoint::new(10000, 0, "test", Some("guardian"));
            let mut bytes = endpoint
                .send_request::<SessionHelloMethod>(Id::Number(0), &suite::hello("test", 10000))
                .unwrap();
            // In the same write behind the hello: a request, an invalid notification, which
            // gives a diagnostic, an unknown notification and session.done.
            bytes.extend(
                endpoint
                    .send_request::<TaskCancelMethod>(
                        Id::Number(1),
                        &TaskCancel {
                            task_id: "one".into(),
                        },
                    )
                    .unwrap(),
            );
            bytes.extend(
                Frame::Json(
                    br#"{"jsonrpc":"2.0","method":"session.heartbeat","params":{"seq":"one"}}"#
                        .to_vec(),
                )
                .encode(),
            );
            bytes.extend(
                Frame::Json(br#"{"jsonrpc":"2.0","method":"future.notice","params":{}}"#.to_vec())
                    .encode(),
            );
            bytes.extend(
                endpoint
                    .send_notification::<SessionDoneMethod>(&Empty {})
                    .unwrap(),
            );
            raw.writer.write_all(&bytes, None).unwrap();
            let mut diagnostics = 0;
            loop {
                match server.next_event(None).unwrap() {
                    ConnectionEvent::Event(Event::ProtocolError(error)) => {
                        assert_eq!(error.code, "IPC_FRAME_MALFORMED");
                        diagnostics += 1;
                    }
                    ConnectionEvent::Ended(EndReason::Refused(error)) => {
                        assert_eq!(error.code, expected);
                        break;
                    }
                    other => panic!("{refusal}: the host got {other:?} from a refused peer"),
                }
            }
            assert_eq!(diagnostics, 1, "{refusal}");
            assert!(server.next_event(Some(std::time::Instant::now())).is_none());
            // The request, the unknown notification and session.done were dropped.
            assert_eq!(server.counters().discarded_events, 3, "{refusal}");
            server.close(Duration::ZERO);
        }
    }
}
