// SPDX-License-Identifier: MIT OR Apache-2.0
//! The std::io implementations of the in-memory transport return after a local close.
mod support;
use std::{
    io::{self, Read, Write},
    sync::mpsc,
    thread,
    time::Duration,
};
use utai_ipc::MemoryTransport;

/// Run `operation` on its own thread and fail when it has not returned within 5 s.
/// A std helper that retries for ever keeps its thread spinning until the binary ends.
fn returns<T: Send + 'static>(
    what: &'static str,
    operation: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(operation());
    });
    result
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| {
            panic!("{what} on a locally closed transport did not return within 5 s")
        })
}

#[test]
fn std_read_and_write_return_connection_aborted_after_local_close() {
    let _watchdog = support::Watchdog::new("std io after local close", Duration::from_secs(30));
    let (_peer, mut local) = MemoryTransport::pair();
    local.closer().close();
    let (read_exact, read_to_end, write_all, mut local) = returns("std helpers", move || {
        let read_exact = local.read_exact(&mut [0; 4]).unwrap_err().kind();
        let read_to_end = local.read_to_end(&mut Vec::new()).unwrap_err().kind();
        let write_all = local.write_all(b"late").unwrap_err().kind();
        (read_exact, read_to_end, write_all, local)
    });
    assert_eq!(read_exact, io::ErrorKind::ConnectionAborted);
    assert_eq!(read_to_end, io::ErrorKind::ConnectionAborted);
    assert_eq!(write_all, io::ErrorKind::ConnectionAborted);
    assert_eq!(
        local.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::ConnectionAborted
    );
    drop(local);

    // A close from another thread releases a read_exact that is already waiting.
    let (_peer, mut local) = MemoryTransport::pair();
    let closer = local.closer();
    let (started, waiting) = mpsc::channel();
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        started.send(()).unwrap();
        let _ = done.send(local.read_exact(&mut [0; 4]).unwrap_err().kind());
    });
    waiting.recv().unwrap();
    thread::sleep(Duration::from_millis(20));
    closer.close();
    assert_eq!(
        result
            .recv_timeout(Duration::from_secs(5))
            .expect("a waiting read_exact did not return within 5 s of the close"),
        io::ErrorKind::ConnectionAborted
    );

    // The peer's end stays distinct from a local close.
    let (peer, mut local) = MemoryTransport::pair();
    drop(peer);
    assert_eq!(
        local.write_all(b"late").unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(local.read(&mut [0]).unwrap(), 0);
}

#[test]
fn std_write_reports_what_it_took_and_a_failed_write_takes_nothing() {
    let _watchdog = support::Watchdog::new("std write counts", Duration::from_secs(30));
    let (mut peer, mut local) = MemoryTransport::pair_with_capacity(4);
    assert_eq!(
        local.write(b"0123456789").unwrap(),
        4,
        "a write takes what fits"
    );
    // The next write waits for room; a local close ends it, and it has taken nothing.
    let closer = local.closer();
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(local.write(b"abc").map_err(|error| error.kind()));
    });
    thread::sleep(Duration::from_millis(50));
    closer.close();
    let written = result
        .recv_timeout(Duration::from_secs(5))
        .expect("a blocked write did not return after the local close");
    assert_eq!(written, Err(io::ErrorKind::ConnectionAborted));
    let mut received = Vec::new();
    peer.read_to_end(&mut received).unwrap();
    assert_eq!(received, b"0123");
}
