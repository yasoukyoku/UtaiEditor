// SPDX-License-Identifier: MIT OR Apache-2.0
use serde_json::{Value, json};
mod support;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};
use utai_ipc::{Endpoint, *};
use utai_protocol::{constants, methods::*, types::*};

#[derive(Clone)]
struct TestClock(Rc<Cell<u64>>);
impl Clock for TestClock {
    fn now_ms(&self) -> u64 {
        self.0.get()
    }
}
fn hello(role: &str, major: u16) -> Hello {
    Hello {
        protocol: ProtocolVersion { major, minor: 1 },
        role: Role(role.into()),
        instance: "test".into(),
        pid: 1,
        process_start_time: "1".into(),
        build_id: "test".into(),
        capabilities: vec![],
        max_message_bytes: 10000,
        qpc_frequency: 10000000,
    }
}
fn frame(value: Value) -> Vec<u8> {
    Frame::Json(serde_json::to_vec(&value).unwrap()).encode()
}
fn protocol_error(events: Vec<Event>) -> ErrorObject {
    events
        .into_iter()
        .find_map(|event| {
            if let Event::ProtocolError(error) = event {
                Some(error)
            } else {
                None
            }
        })
        .expect("protocol diagnostic")
}

#[test]
fn every_protocol_error_has_exact_declared_parameters() {
    let _watchdog = support::Watchdog::new(
        "all protocol error parameters",
        std::time::Duration::from_secs(20),
    );
    let mut errors = Vec::new();
    let mut handshake = Handshake::new(
        TestClock(Rc::new(Cell::new(0))),
        hello("core", 0),
        [],
        Some("audio"),
    );
    errors.push(handshake.receive(&hello("futureRole", 1)).unwrap_err());
    let mut handshake = Handshake::new(
        TestClock(Rc::new(Cell::new(0))),
        hello("core", 0),
        ["required".into()],
        Some("audio"),
    );
    errors.extend(handshake.receive(&hello("audio", 0)).unwrap().missing);
    let time = TestClock(Rc::new(Cell::new(0)));
    let mut handshake = Handshake::new(time.clone(), hello("core", 0), [], Some("audio"));
    time.0.set(constants::HANDSHAKE_TIMEOUT_MS);
    errors.push(handshake.poll().unwrap_err());
    let mut endpoint = Endpoint::new(16, 0, "core", Some("audio"));
    errors.push(
        endpoint
            .send_request::<SessionStatsMethod>(Id::Number(1), &Empty {})
            .unwrap_err(),
    );
    let mut endpoint = Endpoint::new(10000, 0, "core", Some("audio"));
    errors.push(protocol_error(
        endpoint.feed(b"Content-Length: bad\r\n\r\n"),
    ));
    let mut endpoint = Endpoint::new(10000, 0, "core", Some("audio"));
    let replies = endpoint.feed(&frame(
        json!({"jsonrpc":"2.0","id":1,"method":"future.method","params":{}}),
    ));
    let Event::Reply(Envelope::Error { error, .. }) = &replies[0] else {
        panic!("method error")
    };
    assert_eq!(error.code, constants::METHOD_NOT_FOUND);
    assert_eq!(error.data.params["component"], "core");
    assert_eq!(error.data.params["method"], "future.method");
    errors.push(error.data.clone());
    let (peer, transport) = MemoryTransport::pair();
    #[cfg(windows)]
    let run = RunId::generate().unwrap();
    #[cfg(not(windows))]
    let run = RunId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let connection = Connection::server(
        transport,
        hello("core", 0),
        [],
        Some("audio"),
        run,
        |_, _| Ok(()),
        Default::default(),
    )
    .unwrap();
    drop(peer);
    let ConnectionEvent::Ended(reason) = connection.next_event(None).unwrap() else {
        panic!("peer closed")
    };
    errors.push(reason.error().unwrap().clone());
    connection.close(std::time::Duration::ZERO);
    #[cfg(windows)]
    {
        use utai_ipc::pipe::*;
        let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Audio);
        errors.push(connect(&name, "core", Some("audio"), None).err().unwrap());
    }
    #[cfg(not(windows))]
    errors.push(connection_failed("audio", 5, "open failed"));
    let mut seen = BTreeSet::new();
    for error in &errors {
        let declared: BTreeSet<_> = constants::error_parameters(&error.code)
            .unwrap()
            .iter()
            .copied()
            .collect();
        let actual: BTreeSet<_> = error.params.keys().map(String::as_str).collect();
        assert_eq!(actual, declared, "{}", error.code);
        for (name, value) in &error.params {
            if ["os_error", "timeout_ms", "size_bytes", "limit_bytes"].contains(&name.as_str()) {
                assert!(value.is_number());
            }
            if name == "component" {
                assert!(value.is_string());
            }
        }
        seen.insert(error.code.as_str());
    }
    assert_eq!(
        seen,
        constants::ERROR_PARAMETERS
            .iter()
            .map(|entry| entry.0)
            .collect()
    );
    println!("protocol codes provoked and checked: {}", seen.len());
}

