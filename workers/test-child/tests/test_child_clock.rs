// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use support::Guard;
use utai_ipc::{ClockSection, RunId, clock_pattern};
use utai_protocol::constants::CLOCK_SECTION_PREFIX;

fn writer(kind: &str) -> (Guard, String) {
    let name = format!(
        "{CLOCK_SECTION_PREFIX}{}-clock-0123456789abcdef",
        RunId::generate().unwrap()
    );
    let guard = Guard::spawn(
        Command::new(env!("CARGO_BIN_EXE_test-child"))
            .args(["clockWriter", "--kind", kind, "--section", &name])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    );
    let stdout = guard.child.lock().unwrap().stdout.take().unwrap();
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let _ = sent.send(line.unwrap());
        }
    });
    assert_eq!(
        received
            .recv_timeout(Duration::from_secs(10))
            .expect("clock writer readiness deadline"),
        format!("ready {name}")
    );
    (guard, name)
}
#[test]
fn static_clock_writer_matches_all_vector_bytes() {
    let (guard, name) = writer("static");
    let section = ClockSection::open(&name, "audio", "test").unwrap();
    let record = section.reader().attempt().unwrap();
    assert_eq!(
        &record.encode(),
        include_bytes!("../../../protocol/vectors/clock-good.bin")
    );
    guard.check();
}
#[test]
fn sequence_clock_writer_has_no_accepted_torn_fields() {
    let (guard, name) = writer("sequence");
    let section = ClockSection::open(&name, "audio", "test").unwrap();
    let reader = section.reader();
    let (mut accepted, mut wrong, mut control_wrong) = (0u64, 0u64, 0u64);
    let mut distinct = std::collections::HashSet::new();
    let deadline = Instant::now() + Duration::from_secs(50);
    let started = Instant::now();
    for n in 0..1_000_000 {
        if n % 4096 == 0 {
            assert!(Instant::now() < deadline, "clock reads deadline");
            guard.check();
        }
        if let Ok(record) = reader.attempt() {
            accepted += 1;
            wrong += u64::from(record != clock_pattern::record(record.seq_begin));
            let mut control = clock_pattern::record(record.seq_begin.wrapping_add(1));
            control.seq_begin = record.seq_begin;
            control_wrong += u64::from(record != control);
            distinct.insert(record.seq_begin);
        }
    }
    println!(
        "clock writer: reads=1000000 accepted={accepted} accepted_fields_wrong={wrong} control_fields_wrong={control_wrong} distinct_sequences={} elapsed_ms={}",
        distinct.len(),
        started.elapsed().as_millis()
    );
    assert!(
        guard.child.lock().unwrap().try_wait().unwrap().is_none(),
        "writer ended during reads"
    );
    assert_eq!(wrong, 0);
    assert!(accepted > 0 && distinct.len() > 1 && control_wrong > 0);
}
