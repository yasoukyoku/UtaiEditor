// SPDX-License-Identifier: MIT OR Apache-2.0
#![cfg(windows)]
#[path = "support/clock.rs"]
mod pattern;
mod support;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use utai_ipc::{shared_clock::ClockReadError, *};
use utai_protocol::clock::DecodeError;
static SERIAL: Mutex<()> = Mutex::new(());
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn clock_publisher_child() {
    let Ok(mode) = std::env::var("UTAI_CLOCK_CHILD") else {
        return;
    };
    let _guard = support::Watchdog::new("clock publisher child", Duration::from_secs(90));
    let run = RunId::generate().unwrap();
    let mut section = ClockSection::create(&run, "audio").unwrap();
    let name = section.name().as_str().to_owned();
    let running = Arc::new(AtomicBool::new(true));
    let input_running = running.clone();
    std::thread::spawn(move || {
        let mut input = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut input);
        input_running.store(false, Ordering::Release);
    });
    let mut publisher = section.publisher().unwrap();
    publisher.publish(&pattern::record(if mode == "control" { 0 } else { 1 }));
    println!("READY {name}");
    std::io::stdout().flush().unwrap();
    let mut k = 1u32;
    while running.load(Ordering::Acquire) {
        k = k.wrapping_add(1);
        let value = if mode == "control" {
            k.wrapping_sub(1)
        } else {
            k
        };
        publisher.publish(&pattern::record(value));
    }
}
#[derive(Default, Debug)]
struct Counts {
    sequence_failed: u64,
    checksum_wrong: u64,
    accepted: u64,
    field_wrong: u64,
    other_failed: u64,
    reads: u64,
}
fn stress(mode: &str, minimum: u64) -> Counts {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "clock_publisher_child", "--nocapture"])
        .env("UTAI_CLOCK_CHILD", mode)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn clock publisher child");
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut child = ChildGuard(child);
    let name = loop {
        let mut line = String::new();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "clock child exited before first publication"
        );
        if let Some(name) = line.trim().strip_prefix("READY ") {
            break name.to_owned();
        }
    };
    let section = ClockSection::open(&name, "audio", "test").unwrap();
    let reader = section.reader();
    let mut counts = Counts::default();
    let start = Instant::now();
    loop {
        counts.reads += 1;
        match reader.attempt() {
            Ok(record) => {
                counts.accepted += 1;
                if record != pattern::record(record.seq_begin) {
                    counts.field_wrong += 1;
                }
            }
            Err(ClockReadError::Invalid(DecodeError::Sequence)) => counts.sequence_failed += 1,
            Err(ClockReadError::Invalid(DecodeError::Crc)) => counts.checksum_wrong += 1,
            Err(_) => counts.other_failed += 1,
        }
        if counts.reads >= minimum
            && counts.sequence_failed > 0
            && counts.accepted * 100 >= counts.reads
        {
            break;
        }
        if counts.reads % 10000 == 0 {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "clock competition or acceptance threshold not reached: {counts:?}"
            );
        }
    }
    drop(child.0.stdin.take());
    assert!(child.0.wait().unwrap().success());
    println!(
        "clock stress {mode}: reads={}, sequence_failed={}, sequence_passed_checksum_wrong={}, accepted={}, accepted_fields_wrong={}, other_failed={}, elapsed_ms={}",
        counts.reads,
        counts.sequence_failed,
        counts.checksum_wrong,
        counts.accepted,
        counts.field_wrong,
        counts.other_failed,
        start.elapsed().as_millis()
    );
    assert_eq!(counts.checksum_wrong, 0);
    assert_eq!(counts.other_failed, 0);
    assert!(counts.sequence_failed > 0);
    assert!(counts.accepted * 100 >= counts.reads);
    counts
}
/// Checks the order of the publisher's and the reader's steps across two processes.
/// On x86-64 it cannot detect a missing fence: the hardware keeps stores in order and
/// loads in order, so this test, like the interleaving test with its single total
/// order, also passes with every fence removed and a Relaxed seqEnd store. The
/// fences rest on the argument written at ClockWrite in src/shared_clock.rs; only a
/// run on ARM64 hardware, or a tool that models weak memory, could show one missing.
#[test]
fn clock_section_stress_across_processes() {
    let _serial = SERIAL.lock().unwrap();
    let _guard = support::Watchdog::new("cross-process clock stress", Duration::from_secs(80));
    let minimum = std::env::var("UTAI_CLOCK_STRESS_READS")
        .map(|s| {
            s.parse::<u64>()
                .expect("UTAI_CLOCK_STRESS_READS must be a positive integer")
        })
        .unwrap_or(200000);
    assert!(minimum > 0);
    let real = stress("normal", minimum);
    assert_eq!(real.field_wrong, 0);
    let control = stress("control", 10000);
    assert!(
        control.field_wrong > 0,
        "wrong-payload control was not detected"
    );
}
#[test]
fn sections_reject_collisions_and_keep_old_reader_after_restart() {
    let _serial = SERIAL.lock().unwrap();
    let _guard = support::Watchdog::new("clock mapping restart", Duration::from_secs(10));
    let run = RunId::generate().unwrap();
    let mut first = ClockSection::create(&run, "audio").unwrap();
    assert!(first.reader().read().is_none());
    let old_name = first.name().clone();
    let error = ClockSection::create_named(old_name.clone(), "audio")
        .err()
        .unwrap();
    assert_eq!(error.code, "IPC_CONNECTION_FAILED");
    assert_eq!(error.params["component"], "audio");
    assert_eq!(error.params["os_error"], 183);
    let mut old = ClockSection::open(old_name.as_str(), "audio", "test").unwrap();
    assert!(old.publisher().is_none());
    first.publisher().unwrap().publish(&pattern::record(1));
    assert_eq!(old.reader().attempt().unwrap(), pattern::record(1));
    drop(first);
    let mut second = ClockSection::create(&run, "audio").unwrap();
    assert_ne!(second.name(), &old_name);
    second.publisher().unwrap().publish(&pattern::record(9));
    assert_eq!(old.reader().attempt().unwrap(), pattern::record(1));
    // Views retain their bytes after the last named handle closes. A new object
    // can then take the freed name, while this reader still sees the old bytes.
    let reused = ClockSection::create_named(old_name.clone(), "audio").unwrap();
    assert_eq!(old.reader().attempt().unwrap(), pattern::record(1));
    let error = ClockSection::create_named(old_name, "audio").err().unwrap();
    assert_eq!(error.params["os_error"], 183);
    drop(reused);
    println!(
        "clock section controls: duplicate refused=2, restarted publisher=1, old readonly record preserved=3, fresh no-record=1"
    );
}
#[test]
fn checked_section_names() {
    for value in [
        "",
        "Global\\utai-0123456789abcdef0123456789abcdef-clock-0123456789abcdef",
        "Local\\utai-0123456789abcdef0123456789abcdeF-clock-0123456789abcdef",
        "Local\\utai-0123456789abcdef0123456789abcdef-clock-0123456789abcdef-extra",
    ] {
        assert!(ClockSectionName::parse(value).is_err());
    }
}
