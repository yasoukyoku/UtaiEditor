// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    collections::VecDeque,
    sync::{Arc, atomic::Ordering},
};
use utai_audio_device::OutputFormat;
use utai_audio_device::rt::{RealtimeOutput, WaitResult};
const FORMAT: OutputFormat = OutputFormat {
    sample_rate: 48000,
    channels: 2,
    period_frames: 512,
};
use utai_audio_engine::{
    render,
    rt::{self, Block, Shared},
};
struct Fake<F> {
    periods: VecDeque<usize>,
    before: F,
    period: usize,
    samples: Vec<f32>,
    entered: bool,
    left: bool,
    failure: u32,
    enter_failure: Option<u32>,
    write_failure: Option<usize>,
    writes: usize,
    stopped: bool,
}
impl<F: FnMut(usize) + Send> RealtimeOutput for Fake<F> {
    fn enter_thread(&mut self) -> Result<(), u32> {
        self.entered = true;
        self.enter_failure.map_or(Ok(()), Err)
    }
    fn leave_thread(&mut self) {
        self.left = true;
    }
    fn wait(&mut self) -> WaitResult {
        (self.before)(self.period);
        self.period += 1;
        match self.periods.pop_front() {
            Some(n) => WaitResult::Frames(n),
            None if self.stopped => WaitResult::Stopped,
            None => WaitResult::Failed(self.failure),
        }
    }
    fn write(&mut self, samples: &[f32]) -> Result<(), u32> {
        let index = self.writes;
        self.writes += 1;
        if self.write_failure == Some(index) {
            return Err(self.failure);
        }
        self.samples.extend_from_slice(samples);
        Ok(())
    }
}
fn block(generation: u64, start: i64, frames: usize) -> Block {
    let mut b = Block {
        generation,
        start,
        frames,
        out_rate: 48000,
        ..Block::default()
    };
    for (i, s) in b.samples[..frames * 2].iter_mut().enumerate() {
        *s = if i == 0 {
            -0.0
        } else {
            (start * 2 + i as i64) as f32 * 0.001
        };
    }
    b
}
fn fake<F>(periods: &[usize], before: F) -> Fake<F> {
    Fake {
        periods: periods.iter().copied().collect(),
        before,
        period: 0,
        samples: Vec::with_capacity(10000),
        entered: false,
        left: false,
        failure: 12345,
        enter_failure: None,
        write_failure: None,
        writes: 0,
        stopped: false,
    }
}
fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|s| s.to_bits()).collect()
}
#[test]
fn arbitrary_period_sizes_preserve_every_sample_and_return_resources() {
    let (mut producer, consumer) = render::ring();
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    let mut expected = vec![];
    for n in 0..4 {
        let b = block(1, n * 512, 512);
        expected.extend_from_slice(&b.samples[..512 * 2]);
        producer.push(b).ok().unwrap();
    }
    let positions = Arc::new(std::sync::Mutex::new(Vec::new()));
    let published = shared.clone();
    let recording = positions.clone();
    let returned = rt::run(
        fake(&[1, 480, 1000, 567], move |period| {
            if period > 0 {
                recording.lock().unwrap().push(published.position(1, -1));
            }
        }),
        consumer,
        &shared,
        None,
        FORMAT,
    );
    assert_eq!(*positions.lock().unwrap(), vec![1, 481, 1481, 2048]);
    assert_eq!(bits(&returned.output.samples), bits(&expected));
    assert!(returned.output.entered && returned.output.left);
    assert_eq!(shared.position(1, -1), 2048);
    assert_eq!(shared.failure.load(Ordering::Acquire), 12345);
    assert_eq!(shared.blocks_written.load(Ordering::Relaxed), 4);
    assert_eq!(shared.underruns.load(Ordering::Relaxed), 0);
    // Ownership of both halves remains available after failure.
    producer.push(block(1, 2048, 1)).ok().unwrap();
    let mut returned = returned;
    assert_eq!(returned.consumer.pop().ok().unwrap().start, 2048);
}
#[test]
fn generation_change_discards_partial_and_queued_stale_blocks_before_writing() {
    let (mut producer, consumer) = render::ring();
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    producer.push(block(1, 0, 512)).ok().unwrap();
    producer.push(block(1, 512, 512)).ok().unwrap();
    let changing = shared.clone();
    let next = block(2, 999, 512);
    let expected = next.samples[..512 * 2].to_vec();
    let returned = rt::run(
        fake(&[1, 480, 512], move |period| {
            if period == 1 {
                changing.publish_transport(2, true);
            }
            if period == 2 {
                producer.push(next).ok().unwrap();
            }
        }),
        consumer,
        &shared,
        None,
        FORMAT,
    );
    assert_eq!(returned.output.samples[0].to_bits(), (-0.0_f32).to_bits());
    assert_eq!(bits(&returned.output.samples[2..962]), vec![0; 960]);
    assert_eq!(bits(&returned.output.samples[962..]), bits(&expected));
    assert_eq!(shared.position(2, -1), 1511);
    assert_eq!(shared.stale_dropped.load(Ordering::Relaxed), 2);
    assert_eq!(shared.underruns.load(Ordering::Relaxed), 0);
}
#[test]
fn underrun_starts_after_current_generation_audio_and_resets_on_seek() {
    let (mut producer, consumer) = render::ring();
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    let changing = shared.clone();
    let returned = rt::run(
        fake(&[512, 512, 1000, 512, 512], move |period| {
            if period == 1 {
                producer.push(block(1, 123, 512)).ok().unwrap();
            }
            if period == 3 {
                changing.publish_transport(2, true);
            }
        }),
        consumer,
        &shared,
        None,
        FORMAT,
    );
    assert_eq!(shared.underruns.load(Ordering::Relaxed), 1);
    assert_eq!(shared.position(1, -1), 635);
    assert_eq!(shared.position(2, 777), 777);
    assert_eq!(shared.heartbeat.load(Ordering::Relaxed), 5);
    assert!(
        returned.output.samples[..1024]
            .iter()
            .all(|v| v.to_bits() == 0)
    );
}

