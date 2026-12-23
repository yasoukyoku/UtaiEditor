// SPDX-License-Identifier: MIT OR Apache-2.0
mod support;
use serde_json::{Value, json};
use std::{
    cell::Cell,
    io::{Read, Write},
    rc::Rc,
};
use utai_ipc::{Endpoint, envelope, *};
use utai_protocol::{
    clock::{self, ClockRecord},
    constants,
    methods::*,
    types::*,
};

fn hello(major: u16, minor: u16) -> Hello {
    Hello {
        protocol: ProtocolVersion { major, minor },
        role: Role("test".into()),
        instance: "one".into(),
        pid: 1,
        process_start_time: "133000000000000000".into(),
        build_id: "0.0.0".into(),
        capabilities: vec!["common".into()],
        max_message_bytes: constants::MAX_MESSAGE_BYTES as u32,
        qpc_frequency: 10000000,
    }
}

#[test]
fn json_rpc_protocol_failures_use_standard_codes() {
    let mut endpoint = Endpoint::new(10000, 0, "test", Some("test"));
    for (body, code) in [
        (b"{".to_vec(), constants::PARSE_ERROR),
        (b"42".to_vec(), constants::INVALID_REQUEST),
        (
            serde_json::to_vec(
                &json!({"jsonrpc":"2.0","id":9,"method":TASK_CANCEL,"params":{"taskId":null}}),
            )
            .unwrap(),
            constants::INVALID_PARAMS,
        ),
    ] {
        let events = endpoint.feed(&Frame::Json(body).encode());
        let reply = events
            .iter()
            .find_map(|event| match event {
                Event::Reply(e) => Some(e),
                _ => None,
            })
            .unwrap();
        let Envelope::Error { error, .. } = reply else {
            panic!("error response")
        };
        assert_eq!(error.code, code);
        assert_eq!(error.message, error.data.english_detail);
        let bytes = endpoint.send_reply(reply).unwrap();
        assert!(!bytes.is_empty());
    }
    let bad_notification =
        json!({"jsonrpc":"2.0","method":SESSION_HEARTBEAT,"params":{"seq":null}});
    let events =
        endpoint.feed(&Frame::Json(serde_json::to_vec(&bad_notification).unwrap()).encode());
    assert!(events.iter().all(|e| !matches!(e, Event::Reply(_))));
}
#[derive(Clone)]
struct FakeClock(Rc<Cell<u64>>);
impl Clock for FakeClock {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}
fn fake() -> FakeClock {
    FakeClock(Rc::new(Cell::new(0)))
}

#[test]
fn handshake_exchange_compatibility_and_timeout() {
    for (client_minor, server_minor) in [(0, 1), (1, 0)] {
        let mut client = Handshake::new(
            fake(),
            hello(0, client_minor),
            ["requiredFeature".into()],
            Some("test"),
        );
        let mut server = Handshake::new(
            fake(),
            hello(0, server_minor),
            ["requiredFeature".into()],
            Some("test"),
        );
        let request = client.request(Id::Number(1)).unwrap();
        let request = envelope::decode(&envelope::encode(&request, "test").unwrap(), None, "test")
            .unwrap()
            .envelope;
        let (answer, negotiated) = server
            .answer(&request, "0123456789abcdef0123456789abcdef".into())
            .unwrap();
        assert_eq!(
            negotiated.missing[0].code,
            constants::PROTOCOL_CAPABILITY_MISSING
        );
        let decoded = envelope::decode(
            &envelope::encode(&answer, "test").unwrap(),
            Some(SESSION_HELLO),
            "test",
        )
        .unwrap();
        let peer = envelope::typed_result::<SessionHelloMethod>(&decoded.envelope, "test").unwrap();
        let negotiated = client.receive_result(&peer).unwrap();
        assert_eq!(negotiated.minor, 0);
        assert!(negotiated.capabilities.contains("common"));
        assert_eq!(
            negotiated.missing[0].code,
            constants::PROTOCOL_CAPABILITY_MISSING
        );
        assert_eq!(client.state, HandshakeState::Ready);
        assert_eq!(server.state, HandshakeState::Ready);
    }
    let mut h = Handshake::new(fake(), hello(0, 1), [], Some("test"));
    assert_eq!(
        h.receive(&hello(1, 1)).unwrap_err().code,
        constants::PROTOCOL_VERSION_MISMATCH
    );
    assert_eq!(h.state, HandshakeState::Refused);
    let clock = fake();
    let mut h = Handshake::new(clock.clone(), hello(0, 1), [], Some("test"));
    clock.0.set(4999);
    h.poll().unwrap();
    clock.0.set(5000);
    assert_eq!(h.poll().unwrap_err().code, constants::IPC_TIMEOUT);
    assert_eq!(h.state, HandshakeState::TimedOut);
    assert!(h.receive(&hello(0, 1)).is_err());
}

