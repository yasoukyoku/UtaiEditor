// SPDX-License-Identifier: MIT OR Apache-2.0
#[path = "support/clock.rs"]
mod pattern;
use std::sync::atomic::{AtomicU32, Ordering};
use utai_ipc::shared_clock::*;
use utai_protocol::clock::{ClockRecord, DecodeError};
fn schedules(writer: usize, reader: usize, path: &mut Vec<bool>, out: &mut Vec<Vec<bool>>) {
    if writer == 12 && reader == 4 {
        out.push(path.clone());
        return;
    }
    if writer < 12 {
        path.push(true);
        schedules(writer + 1, reader, path, out);
        path.pop();
    }
    if reader < 4 {
        path.push(false);
        schedules(writer, reader + 1, path, out);
        path.pop();
    }
}
fn torn(writer_order: [PublishStep; 4], reader_order: [ReadStep; 4]) -> (usize, usize) {
    let mut all = Vec::new();
    schedules(0, 0, &mut Vec::new(), &mut all);
    let mut accepted_sequences = 0;
    let mut torn_sequences = 0;
    for schedule in &all {
        let view: [AtomicU32; 32] = std::array::from_fn(|_| AtomicU32::new(0));
        let mut publisher = ClockPublisher::new(&view);
        publisher.publish(&pattern::record(1));
        let prepared = [
            publisher.prepare(&pattern::record(2)),
            publisher.prepare(&pattern::record(3)),
            publisher.prepare(&pattern::record(4)),
        ];
        let mut read = ClockLoad::default();
        let mut w = 0;
        let mut r = 0;
        for writer in schedule {
            if *writer {
                prepared[w / 4].step(writer_order[w % 4]);
                w += 1;
            } else {
                read.step(&view, reader_order[r]);
                r += 1;
            }
        }
        let (begin, end) = read.sequences();
        if begin == end {
            accepted_sequences += 1;
            let expected = pattern::record(begin).encode();
            let actual = read.bytes();
            if actual[..8] != expected[..8] || actual[12..124] != expected[12..124] {
                torn_sequences += 1;
            }
        }
    }
    assert_eq!(all.len(), 1820);
    assert!(accepted_sequences > 0);
    (accepted_sequences, torn_sequences)
}
#[test]
fn all_interleavings_and_wrong_order_controls() {
    // This assumes one total order of steps and cannot detect a missing fence.
    // Both the implementation and this test use the public step order constants.
    let (correct, torn_correct) = torn(PUBLISH_STEPS, READ_STEPS);
    assert_eq!(torn_correct, 0);
    let (_, bad_reader) = torn(
        PUBLISH_STEPS,
        [
            ReadStep::Begin,
            ReadStep::FirstPayload,
            ReadStep::SecondPayload,
            ReadStep::End,
        ],
    );
    assert!(bad_reader > 0);
    let (_, bad_writer) = torn(
        [
            PublishStep::Begin,
            PublishStep::End,
            PublishStep::FirstPayload,
            PublishStep::SecondPayload,
        ],
        READ_STEPS,
    );
    assert!(bad_writer > 0);
    println!(
        "clock interleavings per order=1820, correct sequence passes={correct}, correct torn={torn_correct}, reader-order control torn={bad_reader}, writer-order control torn={bad_writer}"
    );
}
#[test]
fn the_publisher_tells_the_number_of_its_last_record() {
    let view: [AtomicU32; 32] = std::array::from_fn(|_| AtomicU32::new(0));
    let mut publisher = ClockPublisher::new(&view);
    assert_eq!(publisher.sequence(), 0);
    assert_eq!(publisher.publish(&pattern::record(1)), 1);
    publisher.prepare(&pattern::record(2));
    assert_eq!(publisher.sequence(), 2);
    // A new publisher goes on from the record that the view holds.
    assert_eq!(ClockPublisher::new(&view).sequence(), 1);
}
#[test]
fn retries_keep_last_good_and_report_each_failed_check() {
    let view: [AtomicU32; 32] = std::array::from_fn(|_| AtomicU32::new(0));
    let mut reader = ClockReader::new(&view);
    assert_eq!(reader.attempt(), Err(ClockReadError::NoRecord));
    assert!(reader.read().is_none());
    assert_eq!(reader.counters().attempts, 3);
    let mut publisher = ClockPublisher::new(&view);
    let mut data = pattern::record(1);
    data.seq_begin = 900;
    assert_eq!(publisher.publish(&data), 1);
    let expected = pattern::record(1);
    assert_eq!(reader.read(), Some(&expected));
    for (index, value, error) in [
        (0, 0, DecodeError::Magic),
        (1, 0, DecodeError::Version),
        (1, 1, DecodeError::Size),
        (31, 99, DecodeError::Sequence),
        (29, 1, DecodeError::Reserved),
        (30, 0, DecodeError::Crc),
    ] {
        publisher.publish(&pattern::record(2));
        let mut expected: ClockRecord = pattern::record(2);
        expected.seq_begin = view[31].load(Ordering::Relaxed);
        assert_eq!(reader.read(), Some(&expected));
        let old = view[index].swap(value, Ordering::Relaxed);
        assert_eq!(reader.attempt(), Err(ClockReadError::Invalid(error)));
        assert_eq!(reader.read(), Some(&expected));
        assert_eq!(
            reader.counters().failures(ClockReadError::Invalid(error)),
            3
        );
        view[index].store(old, Ordering::Relaxed);
    }
    assert_eq!(reader.counters().exhausted_reads, 7);
    assert_eq!(reader.counters().retained_reads, 6);
}
