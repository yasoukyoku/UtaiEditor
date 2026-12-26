// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use utai_audio_device::{NullOutput, OutputControl, OutputFormat};
use utai_audio_engine::{
    project::{Clip, Project, Track},
    render::{self, RenderState},
    rt::{self, Shared},
};
/// For everything that has to happen, however busy the machine is. Only a test that hangs gets there.
const HANG: Duration = Duration::from_secs(60);

thread_local! {static FLAG:Cell<bool>=const{Cell::new(false)};}
static ALLOCS: AtomicU64 = AtomicU64::new(0);
static FREES: AtomicU64 = AtomicU64::new(0);
struct Counting;
fn count(counter: &AtomicU64) {
    if FLAG.try_with(Cell::get).unwrap_or(false) {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}
// SAFETY: Each operation forwards the unchanged allocation and layout to System.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(&ALLOCS); // SAFETY: Forwarding the caller's valid layout.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(&ALLOCS); // SAFETY: Forwarding the caller's valid layout.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        count(&FREES); // SAFETY: Forwarding the allocation and original layout.
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(&ALLOCS);
        count(&FREES); // SAFETY: Forwarding the allocation, original layout and requested size.
        unsafe { System.realloc(p, layout, size) }
    }
}
#[global_allocator]
static GLOBAL: Counting = Counting;
struct TraceLogger;
impl log::Log for TraceLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, _: &log::Record<'_>) {}
    fn flush(&self) {}
}
static LOGGER: TraceLogger = TraceLogger;
#[test]
fn sixty_seconds_have_no_realtime_allocations_or_frees() {
    let started = Instant::now();
    let _watchdog = AllocationWatchdog::new();
    // As in the program. It must cost the real-time thread nothing while no crash happens.
    utai_crash::start(utai_crash::Start { socket: None });
    // The device log edge enables max_level_off, so this Trace logger observes
    // nothing in this build. The lint and static level keep real-time logging
    // out; this logger guards against the static level being dropped later.
    log::set_logger(&LOGGER).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    let source = Arc::new(utai_audio_decode::Decoded {
        sample_rate: 44100,
        channels: 2,
        frames: 2048,
        samples: vec![0.125; 4096],
    });
    let project = Arc::new(Project {
        revision: 1,
        sample_rate: 44100,
        tracks: vec![Track {
            id: "track".into(),
            gain: 1.0,
            pan: [1.0; 2],
            mute: false,
            clips: vec![Clip {
                id: "clip".into(),
                source,
                source_start: 0,
                start: 0,
                length: 2048,
                gain: 1.0,
                fade_in: 0,
                fade_out: 0,
            }],
        }],
    });
    let state = Arc::new(Mutex::new(RenderState {
        generation: 1,
        playing: true,
        start: 0,
        loop_range: Some(utai_protocol::types::Loop {
            enabled: true,
            start_frame: 0,
            end_frame: 2048,
        }),
        project: Some(project),
        source_rate: 44100,
        output: Some(render::StreamSpec {
            rate: 48000,
            channels: 2,
            mask: 3,
            buffer_frames: 512,
            period_frames: 512,
        }),
    }));
    let stop = Arc::new(AtomicBool::new(false));
    let (mut producer, consumer) = render::ring();
    // Deliberately queued old blocks establish the stale-drop positive case.
    for _ in 0..3 {
        producer
            .push(rt::Block {
                generation: 0,
                frames: 512,
                ..rt::Block::default()
            })
            .ok()
            .unwrap();
    }
    shared.pushed_frames.fetch_add(3 * 512, Ordering::Relaxed);
    let renderer = render::spawn(producer, state.clone(), shared.clone(), stop.clone()).unwrap();
    let mut output = NullOutput::default();
    let opened = output
        .open(OutputFormat {
            sample_rate: 48000,
            channels: 2,
            period_frames: 512,
        })
        .unwrap();
    output.start().unwrap();
    let (tap, mut tap_receive) = rtrb::RingBuffer::new(44100 * 2 * 10);
    shared.tap_active.store(true, Ordering::Release);
    let tap_frames = Arc::new(AtomicU64::new(0));
    let received = tap_frames.clone();
    let tap_done = Arc::new(AtomicBool::new(false));
    let drain_done = tap_done.clone();
    let drain = thread::spawn(move || {
        let mut samples = [0.0; 1024];
        loop {
            let (filled, _) = tap_receive.pop_partial_slice(&mut samples);
            received.fetch_add((filled.len() / 2) as u64, Ordering::Relaxed);
            if filled.is_empty() {
                if drain_done.load(Ordering::Acquire) {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
        }
    });
    let reading = shared.clone();
    let realtime = thread::spawn(move || {
        FLAG.set(true);
        let returned = rt::run(
            opened.realtime,
            consumer,
            &reading,
            Some(tap),
            opened.format,
        );
        let before = (
            ALLOCS.load(Ordering::Relaxed),
            FREES.load(Ordering::Relaxed),
        );
        let positive = std::hint::black_box(vec![0_u8; 128]);
        std::hint::black_box(&positive);
        drop(positive);
        let after = (
            ALLOCS.load(Ordering::Relaxed),
            FREES.load(Ordering::Relaxed),
        );
        FLAG.set(false);
        (returned, before, after)
    });
    let start = Instant::now();
    let mut stale_before_seek = None;
    let mut stale_after_seek = None;
    let mut stale_before_pause = None;
    let mut seek = None;
    let mut pause = None;
    let mut play = false;
    let mut held = false;
    while start.elapsed() < Duration::from_secs(60) {
        let elapsed = start.elapsed();
        if seek.is_none() && elapsed >= Duration::from_secs(5) {
            let mut s = wait_for_block(&state, &shared);
            stale_before_seek = Some(shared.stale_dropped.load(Ordering::Relaxed));
            s.generation += 1;
            shared.publish_transport(s.generation, true);
            seek = Some(Instant::now());
            s.start = 100;
        }
        if stale_after_seek.is_none()
            && seek.is_some_and(|published: Instant| published.elapsed() >= Duration::from_secs(1))
        {
            let after = shared.stale_dropped.load(Ordering::Relaxed);
            assert!(
                after > stale_before_seek.unwrap(),
                "seek must drop newly stale blocks; ring fill {} frames",
                ring_fill(&shared)
            );
            stale_after_seek = Some(after);
        }
        if pause.is_none() && stale_after_seek.is_some() && elapsed >= Duration::from_secs(10) {
            let mut s = wait_for_block(&state, &shared);
            s.generation += 1;
            stale_before_pause = Some(shared.stale_dropped.load(Ordering::Relaxed));
            shared.publish_transport(s.generation, false);
            pause = Some(Instant::now());
            s.playing = false;
            s.start = shared.position(s.generation - 1, 0);
        }
        if !play
            && pause.is_some_and(|published: Instant| published.elapsed() >= Duration::from_secs(1))
        {
            assert!(
                shared.stale_dropped.load(Ordering::Relaxed) > stale_before_pause.unwrap(),
                "pause must drop newly stale blocks; ring fill {} frames",
                ring_fill(&shared)
            );
            let mut s = state.lock().unwrap();
            s.generation += 1;
            shared.publish_transport(s.generation, true);
            s.playing = true;
            play = true;
        }
        if !held && play && elapsed >= Duration::from_secs(15) {
            let _held = state.lock().unwrap();
            thread::sleep(Duration::from_millis(250));
            held = true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    output.stop().unwrap();
    join_deadline(&realtime, "real-time");
    let (returned, before, after) = realtime.join().unwrap();
    stop.store(true, Ordering::Release);
    join_deadline(&renderer, "render");
    renderer.join().unwrap();
    tap_done.store(true, Ordering::Release);
    join_deadline(&drain, "tap drain");
    drain.join().unwrap();
    drop(returned);
    output.close();
    assert_eq!(before, (0, 0));
    assert_eq!(after, (1, 1));
    assert!(shared.heartbeat.load(Ordering::Relaxed) >= ((60.0 * 48000.0 / 512.0) * 0.9) as u64);
    assert!(shared.blocks_written.load(Ordering::Relaxed) > 0);
    assert!(shared.stale_dropped.load(Ordering::Relaxed) > 0);
    assert!(shared.underruns.load(Ordering::Relaxed) > 0);
    assert!(tap_frames.load(Ordering::Relaxed) > 0);
    assert!(!shared.tap_broken.load(Ordering::Acquire));
    assert!(shared.frames_written.load(Ordering::Relaxed) > 0);
    assert!(
        shared.released_frames.load(Ordering::Relaxed)
            <= shared.pushed_frames.load(Ordering::Relaxed)
    );
    eprintln!(
        "allocation acceptance duration: {:.3} s",
        started.elapsed().as_secs_f64()
    );
}

fn ring_fill(shared: &Shared) -> u64 {
    shared
        .pushed_frames
        .load(Ordering::Relaxed)
        .saturating_sub(shared.released_frames.load(Ordering::Relaxed))
}
fn wait_for_block<'a>(
    state: &'a Mutex<RenderState>,
    shared: &Shared,
) -> std::sync::MutexGuard<'a, RenderState> {
    let until = Instant::now() + HANG;
    loop {
        let snapshot = state.lock().unwrap();
        if ring_fill(shared) >= rt::BLOCK_FRAMES as u64 {
            return snapshot;
        }
        drop(snapshot);
        assert!(
            Instant::now() < until,
            "ring fill deadline; ring fill {} frames",
            ring_fill(shared)
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn join_deadline<T>(thread: &thread::JoinHandle<T>, name: &str) {
    let until = Instant::now() + HANG;
    while !thread.is_finished() && Instant::now() < until {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(thread.is_finished(), "{name} thread exceeded join deadline");
}
struct AllocationWatchdog {
    done: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl AllocationWatchdog {
    fn new() -> Self {
        let (done, wait) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            if wait.recv_timeout(Duration::from_secs(90))
                == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            {
                eprintln!("allocation test exceeded its 90 s watchdog");
                std::process::exit(1);
            }
        });
        Self {
            done: Some(done),
            thread: Some(thread),
        }
    }
}
impl Drop for AllocationWatchdog {
    fn drop(&mut self) {
        self.done.take();
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}