#[test]
fn error_validation_preserves_answerability_and_peer_objects() {
    let mut endpoint = Endpoint::new(10000, 0, "core", Some("audio"));
    let request =
        frame(json!({"jsonrpc":"2.0","id":1,"method":"task.cancel","params":{"taskId":"one"}}));
    endpoint.feed(&request);
    for &(code, declared) in constants::ERROR_PARAMETERS {
        for missing in declared {
            let error = ErrorObject {
                code: code.into(),
                params: declared
                    .iter()
                    .filter(|name| *name != missing)
                    .map(|name| (name.to_string(), json!(1)))
                    .collect(),
                english_detail: "test refusal".into(),
            };
            let failure = endpoint
                .send_error(Id::Number(1), RpcError::application(error))
                .unwrap_err();
            assert_eq!(failure.code, constants::IPC_FRAME_MALFORMED);
            assert_eq!(
                failure.params,
                BTreeMap::from([("component".into(), json!("core"))])
            );
        }
    }
    let mut error = peer_gone("unchanged", "test detail");
    error.params.insert("extra".into(), json!({"any":true}));
    let sent = endpoint
        .send_error(Id::Number(1), RpcError::application(error.clone()))
        .unwrap();
    let mut receiver = Endpoint::new(10000, 0, "audio", Some("core"));
    receiver
        .send_request::<TaskCancelMethod>(
            Id::Number(1),
            &TaskCancel {
                task_id: "one".into(),
            },
        )
        .unwrap();
    let Event::Message(Envelope::Error {
        error: received, ..
    }) = &receiver.feed(&sent)[0]
    else {
        panic!("received error")
    };
    assert_eq!(received.data, error);
    endpoint.feed(&request);
    let custom = ErrorObject {
        code: "CUSTOM_ERROR".into(),
        params: BTreeMap::new(),
        english_detail: "custom detail".into(),
    };
    endpoint
        .send_error(Id::Number(1), RpcError::application(custom))
        .unwrap();
    // Embedded error objects are payload data and do not undergo the send_error check.
    let embedded = ErrorObject {
        code: constants::IPC_TIMEOUT.into(),
        params: BTreeMap::new(),
        english_detail: "peer perspective".into(),
    };
    let sent = endpoint
        .send_notification::<SessionProtocolErrorMethod>(&ProtocolError {
            error: embedded.clone(),
        })
        .unwrap();
    let Event::Message(message) = &receiver.feed(&sent)[0] else {
        panic!("payload notification")
    };
    let received = envelope::typed_params::<SessionProtocolErrorMethod>(message, "audio").unwrap();
    assert_eq!(received.error, embedded);
}