#[test]
fn framing_positive_controls_and_all_chunk_boundaries() {
    let bytes = Frame::Json(b"{}".to_vec()).encode();
    for split in 0..=bytes.len() {
        let mut d = Decoder::new(20, "test");
        let mut frames = d.feed(&bytes[..split]);
        frames.extend(d.feed(&bytes[split..]));
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0], Ok(Frame::Json(b"{}".to_vec())));
        d.eof().unwrap();
    }
    let mut d = Decoder::new(4, "test");
    let mut oversized = Frame::Json(vec![b'x'; 20]).encode();
    oversized.extend_from_slice(&bytes);
    let mut results = Vec::new();
    for b in oversized {
        results.extend(d.feed(&[b]));
    }
    assert_eq!(
        results[0].as_ref().unwrap_err().code,
        constants::IPC_MESSAGE_TOO_LARGE
    );
    assert_eq!(results[1], Ok(Frame::Json(b"{}".to_vec())));
    d.eof().unwrap();
    assert_eq!(
        Decoder::new(100, "test").feed(b"Content-Length: nope\r\n\r\n")[0]
            .as_ref()
            .unwrap_err()
            .code,
        constants::IPC_FRAME_MALFORMED
    );
    let mut d = Decoder::new(100, "test");
    d.feed(b"Content-Length: 8\r\n\r\n{}");
    assert_eq!(d.eof().unwrap_err().code, constants::IPC_FRAME_MALFORMED);
    for header in [
        b"Content-Length: -1\r\n\r\n".as_slice(),
        b"Content-Length: 1\r\nContent-Length: 1\r\n\r\n",
        b"X: y\r\n\r\n",
    ] {
        assert!(Decoder::new(100, "test").feed(header)[0].is_err());
    }
}

#[test]
fn endpoint_announces_oversize_and_keeps_connection_usable() {
    let mut endpoint = Endpoint::new(512, 0, "test", Some("test"));
    let mut wire = Frame::Json(vec![b'x'; 600]).encode();
    wire.extend_from_slice(
        &Frame::Json(
            envelope::encode(
                &envelope::request::<SessionStatsMethod>(Id::Number(7), &Empty {}, "test").unwrap(),
                "test",
            )
            .unwrap(),
        )
        .encode(),
    );
    let events = endpoint.feed(&wire);
    assert!(events.iter().any(
        |event| matches!(event,Event::ProtocolError(e)if e.code==constants::IPC_MESSAGE_TOO_LARGE)
    ));
    let notice = events
        .iter()
        .find_map(|event| match event {
            Event::Reply(e @ Envelope::Notification { .. }) => Some(e),
            _ => None,
        })
        .unwrap();
    let params = envelope::typed_params::<SessionProtocolErrorMethod>(notice, "test").unwrap();
    assert_eq!(params.error.code, constants::IPC_MESSAGE_TOO_LARGE);
    endpoint.send_reply(notice).unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Reply(Envelope::Response { .. })))
    );
    endpoint.eof().unwrap();
    let clock = clock::vector_record().encode();
    let mut wire = format!(
        "Content-Length: 128\r\nContent-Type: {}\r\n\r\n",
        constants::JSON_CONTENT_TYPE
    )
    .into_bytes();
    wire.extend_from_slice(&clock);
    assert!(Decoder::new(512, "test").feed(&wire)[0].is_err());
}