#[test]
fn completed_loop_block_publishes_wrapped_position_after_each_period() {
    let (mut producer, consumer) = render::ring();
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    let mut wrapping = block(1, 100, 3);
    wrapping.next = Some(50);
    producer.push(wrapping).ok().unwrap();
    producer.push(block(1, 50, 10)).ok().unwrap();
    let positions = Arc::new(std::sync::Mutex::new(Vec::new()));
    let reading = shared.clone();
    let recording = positions.clone();
    let mut output = fake(&[1, 2, 1], move |period| {
        if period > 0 {
            recording.lock().unwrap().push(reading.position(1, -1));
        }
    });
    output.stopped = true;
    let returned = rt::run(output, consumer, &shared, None, FORMAT);
    assert_eq!(*positions.lock().unwrap(), vec![101, 50, 51]);
    assert!(returned.output.left);
    assert_eq!(shared.failure.load(Ordering::Acquire), 0);
}
#[test]
fn write_enter_and_wait_stop_paths_return_usable_consumer_and_leave_thread() {
    for case in 0..4 {
        let (mut producer, consumer) = render::ring();
        let shared = Shared::default();
        shared.publish_transport(1, true);
        let mut output = fake(&[1], |_| {});
        if case == 0 {
            producer.push(block(1, 0, 1)).ok().unwrap();
            output.write_failure = Some(0);
        } else if case == 1 {
            output.write_failure = Some(0);
        } else if case == 2 {
            output.enter_failure = Some(12345);
        } else {
            output.stopped = true;
        }
        let mut returned = rt::run(output, consumer, &shared, None, FORMAT);
        assert!(returned.output.entered && returned.output.left);
        assert_eq!(
            shared.failure.load(Ordering::Acquire),
            if case == 3 { 0 } else { 12345 }
        );
        producer.push(block(1, 900, 1)).ok().unwrap();
        assert_eq!(returned.consumer.pop().ok().unwrap().start, 900);
    }
}
#[test]
fn malformed_format_blocks_are_committed_and_counted_stale() {
    let (mut producer, consumer) = render::ring();
    let shared = Shared::default();
    shared.publish_transport(1, true);
    for case in 0..7 {
        let mut b = block(1, 0, 10);
        match case {
            0 => b.channels = 1,
            1 => b.out_rate = 44100,
            2 => b.frames = 0,
            3 => b.frames = 513,
            4 => b.channels = 9,
            5 => b.fd = 0,
            _ => b.src_frames = rt::SOURCE_FRAMES + 1,
        }
        producer.push(b).ok().unwrap();
    }
    let returned = rt::run(fake(&[512], |_| {}), consumer, &shared, None, FORMAT);
    assert_eq!(shared.stale_dropped.load(Ordering::Relaxed), 7);
    assert_eq!(shared.released_frames.load(Ordering::Relaxed), 563);
    assert_eq!(shared.frames_written.load(Ordering::Relaxed), 512);
    assert!(returned.output.samples.iter().all(|v| v.to_bits() == 0));
}
#[test]
fn block_position_is_exact_and_saturates_without_panicking() {
    let mut b = block(1, 17, 512);
    for k in 0..=512 {
        assert_eq!(rt::block_position(&b, k), 17 + k as i64);
    }
    for (fe, fd) in [(147, 160), (160, 147)] {
        b.fe = fe;
        b.fd = fd;
        b.phase = fd - 1;
        for start in [0, 17, i64::MAX - 512, i64::MAX] {
            b.start = start;
            for k in 0..=512 {
                let expected = (i128::from(start) + i128::from((b.phase + k as u64 * fe) / fd))
                    .min(i128::from(i64::MAX)) as i64;
                assert_eq!(rt::block_position(&b, k), expected);
            }
        }
    }
    b.fe = u64::MAX;
    b.fd = 1;
    b.phase = u64::MAX;
    assert_eq!(rt::block_position(&b, usize::MAX), i64::MAX);
    b.next = Some(7);
    assert_eq!(rt::block_position(&b, 512), 7);
}
#[test]
fn tap_has_only_completed_current_blocks_raw_source() {
    let (mut producer, consumer) = render::ring();
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    shared.tap_active.store(true, Ordering::Release);
    let mut first = block(1, 0, 4);
    first.src_frames = 7;
    first.source[..14].fill(0.25);
    let mut partial = block(1, 4, 10);
    partial.src_frames = 9;
    partial.source[..18].fill(0.5);
    producer.push(first).ok().unwrap();
    producer.push(partial).ok().unwrap();
    let (tap, mut receive) = rtrb::RingBuffer::new(100);
    let returned = rt::run(fake(&[2, 3], |_| {}), consumer, &shared, Some(tap), FORMAT);
    let mut recorded = vec![];
    while let Ok(v) = receive.pop() {
        recorded.push(v);
    }
    assert_eq!(recorded, vec![0.25; 14]);
    assert_eq!(shared.released_frames.load(Ordering::Relaxed), 14);
    assert_eq!(shared.blocks_written.load(Ordering::Relaxed), 1);
    drop(returned);
    // A stale and a fully handed block invalidated during write never tap.
    let (mut producer, consumer) = render::ring();
    producer.push(first).ok().unwrap();
    shared.publish_transport(2, true);
    let (tap, mut receive) = rtrb::RingBuffer::new(100);
    let _returned = rt::run(fake(&[4], |_| {}), consumer, &shared, Some(tap), FORMAT);
    assert!(receive.pop().is_err());
    assert_eq!(shared.stale_dropped.load(Ordering::Relaxed), 1);
}
#[test]
fn invalid_stream_channel_count_fails_without_writing() {
    let (_, consumer) = render::ring();
    let shared = Shared::default();
    let returned = rt::run(
        fake(&[512], |_| {}),
        consumer,
        &shared,
        None,
        OutputFormat {
            channels: 9,
            ..FORMAT
        },
    );
    assert_eq!(shared.failure.load(Ordering::Acquire), 0x80070057);
    assert_eq!(returned.output.writes, 0);
    assert!(returned.output.left);
}
#[test]
fn resampled_positions_follow_chunks_and_decrease_only_at_wraps() {
    let (mut producer, consumer) = render::ring();
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    let mut assembler = render::Assembler::new((44100, 48000, 2, 3)).unwrap();
    assembler.restart(
        0,
        Some(utai_protocol::types::Loop {
            enabled: true,
            start_frame: 100,
            end_frame: 220,
        }),
    );
    let mut block = Block::default();
    let mut expected = vec![];
    let mut endings = vec![];
    for _ in 0..8 {
        assembler.fill(None, 1, &mut block);
        for k in 1..=block.frames {
            expected.push(if k == block.frames {
                block.next.unwrap()
            } else {
                block.start
                    + ((u128::from(block.phase) + k as u128 * u128::from(block.fe))
                        / u128::from(block.fd)) as i64
            });
        }
        endings.push(expected.len());
        producer.push(block).ok().unwrap();
    }
    let positions = Arc::new(std::sync::Mutex::new(vec![]));
    let recording = positions.clone();
    let reading = shared.clone();
    let periods = vec![1; expected.len()];
    let mut output = fake(&periods, move |period| {
        if period > 0 {
            recording.lock().unwrap().push(reading.position(1, -1));
        }
    });
    output.stopped = true;
    let _returned = rt::run(output, consumer, &shared, None, FORMAT);
    let got = positions.lock().unwrap();
    assert_eq!(*got, expected);
    let mut wraps = 0;
    for (index, pair) in got.windows(2).enumerate() {
        if pair[1] < pair[0] {
            wraps += 1;
            assert!(endings.contains(&(index + 2)));
            assert!((100..220).contains(&pair[1]));
        }
    }
    assert!(wraps > 0);
}
struct InvalidateOnWrite<R> {
    inner: R,
    shared: Arc<Shared>,
}
impl<R: RealtimeOutput> RealtimeOutput for InvalidateOnWrite<R> {
    fn enter_thread(&mut self) -> Result<(), u32> {
        self.inner.enter_thread()
    }
    fn leave_thread(&mut self) {
        self.inner.leave_thread();
    }
    fn wait(&mut self) -> WaitResult {
        self.inner.wait()
    }
    fn write(&mut self, samples: &[f32]) -> Result<(), u32> {
        self.inner.write(samples)?;
        self.shared.publish_transport(2, true);
        Ok(())
    }
}
#[test]
fn a_completed_block_invalidated_during_its_write_is_not_tapped() {
    let (mut producer, consumer) = render::ring();
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    shared.tap_active.store(true, Ordering::Release);
    let mut b = block(1, 0, 4);
    b.src_frames = 4;
    b.source[..8].fill(0.25);
    producer.push(b).ok().unwrap();
    let (tap, mut receive) = rtrb::RingBuffer::new(100);
    let output = InvalidateOnWrite {
        inner: fake(&[4], |_| {}),
        shared: shared.clone(),
    };
    let _returned = rt::run(output, consumer, &shared, Some(tap), FORMAT);
    assert!(receive.pop().is_err());
    assert_eq!(shared.released_frames.load(Ordering::Relaxed), 4);
}