#[test]
fn hello_adopts_open_role_before_later_frames_in_any_chunking() {
    let request = envelope::request::<SessionHelloMethod>(
        Id::Number(1),
        &hello("futurePeer", 1),
        "futurePeer",
    )
    .unwrap();
    let mut bytes = Frame::Json(envelope::encode(&request, "futurePeer").unwrap()).encode();
    bytes.extend_from_slice(&Frame::Json(b"{".to_vec()).encode());
    bytes.extend_from_slice(b"Content-Length: invalid\r\n\r\n");
    for split in 0..=bytes.len() {
        let mut endpoint = Endpoint::new(10000, 0, "guardian", None);
        let mut events = endpoint.feed(&bytes[..split]);
        events.extend(endpoint.feed(&bytes[split..]));
        let errors: Vec<_> = events
            .iter()
            .filter_map(|event| {
                if let Event::ProtocolError(error) = event {
                    Some(error)
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(errors.len(), 2);
        assert!(
            errors
                .iter()
                .all(|error| error.params["component"] == "futurePeer")
        );
        assert_eq!(endpoint.peer_role(), "futurePeer");
    }
    // Hello results adopt the server's role too, before the next frame in that chunk.
    let mut result = serde_json::to_value(hello("futureServer", 0)).unwrap();
    result["runId"] = json!("0123456789abcdef0123456789abcdef");
    let mut bytes = frame(json!({"jsonrpc":"2.0","id":1,"result":result}));
    bytes.extend_from_slice(&Frame::Json(b"{".to_vec()).encode());
    for width in [1, bytes.len()] {
        let mut endpoint = Endpoint::new(10000, 0, "shell", Some("guardian"));
        endpoint
            .send_request::<SessionHelloMethod>(Id::Number(1), &hello("shell", 0))
            .unwrap();
        let events: Vec<_> = bytes
            .chunks(width)
            .flat_map(|bytes| endpoint.feed(bytes))
            .collect();
        assert_eq!(protocol_error(events).params["component"], "futureServer");
    }
    // Invalid hellos do not supply a role, and local mistakes name the local process.
    for expected in [None, Some("audio")] {
        let mut endpoint = Endpoint::new(10000, 0, "core", expected);
        assert_eq!(
            protocol_error(endpoint.feed(&Frame::Json(b"{".to_vec()).encode())).params["component"],
            expected.unwrap_or("unknown")
        );
        let error = endpoint
            .send_response::<TaskCancelMethod>(Id::Number(99), &TaskCancelResult { accepted: true })
            .unwrap_err();
        assert_eq!(error.params["component"], "core");
    }
}

#[test]
fn check_order_and_deadline_after_check() {
    use std::cell::Cell;
    let time = TestClock(Rc::new(Cell::new(0)));
    let mut handshake = Handshake::new(time.clone(), hello("guardian", 0), [], Some("test"));
    let request =
        envelope::request::<SessionHelloMethod>(Id::Number(1), &hello("test", 0), "test").unwrap();
    let checked = Cell::new(false);
    let error = handshake
        .answer_checked(&request, "0123456789abcdef0123456789abcdef".into(), |_| {
            checked.set(true);
            time.0.set(5000);
            Ok(())
        })
        .unwrap_err();
    assert!(checked.get());
    assert_eq!(error.code, constants::IPC_TIMEOUT);
    assert_eq!(error.params["component"], "test");
    assert_eq!(handshake.state, HandshakeState::TimedOut);
    let mut handshake = Handshake::new(
        TestClock(Rc::new(Cell::new(0))),
        hello("guardian", 0),
        [],
        None,
    );
    let request =
        envelope::request::<SessionHelloMethod>(Id::Number(1), &hello("openRole", 1), "test")
            .unwrap();
    let error = handshake
        .answer_checked(&request, "0123456789abcdef0123456789abcdef".into(), |_| {
            panic!("major mismatch must precede policy check")
        })
        .unwrap_err();
    assert_eq!(error.code, constants::PROTOCOL_VERSION_MISMATCH);
    assert_eq!(error.params["component"], "openRole");
}

#[test]
fn deadline_overrides_a_check_refusal_and_custom_methods_are_local_errors() {
    let time = TestClock(Rc::new(Cell::new(0)));
    let mut handshake = Handshake::new(time.clone(), hello("guardian", 0), [], Some("audio"));
    let request =
        envelope::request::<SessionHelloMethod>(Id::Number(1), &hello("audio", 0), "audio")
            .unwrap();
    let error = handshake
        .answer_checked(&request, "0123456789abcdef0123456789abcdef".into(), |_| {
            time.0.set(5000);
            Err(peer_gone("audio", "policy refusal"))
        })
        .unwrap_err();
    assert_eq!(error.code, constants::IPC_TIMEOUT);
    assert_eq!(handshake.state, HandshakeState::TimedOut);
    struct ForeignMethod;
    impl Method for ForeignMethod {
        type Params = Empty;
        type Result = Empty;
        const NAME: &'static str = "future.method";
        const NOTIFICATION: bool = false;
    }
    let mut endpoint = Endpoint::new(10000, 0, "core", Some("audio"));
    let error = endpoint
        .send_request::<ForeignMethod>(Id::Number(2), &Empty {})
        .unwrap_err();
    assert_eq!(error.code, constants::IPC_FRAME_MALFORMED);
    assert_eq!(error.params["component"], "core");
    assert!(endpoint.stats.result().by_method.is_empty());
}
