// SPDX-License-Identifier: GPL-3.0-or-later
//! Allocation and render-ahead live outside the real-time modules.
use crate::{
    project::{self, Project},
    rt::{self, Block},
    unwind,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
pub const RING_BLOCKS: usize = 8;
pub struct RenderState {
    pub generation: u64,
    pub playing: bool,
    pub start: i64,
    pub loop_range: Option<utai_protocol::types::Loop>,
    pub project: Option<Arc<Project>>,
}
impl Default for RenderState {
    fn default() -> Self {
        Self {
            generation: 1,
            playing: false,
            start: 0,
            loop_range: None,
            project: None,
        }
    }
}
pub fn ring() -> (rtrb::Producer<Block>, rtrb::Consumer<Block>) {
    rtrb::RingBuffer::new(RING_BLOCKS)
}
pub fn spawn(
    mut producer: rtrb::Producer<Block>,
    state: Arc<Mutex<RenderState>>,
    shared: Arc<rt::Shared>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("audio render".into())
        .spawn(move || {
            unwind::outer(|| {
                let mut seen = 0;
                let mut next = 0;
                while !stop.load(Ordering::Acquire) {
                    if producer.slots() == 0 {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    let state = state.lock().unwrap();
                    if state.generation != seen {
                        seen = state.generation;
                        next = state.start;
                    }
                    if !state.playing {
                        drop(state);
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    let (start, frames, after) =
                        project::playback_span(next, state.loop_range.as_ref());
                    let mut block = Block {
                        generation: seen,
                        next: Some(after),
                        start,
                        frames,
                        ..Block::default()
                    };
                    if let Some(project) = &state.project {
                        project::render(
                            project,
                            start,
                            &mut block.samples[..frames * rt::CHANNELS],
                        );
                    }
                    // Holding the snapshot lock prevents a generation change between this check and push.
                    if shared.transport.load(Ordering::SeqCst) >> 1 == seen
                        && producer.push(block).is_ok()
                    {
                        next = after;
                    }
                }
            })
        })
}
