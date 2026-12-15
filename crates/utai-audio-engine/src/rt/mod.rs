// SPDX-License-Identifier: GPL-3.0-or-later
//! Copy-only output loop. All owned handles and rings return to the caller.
use rtrb::{Consumer, Producer};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use utai_audio_device::rt::{RealtimeOutput, WaitResult};
pub const BLOCK_FRAMES: usize = 512;
pub const CHANNELS: usize = 2;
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
    pub samples: [f32; BLOCK_FRAMES * CHANNELS],
}
impl Default for Block {
    fn default() -> Self {
        Self {
            generation: 0,
            start: 0,
            frames: 0,
            next: None,
            samples: [0.0; BLOCK_FRAMES * CHANNELS],
        }
    }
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
) -> Returned<R> {
    let mut current: Option<Block> = None;
    let mut cursor = 0;
    let mut observed = 0;
    let mut wrote_generation = false;
    let mut scratch = [0.0; BLOCK_FRAMES * CHANNELS];
    let mut failure = output.enter_thread().err();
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
            if current.as_ref().is_some_and(|b| b.generation != generation) {
                current = None;
                cursor = 0;
                shared.stale_dropped.fetch_add(1, Ordering::Relaxed);
            }
            while current.is_none() {
                match consumer.pop() {
                    Ok(block) if block.frames > 0 && block.frames <= BLOCK_FRAMES => {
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
                            shared.stale_dropped.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        current = Some(block);
                        cursor = 0;
                    }
                    Ok(_) => {
                        shared.stale_dropped.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => break,
                }
            }
            let mut count = remaining.min(BLOCK_FRAMES);
            let block_audio = playing && current.is_some();
            if playing && let Some(block) = current.as_ref() {
                count = count.min(block.frames.saturating_sub(cursor));
                // Defensive zero-frame handling does not panic even for a malformed producer.
                if count == 0 {
                    current = None;
                    cursor = 0;
                    continue;
                }
                let samples = &block.samples[cursor * CHANNELS..(cursor + count) * CHANNELS];
                scratch[..count * CHANNELS].copy_from_slice(samples);
            } else {
                scratch[..count * CHANNELS].fill(0.0);
                if playing && wrote_generation {
                    underrun = true;
                }
            }
            // A later live mix is inserted here, including while transport is stopped.
            if let Err(code) = output.write(&scratch[..count * CHANNELS]) {
                failure = Some(code);
                break 'periods;
            }
            remaining -= count;
            if block_audio && let Some(block) = current.as_ref() {
                let samples = &block.samples[cursor * CHANNELS..(cursor + count) * CHANNELS];
                if shared.transport.load(Ordering::SeqCst) >> 1 == generation
                    && shared.tap_active.load(Ordering::Acquire)
                    && !shared.tap_broken.load(Ordering::Relaxed)
                    && let Some(tap) = tap.as_mut()
                    && tap.push_entire_slice(samples).is_err()
                {
                    shared.tap_broken.store(true, Ordering::Release);
                }
                cursor += count;
                wrote_generation = true;
                shared.publish_position(
                    generation,
                    if cursor == block.frames {
                        block
                            .next
                            .unwrap_or(block.start.saturating_add(cursor as i64))
                    } else {
                        block.start.saturating_add(cursor as i64)
                    },
                );
                if cursor == block.frames {
                    shared.blocks_written.fetch_add(1, Ordering::Relaxed);
                    current = None;
                    cursor = 0;
                }
            }
        }
        if underrun {
            shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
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
