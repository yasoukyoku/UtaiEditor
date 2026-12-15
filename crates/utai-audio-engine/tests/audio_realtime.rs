// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    collections::VecDeque,
    sync::{Arc, atomic::Ordering},
};
use utai_audio_device::rt::{RealtimeOutput, WaitResult};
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
        expected.extend(b.samples);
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
    let expected = next.samples;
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
    let returned = rt::run(output, consumer, &shared, None);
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
        let mut returned = rt::run(output, consumer, &shared, None);
        assert!(returned.output.entered && returned.output.left);
        assert_eq!(
            shared.failure.load(Ordering::Acquire),
            if case == 3 { 0 } else { 12345 }
        );
        producer.push(block(1, 900, 1)).ok().unwrap();
        assert_eq!(returned.consumer.pop().ok().unwrap().start, 900);
    }
}