#[test]
fn envelopes_unknown_messages_fields_errors_and_stats() {
    let mut endpoint = Endpoint::new(10000, 7, "test", Some("test"));
    let unknown = json!({"jsonrpc":"2.0","id":1,"method":"future.request","params":{}});
    let frame = Frame::Json(serde_json::to_vec(&unknown).unwrap()).encode();
    let events = endpoint.feed(&frame);
    let Event::Reply(reply) = &events[0] else {
        panic!("expected reply")
    };
    let Envelope::Error { error, .. } = reply else {
        panic!("expected error")
    };
    assert_eq!(error.code, -32601);
    assert!(!error.data.english_detail.is_empty());
    let wire = endpoint.send_reply(reply).unwrap();
    assert!(!wire.is_empty());
    let unknown = json!({"jsonrpc":"2.0","method":"future.notification","params":{}});
    let wire = Frame::Json(serde_json::to_vec(&unknown).unwrap()).encode();
    assert!(matches!(
        &endpoint.feed(&wire)[0],
        Event::UnknownNotification { first: true, .. }
    ));
    assert!(matches!(
        &endpoint.feed(&wire)[0],
        Event::UnknownNotification { first: false, .. }
    ));
    let unknown_fields = json!({"jsonrpc":"2.0","method":SESSION_HEARTBEAT,"params":{"seq":1,"sentQpc":2,"busy":null,"added":true},"added":true});
    let wire = Frame::Json(serde_json::to_vec(&unknown_fields).unwrap()).encode();
    assert!(matches!(endpoint.feed(&wire)[0], Event::Message(_)));
    assert_eq!(endpoint.unknown_fields, 2);
    let body = Frame::Json(
        envelope::encode(
            &envelope::request::<SessionStatsMethod>(Id::Number(3), &Empty {}, "test").unwrap(),
            "test",
        )
        .unwrap(),
    )
    .encode();
    let events = endpoint.feed(&body);
    let Event::Reply(reply) = &events[0] else {
        panic!("stats reply")
    };
    let stats = envelope::typed_result::<SessionStatsMethod>(reply, "test").unwrap();
    assert_eq!(stats.since_qpc, 7);
    assert_eq!(stats.by_method[SESSION_HEARTBEAT].msgs_in, 1);
    assert!(stats.by_method[SESSION_HEARTBEAT].bytes_in > 0);
    assert_eq!(stats.by_method["future.request"].msgs_out, 1);
    endpoint.send_reply(reply).unwrap();
    assert_eq!(endpoint.stats.result().by_method[SESSION_STATS].msgs_out, 1);
    let data = timeout("test", 10, "operation timed out");
    for error in [
        RpcError::application(data.clone()),
        RpcError::protocol(constants::INTERNAL_ERROR, data),
    ] {
        let env = Envelope::Error {
            id: Some(Id::Number(4)),
            error,
        };
        assert_eq!(
            envelope::decode(&envelope::encode(&env, "test").unwrap(), None, "test")
                .unwrap()
                .envelope,
            env
        );
    }
}

