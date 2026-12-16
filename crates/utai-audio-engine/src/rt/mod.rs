// SPDX-License-Identifier: GPL-3.0-or-later
//! Copy-only output loop. All owned handles and rings return to the caller.
use rtrb::{Consumer, Producer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering},
};
use utai_audio_device::OutputFormat;
use utai_audio_device::rt::{RealtimeOutput, WaitResult};
pub const BLOCK_FRAMES: usize = 512;
pub const CHANNELS: usize = 2;
pub const MAX_CHANNELS: usize = 8;
pub const SOURCE_FRAMES: usize = 2048;
#[cfg(feature = "diag")]
pub mod diagnostic;
/// A producer may publish a newer block after the consumer's transport load.
pub fn transport_for_block(
    held: u64,
    block_generation: u64,
    reload: impl FnOnce() -> u64,
) -> (u64, bool) {
    let state = if block_generation > held >> 1 {
        reload()
    } else {
        held
    };
    (state, block_generation >= state >> 1)
}
#[derive(Clone, Copy)]
pub struct Block {
    pub generation: u64,
    pub start: i64,
    pub frames: usize,
    pub next: Option<i64>,
    pub channels: u16,
    pub out_rate: u32,
    pub phase: u64,
    pub fe: u64,
    pub fd: u64,
    pub samples: [f32; BLOCK_FRAMES * MAX_CHANNELS],
    pub src_frames: usize,
    pub source: [f32; SOURCE_FRAMES * CHANNELS],
}
impl Default for Block {
    fn default() -> Self {
        Self {
            generation: 0,
            start: 0,
            frames: 0,
            next: None,
            channels: 2,
            out_rate: 0,
            phase: 0,
            fe: 1,
            fd: 1,
            samples: [0.0; BLOCK_FRAMES * MAX_CHANNELS],
            src_frames: 0,
            source: [0.0; SOURCE_FRAMES * CHANNELS],
        }
    }
}
pub fn block_position(block: &Block, k: usize) -> i64 {
    if k == block.frames
        && let Some(next) = block.next
    {
        return next;
    }
    (k as u128)
        .checked_mul(u128::from(block.fe))
        .and_then(|n| n.checked_add(u128::from(block.phase)))
        .and_then(|n| n.checked_div(u128::from(block.fd)))
        .and_then(|n| i128::try_from(n).ok())
        .and_then(|n| n.checked_add(i128::from(block.start)))
        .and_then(|n| i64::try_from(n).ok())
        .unwrap_or(i64::MAX)
}
#[derive(Default)]
pub struct Shared {
    /// Generation and playing bit are one publication, visible before render sees it.
    pub transport: AtomicU64,
    sequence: AtomicU64,
    position_generation: AtomicU64,
    position: AtomicI64,
    pub blocks_written: AtomicU64,
    pub stale_dropped: AtomicU64,
    pub underruns: AtomicU64,
    pub heartbeat: AtomicU64,
    pub failure: AtomicU32,
    pub tap_active: AtomicBool,
    pub tap_broken: AtomicBool,
    pub pushed_frames: AtomicU64,
    pub released_frames: AtomicU64,
    pub frames_written: AtomicU64,
    pub buffer_frames: AtomicU32,
    pub period_frames: AtomicU32,
    pub resampler_delay: AtomicU32,
    pub trim_frames: AtomicU32,
    pub render_ecoqos: AtomicU32,
    pub device: Arc<utai_audio_device::rt::DeviceStats>,
}
impl Shared {
    pub fn publish_transport(&self, generation: u64, playing: bool) {
        self.transport
            .store((generation << 1) | u64::from(playing), Ordering::SeqCst);
    }
    fn publish_position(&self, generation: u64, frame: i64) {
        // Single writer. SeqCst gives these atomic fields one total order on every architecture.
        self.sequence.fetch_add(1, Ordering::SeqCst);
        self.position_generation.store(generation, Ordering::SeqCst);
        self.position.store(frame, Ordering::SeqCst);
        self.sequence.fetch_add(1, Ordering::SeqCst);
    }
    pub fn position(&self, generation: u64, fallback: i64) -> i64 {
        loop {
            let before = self.sequence.load(Ordering::SeqCst);
            if before & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let stamp = self.position_generation.load(Ordering::SeqCst);
            let frame = self.position.load(Ordering::SeqCst);
            if before == self.sequence.load(Ordering::SeqCst) {
                return if stamp == generation { frame } else { fallback };
            }
        }
    }
}
pub struct Returned<R> {
    pub output: R,
    pub consumer: Consumer<Block>,
    pub tap: Option<Producer<f32>>,
}
/// No final resource destruction occurs here, including on an output failure.
pub fn run<R: RealtimeOutput>(
    mut output: R,
    mut consumer: Consumer<Block>,
    shared: &Shared,
    mut tap: Option<Producer<f32>>,
    format: OutputFormat,
) -> Returned<R> {
    let mut current = false;
    let mut cursor = 0;
    let mut observed = 0;
    let mut wrote_generation = false;
    let mut scratch = [0.0; BLOCK_FRAMES * MAX_CHANNELS];
    let mut failure = output.enter_thread().err();
    if !(1..=MAX_CHANNELS as u16).contains(&format.channels) {
        failure = Some(0x80070057);
    }
    let channels = usize::from(format.channels);
    'periods: while failure.is_none() {
        let requested = match output.wait() {
            WaitResult::Frames(n) => n,
            WaitResult::Stopped => break,
            WaitResult::Failed(code) => {
                failure = Some(code);
                break;
            }
        };
        shared.heartbeat.fetch_add(1, Ordering::Relaxed);
        let mut remaining = requested;
        let mut underrun = false;
        while remaining > 0 {
            let state = shared.transport.load(Ordering::SeqCst);
            let mut generation = state >> 1;
            let mut playing = state & 1 != 0;
            if generation != observed {
                observed = generation;
                wrote_generation = false;
            }
            if current && consumer.peek().is_ok_and(|b| b.generation != generation) {
                commit(&mut consumer, shared);
                current = false;
                cursor = 0;
                shared.stale_dropped.fetch_add(1, Ordering::Relaxed);
            }
            while !current {
                match consumer.peek() {
                    Ok(block)
                        if block.frames > 0
                            && block.frames <= BLOCK_FRAMES
                            && block.channels == format.channels
                            && usize::from(block.channels) <= MAX_CHANNELS
                            && block.out_rate == format.sample_rate
                            && block.fd != 0
                            && block.src_frames <= SOURCE_FRAMES =>
                    {
                        let (state, keep) = transport_for_block(
                            (generation << 1) | u64::from(playing),
                            block.generation,
                            || shared.transport.load(Ordering::SeqCst),
                        );
                        if state >> 1 != generation {
                            generation = state >> 1;
                            playing = state & 1 != 0;
                            observed = generation;
                            wrote_generation = false;
                        }
                        if !keep {
                            commit(&mut consumer, shared);
                            shared.stale_dropped.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        current = true;
                        cursor = 0;
                    }
                    Ok(_) => {
                        commit(&mut consumer, shared);
                        shared.stale_dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => break,
                }
            }
            let mut count = remaining.min(BLOCK_FRAMES);
            let block_audio = playing && current;
            if block_audio && let Ok(block) = consumer.peek() {
                count = count.min(block.frames.saturating_sub(cursor));
                // Defensive zero-frame handling does not panic even for a malformed producer.
                if count == 0 {
                    commit(&mut consumer, shared);
                    current = false;
                    cursor = 0;
                    continue;
                }
                let samples = &block.samples[cursor * channels..(cursor + count) * channels];
                scratch[..count * channels].copy_from_slice(samples);
            } else {
                scratch[..count * channels].fill(0.0);
                if playing && wrote_generation {
                    underrun = true;
                }
            }
            // A later live mix is inserted here, including while transport is stopped.
            if let Err(code) = output.write(&scratch[..count * channels]) {
                failure = Some(code);
                break 'periods;
            }
            shared
                .frames_written
                .fetch_add(count as u64, Ordering::Relaxed);
            remaining -= count;
            if block_audio && let Ok(block) = consumer.peek() {
                cursor += count;
                wrote_generation = true;
                shared.publish_position(generation, block_position(block, cursor));
                if cursor == block.frames {
                    if shared.transport.load(Ordering::SeqCst) >> 1 == generation
                        && shared.tap_active.load(Ordering::Acquire)
                        && !shared.tap_broken.load(Ordering::Relaxed)
                        && let Some(tap) = tap.as_mut()
                        && tap
                            .push_entire_slice(&block.source[..block.src_frames * CHANNELS])
                            .is_err()
                    {
                        shared.tap_broken.store(true, Ordering::Release);
                    }
                    shared.blocks_written.fetch_add(1, Ordering::Relaxed);
                    commit(&mut consumer, shared);
                    current = false;
                    cursor = 0;
                }
            }
        }
        if underrun {
            shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
    }
    if current {
        commit(&mut consumer, shared);
    }
    if let Some(code) = failure {
        shared.failure.store(code, Ordering::Release);
    }
    output.leave_thread();
    Returned {
        output,
        consumer,
        tap,
    }
}
fn commit(consumer: &mut Consumer<Block>, shared: &Shared) {
    let frames = consumer.peek().map_or(0, |b| b.frames);
    if let Ok(chunk) = consumer.read_chunk(1) {
        chunk.commit_all();
        shared
            .released_frames
            .fetch_add(frames as u64, Ordering::Relaxed);
    }
}
