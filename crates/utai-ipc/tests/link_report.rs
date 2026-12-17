// SPDX-License-Identifier: MIT OR Apache-2.0
use serde_json::json;
use utai_ipc::{Endpoint, Frame, Id};
use utai_protocol::{clock::RECORD_BYTES, methods::*, types::*};
#[allow(
    dead_code,
    reason = "The common suite is shared by separate test binaries"
)]
#[path = "support/runner.rs"]
mod suite;

#[test]
fn a_closed_connection_exposes_uncounted_bodies_and_final_counters() {
    use std::time::Duration;
    use utai_ipc::{ConnectionEvent, Envelope, Event, MemoryTransport, SendWait, Transport};
    let (a, b) = MemoryTransport::pair();
    let (connection, mut raw) =
        suite::raw_server((a.into_parts(), b.into_parts()), 1024, Default::default());
    let clock = utai_ipc::clock_pattern::record(42).encode();
    let invalid = serde_json::to_vec(
        &json!({"jsonrpc":"2.0","method":"session.heartbeat","params":{"seq":-1,"sentQpc":0}}),
    )
    .unwrap();
    raw.write(&Frame::Clock(clock).encode());
    raw.write(&Frame::Json(invalid.clone()).encode());
    raw.stats(9);
    assert!(matches!(
        raw.next(),
        Event::Message(Envelope::Response { .. })
    ));
    assert!(!connection.is_closed());
    connection.close(Duration::ZERO);
    assert!(connection.is_closed());
    assert!(
        connection
            .wait_ready(Some(std::time::Instant::now()))
            .is_ok()
    );
    let report = connection.link_report();
    let counters = connection.counters();
    assert_eq!(report["uncountedFrames"], 2);
    assert_eq!(
        report["uncountedBytes"],
        (RECORD_BYTES + invalid.len()) as u64
    );
    assert_eq!(
        report["stats"],
        serde_json::to_value(connection.stats()).unwrap()
    );
    assert_eq!(report["unsentFrames"], counters.unsent_frames);
    assert_eq!(report["inboundWaits"], counters.inbound_waits);
    assert_eq!(report["discardedEvents"], counters.discarded_events);
    assert_eq!(report["panickedThreads"], counters.panicked_threads);
    assert_eq!(report.as_object().unwrap().len(), 7);
    assert!(
        connection
            .sender()
            .send_notification::<SessionHeartbeatMethod>(
                &Heartbeat {
                    seq: 1,
                    sent_qpc: 0,
                    busy: None
                },
                SendWait::NoWait
            )
            .is_err()
    );
    assert_eq!(connection.link_report(), report);
    // Closing needs no pump: queued diagnostics may still be consumed afterwards.
    let until = std::time::Instant::now() + Duration::from_secs(1);
    while !matches!(
        connection.next_event(Some(until)),
        Some(ConnectionEvent::Ended(_))
    ) {
        assert!(
            std::time::Instant::now() < until,
            "closed connection final event deadline"
        );
    }
}

