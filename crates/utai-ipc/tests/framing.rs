// SPDX-License-Identifier: MIT OR Apache-2.0
use utai_ipc::{Decoder, Frame};
use utai_protocol::constants;

#[test]
fn fatal_headers_stop_at_every_chunk_boundary() {
    let cases = [
        b"Content-Length: no\r\n\r\n".to_vec(),
        b"Content-Length: 4294967296\r\n\r\n".to_vec(),
        b"Content-Length: 18446744073709551616\r\n\r\n".to_vec(),
        b"X: value\r\n\r\n".to_vec(),
        b"Content-Length: 1\r\nContent-Length: 1\r\n\r\n".to_vec(),
        b"Content-Length: 1\r\nBad Header: value\r\n\r\n".to_vec(),
        vec![b'x'; 8193],
    ];
    let good = Frame::Json(b"{}".to_vec()).encode();
    let mut exercised = 0;
    for mut bytes in cases {
        bytes.extend_from_slice(&good);
        for split in 0..=bytes.len() {
            let mut decoder = Decoder::new(128, "test");
            let mut events = decoder.feed(&bytes[..split]);
            events.extend(decoder.feed(&bytes[split..]));
            assert_eq!(events.len(), 1, "split {split}");
            let error = events[0].as_ref().unwrap_err();
            assert!(error.fatal);
            assert_eq!(error.code, constants::IPC_FRAME_MALFORMED);
            assert!(decoder.is_fatal());
            assert!(decoder.feed(&good).is_empty());
            decoder.eof().unwrap();
            assert!(decoder.feed(&good).is_empty());
            exercised += 1;
        }
    }
    println!("fatal header chunk boundaries exercised: {exercised}");
    assert!(exercised > 8000);
}

#[test]
fn usable_lengths_recover_and_truncations_remain_errors() {
    let good = Frame::Json(b"{}".to_vec()).encode();
    for (mut bytes, limit, code) in [
        (
            Frame::Json(vec![b'x'; 129]).encode(),
            128,
            constants::IPC_MESSAGE_TOO_LARGE,
        ),
        (
            b"Content-Length: 1\r\nContent-Type: unknown\r\n\r\nx".to_vec(),
            128,
            constants::IPC_FRAME_MALFORMED,
        ),
        (
            b"Content-Length: 1\r\nContent-Type: application/x-utai-clock\r\n\r\nx".to_vec(),
            128,
            constants::IPC_FRAME_MALFORMED,
        ),
    ] {
        bytes.extend_from_slice(&good);
        for width in [1, 7, 1024] {
            let mut decoder = Decoder::new(limit, "test");
            let events: Vec<_> = bytes.chunks(width).flat_map(|b| decoder.feed(b)).collect();
            assert_eq!(events.len(), 2);
            let error = events[0].as_ref().unwrap_err();
            assert!(!error.fatal);
            assert_eq!(error.code, code);
            assert_eq!(events[1], Ok(Frame::Json(b"{}".to_vec())));
            assert!(!decoder.is_fatal());
            decoder.eof().unwrap();
        }
    }
    for bytes in [
        b"Content-Length: 4\r\n\r\n{}".as_slice(),
        b"Content-Length: ",
    ] {
        let mut decoder = Decoder::new(128, "test");
        decoder.feed(bytes);
        assert_eq!(
            decoder.eof().unwrap_err().code,
            constants::IPC_FRAME_MALFORMED
        );
    }
    let mut decoder = Decoder::new(128, "test");
    let result = decoder.feed(b"Content-Length: 4294967295\r\n\r\n");
    assert!(!result[0].as_ref().unwrap_err().fatal);
    assert_eq!(
        result[0].as_ref().unwrap_err().code,
        constants::IPC_MESSAGE_TOO_LARGE
    );
    assert_eq!(
        decoder.eof().unwrap_err().code,
        constants::IPC_FRAME_MALFORMED
    );
}
