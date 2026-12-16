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
use utai_audio_device::{
    EndpointChoice, EndpointOutput, OutputControl, OutputFormat, endpoint::MtaGuard,
};
use utai_audio_engine::{
    project::{Clip, Project, Track},
    render::{self, RenderState},
    rt::{self, Shared},
};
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
#[ignore = "requires an active render endpoint at the local console; measures device allocation and clock for 60 s"]
fn device_sixty_seconds_without_allocation_and_clock() {
    let started = Instant::now();
    let _watchdog = DeviceWatchdog::new();
    // SAFETY: Reads a scalar system metric with no pointer inputs.
    assert_eq!(
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                windows_sys::Win32::UI::WindowsAndMessaging::SM_REMOTESESSION,
            )
        },
        0,
        "device allocation test requires the local console, not a remote session"
    );
    // The device log edge enables max_level_off, so this Trace logger observes
    // nothing in this build. The lint and static level keep real-time logging
    // out; this logger guards against the static level being dropped later.
    log::set_logger(&LOGGER).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let shared = Arc::new(Shared::default());
    shared.publish_transport(1, true);
    let _mta = MtaGuard::join().unwrap_or_else(|code| {
        panic!(
            "CoInitializeEx failed (HRESULT {})",
            utai_audio_device::hresult_text(code)
        )
    });
    let mut output = EndpointOutput::new(EndpointChoice::Default, shared.device.clone());
    let opened = output
        .open(OutputFormat {
            sample_rate: 48000,
            channels: 2,
            period_frames: 512,
        })
        .unwrap_or_else(|error| {
            panic!(
                "{} failed (HRESULT {})",
                error.step,
                utai_audio_device::hresult_text(error.hresult)
            )
        });
    let format = opened.format;
    let source_rate = if format.sample_rate == 44100 {
        48000
    } else {
        44100
    };
    let stream = render::StreamSpec {
        rate: format.sample_rate,
        channels: format.channels,
        mask: opened.channel_mask,
        buffer_frames: opened.buffer_frames,
        period_frames: format.period_frames,
    };
    let source = Arc::new(utai_audio_decode::Decoded {
        sample_rate: source_rate,
        channels: 2,
        frames: 2048,
        samples: vec![0.125; 4096],
    });
    let project = Arc::new(Project {
        revision: 1,
        sample_rate: source_rate,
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
        source_rate,
        output: Some(stream),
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
    let renderer = render::spawn(producer, state.clone(), shared.clone(), stop.clone()).unwrap();
    output.start().unwrap_or_else(|error| {
        panic!(
            "{} failed (HRESULT {})",
            error.step,
            utai_audio_device::hresult_text(error.hresult)
        )
    });
    let (tap, mut tap_receive) = rtrb::RingBuffer::new(source_rate as usize * 2 * 10);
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
    let warmup = Instant::now() + Duration::from_secs(3);
    while shared.heartbeat.load(Ordering::Relaxed) < 3 {
        assert!(
            Instant::now() < warmup,
            "device warmup deadline; failure HRESULT {}",
            utai_audio_device::hresult_text(shared.failure.load(Ordering::Acquire))
        );
        thread::sleep(Duration::from_millis(1));
    }
    let clock_start = qpc_hns();
    let first_frames = clock_frames(&shared);
    let start = Instant::now();
    let mut stale_before_seek = None;
    let mut stale_after_seek = None;
    let mut stale_before_pause = None;
    let mut seek = false;
    let mut pause = false;
    let mut play = false;
    let mut held = false;
    while start.elapsed() < Duration::from_secs(60) {
        let failure = shared.failure.load(Ordering::Acquire);
        assert_eq!(
            failure,
            0,
            "device failure HRESULT {}",
            utai_audio_device::hresult_text(failure)
        );
        let elapsed = start.elapsed();
        if !seek && elapsed >= Duration::from_secs(5) {
            let mut s = state.lock().unwrap();
            stale_before_seek = Some(shared.stale_dropped.load(Ordering::Relaxed));
            s.generation += 1;
            shared.publish_transport(s.generation, true);
            s.start = 100;
            seek = true;
        }
        if seek && stale_after_seek.is_none() && elapsed >= Duration::from_secs(6) {
            let after = shared.stale_dropped.load(Ordering::Relaxed);
            assert!(
                after > stale_before_seek.unwrap(),
                "seek must drop newly stale blocks"
            );
            stale_after_seek = Some(after);
        }
        if !pause && elapsed >= Duration::from_secs(10) {
            let mut s = state.lock().unwrap();
            s.generation += 1;
            stale_before_pause = Some(shared.stale_dropped.load(Ordering::Relaxed));
            shared.publish_transport(s.generation, false);
            s.playing = false;
            s.start = shared.position(s.generation - 1, 0);
            pause = true;
        }
        if !play && elapsed >= Duration::from_secs(11) {
            assert!(
                shared.stale_dropped.load(Ordering::Relaxed) > stale_before_pause.unwrap(),
                "pause must drop newly stale blocks"
            );
            let mut s = state.lock().unwrap();
            s.generation += 1;
            shared.publish_transport(s.generation, true);
            s.playing = true;
            play = true;
        }
        if !held && elapsed >= Duration::from_secs(15) {
            let _held = state.lock().unwrap();
            thread::sleep(Duration::from_millis(250));
            held = true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let clock_end = qpc_hns();
    let last_frames = clock_frames(&shared);
    output.stop().unwrap_or_else(|code| {
        panic!(
            "SetEvent failed (HRESULT {})",
            utai_audio_device::hresult_text(code)
        )
    });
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
    let heartbeat = shared.heartbeat.load(Ordering::Relaxed);
    let expected = (60.0 * f64::from(format.sample_rate) / format.period_frames as f64) * 0.9;
    eprintln!("heartbeat {heartbeat}, expected at least {expected:.3}");
    let measured =
        (last_frames - first_frames) as f64 / ((clock_end - clock_start) as f64 / 10_000_000.0);
    let error = (measured / f64::from(format.sample_rate) - 1.0).abs();
    eprintln!(
        "device clock: expected {} Hz, measured {measured:.6} Hz, error {:.6}%, B {}, P {}, channels {}",
        format.sample_rate,
        error * 100.0,
        stream.buffer_frames,
        stream.period_frames,
        stream.channels
    );
    assert_eq!(before, (0, 0));
    assert_eq!(after, (1, 1));
    assert!(
        shared.heartbeat.load(Ordering::Relaxed)
            >= ((60.0 * f64::from(format.sample_rate) / format.period_frames as f64) * 0.9) as u64
    );
    assert!(shared.blocks_written.load(Ordering::Relaxed) > 0);
    assert!(shared.stale_dropped.load(Ordering::Relaxed) > 0);
    assert!(shared.underruns.load(Ordering::Relaxed) > 0);
    assert!(tap_frames.load(Ordering::Relaxed) > 0);
    assert!(!shared.tap_broken.load(Ordering::Acquire));
    assert!(shared.frames_written.load(Ordering::Relaxed) > 0);
    assert!(
        shared.released_frames.load(Ordering::Relaxed)
            <= shared.pushed_frames.load(Ordering::Relaxed) + 3 * 512
    );
    assert!(
        error <= 0.002,
        "device consumption differs from the stream rate by more than 0.2%"
    );
    assert_eq!(
        shared.failure.load(Ordering::Acquire),
        0,
        "device failure HRESULT {}",
        utai_audio_device::hresult_text(shared.failure.load(Ordering::Acquire))
    );
    eprintln!(
        "allocation acceptance duration: {:.3} s",
        started.elapsed().as_secs_f64()
    );
}

fn join_deadline<T>(thread: &thread::JoinHandle<T>, name: &str) {
    let until = Instant::now() + Duration::from_secs(2);
    while !thread.is_finished() && Instant::now() < until {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(thread.is_finished(), "{name} thread exceeded join deadline");
}

fn clock_frames(shared: &Shared) -> i128 {
    i128::from(shared.frames_written.load(Ordering::Relaxed))
        - i128::from(shared.device.padding.load(Ordering::Relaxed))
}
fn qpc_hns() -> u64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let mut counter = 0;
    let mut frequency = 0;
    // SAFETY: The counter output points to a live integer.
    assert_ne!(
        unsafe { QueryPerformanceCounter(&mut counter) },
        0,
        "QueryPerformanceCounter failed: {}",
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    );
    // SAFETY: The frequency output points to a live integer.
    assert_ne!(
        unsafe { QueryPerformanceFrequency(&mut frequency) },
        0,
        "QueryPerformanceFrequency failed: {}",
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    );
    (10_000_000_u128 * counter as u128 / frequency as u128) as u64
}
struct DeviceWatchdog {
    done: Option<std::sync::mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl DeviceWatchdog {
    fn new() -> Self {
        let (done, wait) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            if wait.recv_timeout(Duration::from_secs(90))
                == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            {
                eprintln!("device allocation test exceeded its 90 s watchdog");
                std::process::exit(1);
            }
        });
        Self {
            done: Some(done),
            thread: Some(thread),
        }
    }
}
impl Drop for DeviceWatchdog {
    fn drop(&mut self) {
        self.done.take();
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}