#[test]
fn every_frame_without_an_incoming_stats_row_is_counted() {
    let mut endpoint = Endpoint::new(1024, 0, "test", None);
    endpoint
        .send_request::<TaskCancelMethod>(
            Id::Number(1),
            &TaskCancel {
                task_id: "task".into(),
            },
        )
        .unwrap();
    let bodies = [
        json!({"jsonrpc":"2.0","method":"session.heartbeat","params":{"seq":-1,"sentQpc":0}}),
        json!({"jsonrpc":"2.0","id":1,"result":{"accepted":"invalid"}}),
        json!({"jsonrpc":"2.0","id":2,"result":{}}),
        json!({"jsonrpc":"2.0","id":3,"error":{"code":-32603,"message":"The peer ended.","data":{"code":"IPC_PEER_GONE","params":{"component":"test"},"englishDetail":"The peer ended."}}}),
    ];
    let mut expected = 0;
    for (index, body) in bodies.into_iter().enumerate() {
        let body = serde_json::to_vec(&body).unwrap();
        expected += body.len() as u64;
        let events = endpoint.feed(&Frame::Json(body).encode());
        if index == 3 {
            assert!(events.iter().any(|event| matches!(event,
                utai_ipc::Event::ProtocolError(error) if error.english_detail == "unsolicited error response")));
        }
    }
    let clock = utai_ipc::clock_pattern::record(42).encode();
    endpoint.feed(&Frame::Clock(clock).encode());
    expected += RECORD_BYTES as u64;
    // A malformed clock body is also yielded as a framing diagnostic with its body size.
    endpoint.feed(b"Content-Length: 3\r\nContent-Type: application/octet-stream\r\n\r\nabc");
    expected += 3;
    endpoint.feed(&Frame::Json(vec![b' '; 1025]).encode());
    expected += 1025;
    let valid = serde_json::to_vec(
        &json!({"jsonrpc":"2.0","id":4,"method":"task.cancel","params":{"taskId":"task"}}),
    )
    .unwrap();
    endpoint.feed(&Frame::Json(valid.clone()).encode());
    let invalid = serde_json::to_vec(
        &json!({"jsonrpc":"2.0","method":"session.heartbeat","params":{"seq":-1,"sentQpc":0}}),
    )
    .unwrap();
    let second = serde_json::to_vec(
        &json!({"jsonrpc":"2.0","id":5,"method":"task.cancel","params":{"taskId":"task"}}),
    )
    .unwrap();
    let mixed = [
        Frame::Json(second.clone()).encode(),
        Frame::Clock(clock).encode(),
        Frame::Json(invalid.clone()).encode(),
        Frame::Json(
            serde_json::to_vec(
                &json!({"jsonrpc":"2.0","id":6,"method":"task.cancel","params":{"taskId":"task"}}),
            )
            .unwrap(),
        )
        .encode(),
    ]
    .concat();
    endpoint.feed(&mixed);
    expected += (RECORD_BYTES + invalid.len()) as u64;
    endpoint.feed(b"Broken header\r\n\r\n");
    assert_eq!(endpoint.uncounted_frames, 10);
    assert_eq!(endpoint.uncounted_bytes, expected);
    let stats = endpoint.stats.result();
    assert_eq!(stats.by_method["task.cancel"].msgs_in, 3);
    assert_eq!(
        stats.by_method["task.cancel"].bytes_in,
        (valid.len() + 2 * second.len()) as u64
    );
}

#[test]
fn unfinished_frames_are_counted_once_when_the_reader_ends() {
    let valid = Frame::Json(
        serde_json::to_vec(
            &json!({"jsonrpc":"2.0","id":1,"method":"task.cancel","params":{"taskId":"task"}}),
        )
        .unwrap(),
    )
    .encode();
    for (name, wire, frames, bytes, truncated) in [
        (
            "half body",
            b"Content-Length: 10\r\n\r\nabcde".to_vec(),
            1,
            5,
            true,
        ),
        ("half header", b"Content-Leng".to_vec(), 1, 0, true),
        ("clean end", valid, 0, 0, false),
        ("empty stream", vec![], 0, 0, false),
        (
            "oversized cut off",
            b"Content-Length: 1025\r\n\r\nabcde".to_vec(),
            1,
            1025,
            true,
        ),
        (
            "fatal header",
            b"Broken header\r\n\r\nabcde".to_vec(),
            1,
            0,
            false,
        ),
    ] {
        for eof in [false, true] {
            let mut endpoint = Endpoint::new(1024, 0, "test", None);
            endpoint.feed(&wire);
            if eof {
                assert_eq!(endpoint.eof().is_err(), truncated, "{name}");
            }
            endpoint.finish_reader();
            assert_eq!(
                (endpoint.uncounted_frames, endpoint.uncounted_bytes),
                (frames, bytes),
                "{name}, eof {eof}"
            );
            endpoint.finish_reader();
            endpoint.eof().unwrap();
            endpoint.finish_reader();
            assert_eq!(
                (endpoint.uncounted_frames, endpoint.uncounted_bytes),
                (frames, bytes),
                "{name}: finalization is idempotent"
            );
        }
    }
}

