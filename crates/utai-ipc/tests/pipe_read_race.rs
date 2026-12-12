// SPDX-License-Identifier: MIT OR Apache-2.0
//! A read whose deadline expires while its data arrives keeps that data.
#![cfg(windows)]
mod support;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    pipe::*,
    transport::{DeadlineRead, DeadlineWrite},
};

/// One connection carries a continuous stream of numbered 8-byte values while the
/// reader uses deadlines of 0 to 11 microseconds. A deadline below one millisecond
/// either expires at once or waits about a millisecond, so many reads are cancelled
/// while the writer is adding bytes. Any read that completed during its cancellation
/// and was then reported as expired loses bytes and breaks the numbering.
///
/// The coarse sweep in pipe_timing.rs rarely hits that window. Here the reads go on
/// until at least UTAI_PIPE_RACE_VALUES values (default 50 000), 500 expired reads
/// and 5 000 completed reads were seen; this takes well under a second on an idle
/// machine and fails if it is not reached within 30 s.
#[test]
fn read_deadlines_racing_a_continuous_stream_lose_no_bytes() {
    let _watchdog = support::Watchdog::new("read deadline storm", Duration::from_secs(60));
    let minimum_values = std::env::var("UTAI_PIPE_RACE_VALUES")
        .map(|value| {
            value
                .parse::<u64>()
                .expect("UTAI_PIPE_RACE_VALUES must be a positive integer")
        })
        .unwrap_or(50_000);
    const MINIMUM_EXPIRED: u64 = 500;
    const MINIMUM_COMPLETED: u64 = 5_000;
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    let server = listener.accept(None).unwrap().unwrap();
    let (mut reader, client_writer, _) = client.split();
    let (server_reader, mut writer, _) = server.split();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_writer = stop.clone();
    let writing = thread::spawn(move || {
        let mut value = 0u64;
        while !stop_writer.load(Ordering::Relaxed) {
            writer.write_all(&value.to_le_bytes(), None).unwrap();
            value += 1;
            // Vary the gaps so that values arrive at every point of a cancellation.
            for _ in 0..(value % 97) * 4 {
                std::hint::spin_loop();
            }
        }
        // Dropping both server halves closes the handle: the reader sees the end.
        drop((server_reader, writer));
        value
    });
    let started = Instant::now();
    let (mut next, mut completed, mut expired, mut step) = (0u64, 0u64, 0u64, 0u64);
    let mut pending = Vec::new();
    let mut buffer = [0; 64];
    loop {
        step = (step + 1) % 12;
        match reader.read(
            &mut buffer,
            Some(Instant::now() + Duration::from_micros(step)),
        ) {
            Ok(0) => break,
            Ok(n) => {
                completed += 1;
                pending.extend_from_slice(&buffer[..n]);
                for value in pending.as_chunks::<8>().0 {
                    let value = u64::from_le_bytes(*value);
                    assert_eq!(
                        value, next,
                        "a value was lost or reordered after {expired} expired reads"
                    );
                    next += 1;
                }
                let whole = pending.len() / 8 * 8;
                pending.drain(..whole);
            }
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::TimedOut);
                expired += 1;
            }
        }
        if !stop.load(Ordering::Relaxed) {
            if next >= minimum_values
                && expired >= MINIMUM_EXPIRED
                && completed >= MINIMUM_COMPLETED
            {
                stop.store(true, Ordering::Relaxed);
            } else {
                assert!(
                    started.elapsed() < Duration::from_secs(30),
                    "minimum counts not reached within 30 s: values={next}, completed={completed}, expired={expired}"
                );
            }
        }
    }
    let written = writing.join().unwrap();
    drop(client_writer);
    println!(
        "read deadline storm: values={next}, completed reads={completed}, expired reads={expired}, elapsed_ms={}",
        started.elapsed().as_millis()
    );
    assert!(pending.is_empty(), "a partial value remained at the end");
    assert_eq!(next, written);
    assert!(expired >= MINIMUM_EXPIRED && completed >= MINIMUM_COMPLETED);
}
