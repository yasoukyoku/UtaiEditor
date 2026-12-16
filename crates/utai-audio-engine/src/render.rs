// SPDX-License-Identifier: GPL-3.0-or-later
//! Allocation and render-ahead live outside the real-time modules.
use crate::{
    convert::{self, Converter, PHASE_SCALE},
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
pub const RING_BLOCKS: usize = 40;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamSpec {
    pub rate: u32,
    pub channels: u16,
    pub mask: u32,
    pub buffer_frames: usize,
    pub period_frames: usize,
}
pub struct RenderState {
    pub generation: u64,
    pub playing: bool,
    pub start: i64,
    pub loop_range: Option<utai_protocol::types::Loop>,
    pub project: Option<Arc<Project>>,
    pub source_rate: u32,
    pub output: Option<StreamSpec>,
}
impl Default for RenderState {
    fn default() -> Self {
        Self {
            generation: 1,
            playing: false,
            start: 0,
            loop_range: None,
            project: None,
            source_rate: 0,
            output: None,
        }
    }
}
pub type AssemblerKey = (u32, u32, u16, u32);
/// Maps playback-order stream frames, preserving playback_span's initial loop rule.
pub fn timeline(start: i64, loop_range: Option<&utai_protocol::types::Loop>, u: u64) -> i64 {
    if let Some(range) = active_loop(start, loop_range) {
        let first = (i128::from(range.end_frame) - i128::from(start)) as u64;
        if u >= first {
            return range.start_frame
                + ((u - first) % (range.end_frame - range.start_frame) as u64) as i64;
        }
    }
    (i128::from(start) + i128::from(u)).min(i128::from(i64::MAX)) as i64
}
fn active_loop(
    start: i64,
    range: Option<&utai_protocol::types::Loop>,
) -> Option<&utai_protocol::types::Loop> {
    range.filter(|r| {
        r.enabled && r.start_frame >= 0 && r.start_frame < r.end_frame && start < r.end_frame
    })
}
pub struct Assembler {
    key: AssemblerKey,
    converter: Converter,
    history: Vec<[f32; 2]>,
    history_origin: usize,
    staging: [f32; rt::BLOCK_FRAMES * rt::CHANNELS],
    start: i64,
    loop_range: Option<utai_protocol::types::Loop>,
    bypass_next: i64,
    feed_cursor: u64,
    content_frame: u64,
    phase: u64,
    fe: u64,
    fd: u64,
    discard: u64,
    source_begin: u64,
    #[cfg(test)]
    last_source: (u64, u64),
}
impl Assembler {
    pub fn new(key: AssemblerKey) -> Result<Self, String> {
        if key.0 == 0 || key.1 == 0 || !(1..=rt::MAX_CHANNELS as u16).contains(&key.2) {
            return Err("Invalid assembler stream format.".into());
        }
        let (fe, fd) = convert::ratio(key.0, key.1);
        if fe.div_ceil(fd) * 2 > rt::SOURCE_FRAMES as u64 {
            return Err("Stream ratio exceeds the source history block capacity.".into());
        }
        let converter = Converter::new(fe, fd)?;
        let history = vec![[0.0; 2]; rt::SOURCE_FRAMES + converter.sinc_len() + 4096];
        let mut result = Self {
            key,
            converter,
            history,
            history_origin: 0,
            staging: [0.0; rt::BLOCK_FRAMES * rt::CHANNELS],
            start: 0,
            loop_range: None,
            bypass_next: 0,
            feed_cursor: 0,
            content_frame: 0,
            phase: 0,
            fe: PHASE_SCALE * fe,
            fd: PHASE_SCALE * fd,
            discard: 0,
            source_begin: 0,
            #[cfg(test)]
            last_source: (0, 0),
        };
        result.restart(0, None);
        Ok(result)
    }
    pub fn delay(&self) -> usize {
        self.converter.delay()
    }
    pub fn trim(&self) -> u64 {
        self.converter.trim()
    }
    pub fn restart(&mut self, start: i64, loop_range: Option<utai_protocol::types::Loop>) {
        self.converter.reset();
        self.history.fill([0.0; 2]);
        self.history_origin = 0;
        self.start = start;
        self.bypass_next = start;
        self.loop_range = loop_range;
        self.feed_cursor = 0;
        self.source_begin = 0;
        self.discard = self.converter.trim();
        let (fe, fd) = convert::ratio(self.key.0, self.key.1);
        let first = if fe == fd {
            0
        } else {
            convert::first_phase(fe, fd, self.converter.sinc_len(), self.discard)
        };
        self.content_frame = first / self.fd;
        self.phase = first % self.fd;
    }
    fn after(&self, frames: usize) -> (u64, u64) {
        let n = u128::from(self.phase) + frames as u128 * u128::from(self.fe);
        (
            self.content_frame
                .saturating_add((n / u128::from(self.fd)) as u64),
            (n % u128::from(self.fd)) as u64,
        )
    }
    fn next_wrap(&self) -> Option<u128> {
        let r = active_loop(self.start, self.loop_range.as_ref())?;
        let first = (i128::from(r.end_frame) - i128::from(self.start)) as u128;
        let u = u128::from(self.content_frame);
        let length = (r.end_frame - r.start_frame) as u128;
        Some(if u < first {
            first
        } else {
            first + ((u - first) / length + 1) * length
        })
    }
    fn feed(&mut self, project: Option<&Project>) -> bool {
        self.staging.fill(0.0);
        let mut done = 0;
        while done < rt::BLOCK_FRAMES {
            let frame = timeline(
                self.start,
                self.loop_range.as_ref(),
                self.feed_cursor.saturating_add(done as u64),
            );
            let (_, span, _) = project::playback_span(frame, self.loop_range.as_ref());
            let count = span.min(rt::BLOCK_FRAMES - done);
            if let Some(project) = project {
                project::render(
                    project,
                    frame,
                    &mut self.staging[done * 2..(done + count) * 2],
                );
            }
            done += count;
        }
        for (offset, pair) in self.staging.as_chunks::<2>().0.iter().enumerate() {
            let index =
                ((self.history_origin as u128 + u128::from(self.feed_cursor) + offset as u128)
                    % self.history.len() as u128) as usize;
            self.history[index] = *pair;
        }
        self.feed_cursor = self.feed_cursor.saturating_add(rt::BLOCK_FRAMES as u64);
        convert::sanitise(&mut self.staging);
        self.converter.feed(&self.staging).is_ok()
    }
    pub fn fill(&mut self, project: Option<&Project>, generation: u64, block: &mut Block) {
        block.generation = generation;
        block.channels = self.key.2;
        block.out_rate = self.key.1;
        if matches!(self.converter, Converter::Bypass) {
            let (start, frames, after) =
                project::playback_span(self.bypass_next, self.loop_range.as_ref());
            self.staging.fill(0.0);
            if let Some(project) = project {
                project::render(project, start, &mut self.staging[..frames * 2]);
            }
            block.source[..frames * 2].copy_from_slice(&self.staging[..frames * 2]);
            convert::sanitise(&mut self.staging[..frames * 2]);
            convert::map_channels(
                &self.staging[..frames * 2],
                &mut block.samples[..frames * usize::from(self.key.2)],
                self.key.2,
            );
            block.start = start;
            block.frames = frames;
            block.next = Some(after);
            block.phase = 0;
            block.fe = 1;
            block.fd = 1;
            block.src_frames = frames;
            self.bypass_next = after;
            return;
        }
        // Keep coordinates bounded even in an indefinitely looping generation. Rebase the
        // timeline origin and ring index together; rubato's chunk-relative state is unchanged.
        if self.content_frame >= (1_u64 << 60) {
            let shift = self.source_begin;
            self.start = timeline(self.start, self.loop_range.as_ref(), shift);
            self.history_origin = ((self.history_origin as u128 + u128::from(shift))
                % self.history.len() as u128) as usize;
            self.content_frame -= shift;
            self.feed_cursor -= shift;
            self.source_begin = 0;
        }
        let wrap = self.next_wrap();
        let mut frames = 1;
        for n in 1..=rt::BLOCK_FRAMES {
            let end = self.after(n).0;
            let last = u128::from(self.content_frame) * u128::from(self.fd)
                + u128::from(self.phase)
                + (n - 1) as u128 * u128::from(self.fe);
            if end.saturating_sub(self.source_begin) > rt::SOURCE_FRAMES as u64
                || wrap.is_some_and(|w| last >= w * u128::from(self.fd))
            {
                break;
            }
            frames = n;
        }
        while self.discard > 0 || self.converter.available() < frames {
            let count = self
                .converter
                .discard(self.discard.min(usize::MAX as u64) as usize);
            self.discard -= count as u64;
            if self.discard == 0 && self.converter.available() >= frames {
                break;
            }
            if !self.feed(project) {
                break;
            }
        }
        self.staging[..frames * 2].fill(0.0);
        self.converter.take(&mut self.staging[..frames * 2]);
        convert::map_channels(
            &self.staging[..frames * 2],
            &mut block.samples[..frames * usize::from(self.key.2)],
            self.key.2,
        );
        let (end, phase) = self.after(frames);
        block.start = timeline(self.start, self.loop_range.as_ref(), self.content_frame);
        block.phase = self.phase;
        block.fe = self.fe;
        block.fd = self.fd;
        block.frames = frames;
        block.next = Some(timeline(self.start, self.loop_range.as_ref(), end));
        block.src_frames = end.saturating_sub(self.source_begin) as usize;
        for (offset, pair) in block.source[..block.src_frames * 2]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            let index =
                ((self.history_origin as u128 + u128::from(self.source_begin) + offset as u128)
                    % self.history.len() as u128) as usize;
            *pair = self.history[index];
        }
        #[cfg(test)]
        {
            self.last_source = (self.source_begin, end);
        }
        self.source_begin = end;
        self.content_frame = end;
        self.phase = phase;
    }
    #[cfg(test)]
    fn history_ranges(&self) -> ((u64, u64), (u64, u64)) {
        (
            self.last_source,
            (
                self.feed_cursor.saturating_sub(self.history.len() as u64),
                self.feed_cursor,
            ),
        )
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
                opt_out_power_throttling(&shared);
                let mut assembler: Option<Assembler> = None;
                let mut built_key = None;
                let mut block = Block::default();
                while !stop.load(Ordering::Acquire) {
                    let state = state.lock().unwrap();
                    let Some(output) = state
                        .output
                        .filter(|_| state.playing && state.source_rate != 0)
                    else {
                        drop(state);
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    let key = (state.source_rate, output.rate, output.channels, output.mask);
                    if built_key != Some(key) {
                        drop(state);
                        assembler = Assembler::new(key).ok();
                        built_key = Some(key);
                        seen = 0;
                        if let Some(a) = &assembler {
                            shared
                                .resampler_delay
                                .store(a.delay() as u32, Ordering::Relaxed);
                            shared.trim_frames.store(a.trim() as u32, Ordering::Relaxed);
                        }
                        continue;
                    }
                    let Some(assembler) = assembler.as_mut() else {
                        drop(state);
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    };
                    if state.generation != seen {
                        seen = state.generation;
                        assembler.restart(state.start, state.loop_range.clone());
                    }
                    let queued = shared
                        .pushed_frames
                        .load(Ordering::Relaxed)
                        .saturating_sub(shared.released_frames.load(Ordering::Relaxed));
                    if queued >= convert::fill_target(output.buffer_frames, output.rate).0 as u64
                        || producer.slots() == 0
                    {
                        drop(state);
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    assembler.fill(state.project.as_deref(), seen, &mut block);
                    // Holding the snapshot lock prevents a generation change between this check and push.
                    if shared.transport.load(Ordering::SeqCst) >> 1 == seen
                        && producer.push(block).is_ok()
                    {
                        shared
                            .pushed_frames
                            .fetch_add(block.frames as u64, Ordering::Relaxed);
                    }
                }
            })
        })
}
fn opt_out_power_throttling(shared: &rt::Shared) {
    use windows_sys::Win32::{
        Foundation::GetLastError,
        System::Threading::{
            GetCurrentThread, SetThreadInformation, THREAD_POWER_THROTTLING_CURRENT_VERSION,
            THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE,
            ThreadPowerThrottling,
        },
    };
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: Gets this thread's pseudo-handle, which needs no close.
    let thread = unsafe { GetCurrentThread() };
    // SAFETY: Live power-throttling state and its exact size for the current render thread.
    let result = unsafe {
        SetThreadInformation(
            thread,
            ThreadPowerThrottling,
            (&state as *const THREAD_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of_val(&state) as u32,
        )
    };
    let outcome = if result != 0 {
        1
    } else {
        // SAFETY: Retrieves the error of this thread's failed SetThreadInformation.
        utai_audio_device::rt::hresult_from_win32(unsafe { GetLastError() })
    };
    shared.render_ecoqos.store(outcome, Ordering::Release);
}
#[cfg(test)]
mod tests;