#[test]
fn a_partial_body_is_counted_before_peer_and_local_close_return() {
    use std::{
        io,
        sync::mpsc,
        time::{Duration, Instant},
    };
    use utai_ipc::{MemoryTransport, Transport, transport::DeadlineRead};

    // A notification at the next read proves that the previous chunk was fed to the endpoint.
    struct ObservedRead {
        inner: Box<dyn DeadlineRead>,
        consumed: usize,
        observed: mpsc::Sender<usize>,
    }
    impl DeadlineRead for ObservedRead {
        fn read(&mut self, out: &mut [u8], deadline: Option<Instant>) -> io::Result<usize> {
            let _ = self.observed.send(self.consumed);
            let count = self.inner.read(out, deadline)?;
            self.consumed += count;
            Ok(count)
        }
    }
    for local in [false, true] {
        let (a, b) = MemoryTransport::pair();
        let mut parts = b.into_parts();
        let (send, receive) = mpsc::channel();
        parts.reader = Box::new(ObservedRead {
            inner: parts.reader,
            consumed: 0,
            observed: send,
        });
        let (connection, mut raw) =
            suite::raw_server((a.into_parts(), parts), 1024, Default::default());
        let until = Instant::now() + Duration::from_secs(5);
        let baseline = loop {
            let bytes = receive
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .expect("reader processed hello deadline");
            if bytes > 0 {
                break bytes;
            }
        };
        let partial = b"Content-Length: 10\r\n\r\nabcde";
        raw.write(partial);
        loop {
            let bytes = receive
                .recv_timeout(until.saturating_duration_since(Instant::now()))
                .expect("reader processed partial body deadline");
            if bytes == baseline + partial.len() {
                break;
            }
        }
        assert!(!connection.is_closed());
        if !local {
            drop(raw);
            assert!(matches!(
                connection.next_event(Some(until)),
                Some(utai_ipc::ConnectionEvent::Ended(
                    utai_ipc::EndReason::TruncatedFrame(_)
                ))
            ));
        }
        connection.close(Duration::ZERO);
        assert!(connection.is_closed());
        let report = connection.link_report();
        assert_eq!(report["uncountedFrames"], 1, "local close: {local}");
        assert_eq!(report["uncountedBytes"], 5, "local close: {local}");
        connection.close(Duration::ZERO);
        assert_eq!(connection.link_report(), report);
    }
}

#[test]
fn a_partial_body_is_counted_when_the_reader_panics() {
    use std::{
        io,
        time::{Duration, Instant},
    };
    use utai_ipc::{
        ConnectionEvent, EndReason, MemoryTransport, Transport, transport::DeadlineRead,
    };

    struct PanicAfterPartial {
        inner: Box<dyn DeadlineRead>,
        partial: bool,
    }
    impl DeadlineRead for PanicAfterPartial {
        fn read(&mut self, out: &mut [u8], deadline: Option<Instant>) -> io::Result<usize> {
            assert!(!self.partial, "broken on purpose");
            let count = self.inner.read(out, deadline)?;
            self.partial = out[..count].ends_with(b"abcde");
            Ok(count)
        }
    }
    let (a, b) = MemoryTransport::pair();
    let mut parts = b.into_parts();
    parts.reader = Box::new(PanicAfterPartial {
        inner: parts.reader,
        partial: false,
    });
    let (connection, mut raw) =
        suite::raw_server((a.into_parts(), parts), 1024, Default::default());
    raw.write(b"Content-Length: 10\r\n\r\nabcde");
    assert!(matches!(
        connection.next_event(Some(Instant::now() + Duration::from_secs(5))),
        Some(ConnectionEvent::Ended(EndReason::Io(_)))
    ));
    for when in ["at the final event", "after the close"] {
        let report = connection.link_report();
        assert_eq!(report["uncountedFrames"], 1, "{when}");
        assert_eq!(report["uncountedBytes"], 5, "{when}");
        assert_eq!(report["panickedThreads"], 1, "{when}");
        connection.close(Duration::ZERO);
    }
}