#[test]
fn independent_duplex_connections_parallel() {
    let _watchdog = support::Watchdog::new(
        "independent duplex connections",
        std::time::Duration::from_secs(30),
    );
    let handles: Vec<_> = (1..=2)
        .map(|number| {
            std::thread::spawn(move || {
                let (mut client_io, mut server_io) = MemoryTransport::pair();
                let server = std::thread::spawn(move || {
                    let mut endpoint = Endpoint::new(10000, 0, "test", Some("test"));
                    let mut buf = [0; 9];
                    loop {
                        let n = server_io.read(&mut buf).unwrap();
                        assert_ne!(n, 0);
                        for event in endpoint.feed(&buf[..n]) {
                            if let Event::Message(Envelope::Request { id, method, params }) = event
                            {
                                assert_eq!(method, TASK_CANCEL);
                                assert_eq!(params["taskId"], number.to_string());
                                let reply = endpoint
                                    .send_response::<TaskCancelMethod>(
                                        id,
                                        &TaskCancelResult { accepted: true },
                                    )
                                    .unwrap();
                                server_io.write_all(&reply).unwrap();
                                server_io.close_write();
                                return;
                            }
                        }
                    }
                });
                let mut client = Endpoint::new(10000, 0, "test", Some("test"));
                let bytes = client
                    .send_request::<TaskCancelMethod>(
                        Id::Number(number),
                        &TaskCancel {
                            task_id: number.to_string(),
                        },
                    )
                    .unwrap();
                for chunk in bytes.chunks(3) {
                    client_io.write_all(chunk).unwrap();
                }
                client_io.close_write();
                let mut bytes = Vec::new();
                client_io.read_to_end(&mut bytes).unwrap();
                assert!(matches!(
                    &client.feed(&bytes)[0],
                    Event::Message(Envelope::Response { .. })
                ));
                assert_eq!(client.stats.result().by_method[TASK_CANCEL].msgs_out, 1);
                assert_eq!(client.stats.result().by_method[TASK_CANCEL].msgs_in, 1);
                server.join().unwrap();
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}

fn vectors() -> Vec<(&'static str, Vec<u8>, Value)> {
    let good = clock::vector_record().encode();
    let mut sequence = good;
    sequence[124] ^= 1;
    let mut crc = good;
    crc[24] ^= 1;
    let mut magic = good;
    magic[0] ^= 1;
    let mut out = Vec::new();
    for (name, bytes, result) in [
        ("clock-good", good, "ok"),
        ("clock-sequence", sequence, "Sequence"),
        ("clock-crc", crc, "Crc"),
        ("clock-magic", magic, "Magic"),
    ] {
        out.push((
            name,
            bytes.to_vec(),
            json!({"kind":"clock","result":result}),
        ));
    }
    // The least number, one that fills most fields, and one at which the 32-bit fields wrap around.
    let numbers = [1, 123456789, u32::MAX];
    out.push((
        "pattern",
        numbers
            .iter()
            .flat_map(|&k| clock_pattern::record(k).encode())
            .collect(),
        json!({"kind":"pattern","numbers":numbers}),
    ));
    let normal = Frame::Json(b"{}".to_vec()).encode();
    let mut oversized = Frame::Json(vec![b'x'; 129]).encode();
    oversized.extend_from_slice(&normal);
    let mut wrong = Frame::Json(good.to_vec()).encode();
    let mut short = format!(
        "Content-Length: 127\r\nContent-Type: {}\r\n\r\n",
        constants::CLOCK_CONTENT_TYPE
    )
    .into_bytes();
    short.extend_from_slice(&good[..127]);
    let mut long = format!(
        "Content-Length: 129\r\nContent-Type: {}\r\n\r\n",
        constants::CLOCK_CONTENT_TYPE
    )
    .into_bytes();
    long.extend_from_slice(&good);
    long.push(0);
    for (name, bytes, results, max) in [
        ("frame-normal", normal, vec!["json"], 128),
        (
            "frame-malformed",
            b"Content-Length: no\r\n\r\n".to_vec(),
            vec![constants::IPC_FRAME_MALFORMED],
            128,
        ),
        (
            "frame-oversized",
            oversized,
            vec![constants::IPC_MESSAGE_TOO_LARGE, "json"],
            128,
        ),
        (
            "frame-truncated",
            b"Content-Length: 4\r\n\r\n{}".to_vec(),
            vec![constants::IPC_FRAME_MALFORMED],
            128,
        ),
        (
            "binary-normal",
            Frame::Clock(good).encode(),
            vec!["clock"],
            1024,
        ),
        (
            "binary-content-type",
            std::mem::take(&mut wrong),
            vec![constants::IPC_FRAME_MALFORMED],
            1024,
        ),
        (
            "binary-short",
            short,
            vec![constants::IPC_FRAME_MALFORMED],
            1024,
        ),
        (
            "binary-long",
            long,
            vec![constants::IPC_FRAME_MALFORMED],
            1024,
        ),
    ] {
        out.push((
            name,
            bytes,
            json!({"kind":"frame","maxBytes":max,"results":results}),
        ));
    }
    for (_, _, e) in &mut out {
        e["spdx"] = json!("MIT OR Apache-2.0");
        e["writer"] = json!("crates/utai-ipc/tests/conformance.rs");
    }
    out
}
#[test]
fn checked_in_vectors_match_writer_and_all_decoders() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/vectors");
    let generated = vectors();
    if std::env::var_os("UTAI_WRITE_VECTORS").is_some() {
        std::fs::create_dir_all(&root).unwrap();
        for (name, b, e) in &generated {
            std::fs::write(root.join(format!("{name}.bin")), b).unwrap();
            std::fs::write(
                root.join(format!("{name}.json")),
                serde_json::to_string_pretty(e).unwrap() + "\n",
            )
            .unwrap();
        }
    }
    let bins: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "bin"))
        .collect();
    assert_eq!(bins.len(), generated.len());
    for (name, expected_bytes, expected) in generated {
        let bytes = std::fs::read(root.join(format!("{name}.bin"))).unwrap();
        let expected_json = serde_json::to_string_pretty(&expected).unwrap() + "\n";
        assert_eq!(bytes, expected_bytes, "{name}: vector drift");
        assert_eq!(
            std::fs::read_to_string(root.join(format!("{name}.json"))).unwrap(),
            expected_json,
            "{name}: expectation drift"
        );
        if expected["kind"] == "clock" {
            let record: [u8; 128] = bytes.try_into().unwrap();
            let result = ClockRecord::decode(&record)
                .map(|_| "ok".to_string())
                .unwrap_or_else(|e| format!("{e:?}"));
            assert_eq!(result, expected["result"], "{name}");
        } else if expected["kind"] == "pattern" {
            let numbers = expected["numbers"].as_array().unwrap();
            assert_eq!(bytes.len(), 128 * numbers.len(), "{name}");
            for (record, k) in bytes.as_chunks().0.iter().zip(numbers) {
                let k = k.as_u64().unwrap() as u32;
                assert_eq!(
                    ClockRecord::decode(record),
                    Ok(clock_pattern::record(k)),
                    "{name} {k}"
                );
            }
        } else {
            for width in [1, 7, 1024] {
                let mut d = Decoder::new(expected["maxBytes"].as_u64().unwrap() as usize, "test");
                let mut results = Vec::new();
                for chunk in bytes.chunks(width) {
                    for result in d.feed(chunk) {
                        results.push(match result {
                            Ok(Frame::Json(_)) => "json".to_string(),
                            Ok(Frame::Clock(_)) => "clock".to_string(),
                            Err(e) => e.error.code,
                        });
                    }
                }
                if let Err(e) = d.eof() {
                    results.push(e.code);
                }
                assert_eq!(json!(results), expected["results"], "{name}");
            }
        }
    }
}
