// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_audio_device::{
    Detail, EndpointChoice, EndpointOutput, Opened, OutputControl, OutputFormat,
    endpoint::MtaGuard,
    hresult_text,
    rt::{DeviceStats, RealtimeOutput, WaitResult, endpoint::EndpointRealtime},
};
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode, WasapiError, WaveFormat};
use windows_sys::Win32::{
    System::{
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        Threading::{GetCurrentProcess, GetProcessHandleCount},
    },
    UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION},
};
const REQUEST: OutputFormat = OutputFormat {
    sample_rate: 48000,
    channels: 2,
    period_frames: 512,
};
const NO_LOSS: &str = "No output loss arrived within 60 s. A device disabled only in Windows sound settings can keep a running stream playing; unplug it or disable it in Device Manager.";
struct Watchdog {
    done: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Watchdog {
    fn new() -> Self {
        let (done, wait) = mpsc::channel();
        let thread = thread::spawn(move || {
            if wait.recv_timeout(Duration::from_secs(90)) == Err(mpsc::RecvTimeoutError::Timeout) {
                eprintln!("device test exceeded its 90 s watchdog");
                std::process::exit(1);
            }
        });
        Self {
            done: Some(done),
            thread: Some(thread),
        }
    }
}
impl Drop for Watchdog {
    fn drop(&mut self) {
        self.done.take();
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}
fn local_console() {
    // SAFETY: Reads a scalar system metric without pointer inputs.
    assert_eq!(
        unsafe { GetSystemMetrics(SM_REMOTESESSION) },
        0,
        "device test requires a local console, not a remote session"
    );
}
fn mta() -> MtaGuard {
    MtaGuard::join()
        .unwrap_or_else(|c| panic!("CoInitializeEx failed (HRESULT {})", hresult_text(c)))
}
fn must<T>(call: &str, result: Result<T, WasapiError>) -> T {
    result.unwrap_or_else(|e| {
        let code = match e {
            WasapiError::Windows(e) => e.code().0 as u32,
            _ => 0x80004005,
        };
        panic!("{call} failed (HRESULT {})", hresult_text(code));
    })
}
fn open(output: &mut EndpointOutput) -> Opened<EndpointRealtime> {
    output
        .open(REQUEST)
        .unwrap_or_else(|e| panic!("{} failed (HRESULT {})", e.step, hresult_text(e.hresult)))
}
fn start(output: &mut EndpointOutput) {
    output
        .start()
        .unwrap_or_else(|e| panic!("{} failed (HRESULT {})", e.step, hresult_text(e.hresult)));
}
fn stop(output: &mut EndpointOutput) {
    output
        .stop()
        .unwrap_or_else(|c| panic!("SetEvent failed (HRESULT {})", hresult_text(c)));
}
fn join<T>(t: thread::JoinHandle<T>) -> T {
    let until = Instant::now() + Duration::from_secs(3);
    while !t.is_finished() {
        assert!(Instant::now() < until, "device thread join deadline");
        thread::sleep(Duration::from_millis(1));
    }
    t.join().unwrap()
}
fn qpc_hns() -> u64 {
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
fn handles() -> u32 {
    let mut count = 0;
    // SAFETY: This process pseudo-handle needs no close.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: A live process and aligned output integer.
    assert_ne!(
        unsafe { GetProcessHandleCount(process, &mut count) },
        0,
        "GetProcessHandleCount failed: {}",
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    );
    count
}
fn endpoint_id(opened: &Opened<EndpointRealtime>) -> String {
    match opened
        .details
        .iter()
        .find(|(k, _)| *k == "endpointId")
        .map(|(_, v)| v)
    {
        Some(Detail::Text(id)) if !id.is_empty() && !id.starts_with("unknown (") => id.clone(),
        _ => panic!("the opened endpoint could not report its id"),
    }
}
fn silence_loop(
    mut half: EndpointRealtime,
    channels: u16,
    limit: Duration,
    one_write: bool,
) -> (EndpointRealtime, Option<(u32, u64)>, u64) {
    let mut failure = half.enter_thread().err().map(|c| (c, qpc_hns()));
    let until = Instant::now() + limit;
    let samples = [0.0_f32; 512 * 8];
    let mut written = 0;
    while failure.is_none() && Instant::now() < until && (!one_write || written == 0) {
        let mut frames = match half.wait() {
            WaitResult::Frames(n) => n,
            WaitResult::Stopped => break,
            WaitResult::Failed(c) => {
                failure = Some((c, qpc_hns()));
                break;
            }
        };
        while frames > 0 {
            let n = frames.min(512);
            if let Err(c) = half.write(&samples[..n * usize::from(channels)]) {
                failure = Some((c, qpc_hns()));
                break;
            }
            frames -= n;
            written += n as u64;
        }
    }
    half.leave_thread();
    (half, failure, written)
}
#[test]
#[ignore = "requires an active render endpoint at the local console; opens and starts a device"]
fn endpoint_open_details_and_fifty_cycles() {
    local_console();
    let _watchdog = Watchdog::new();
    let _mta = mta();
    let stats = Arc::new(DeviceStats::default());
    let mut output = EndpointOutput::new(EndpointChoice::Default, stats);
    let opened = open(&mut output);
    for key in [
        "endpointId",
        "friendlyName",
        "formFactor",
        "bus",
        "bluetooth",
        "driverProvider",
        "driverVersion",
        "mixFormat",
        "streamFormat",
        "streamFlags",
        "fallback",
        "category",
        "defaultPeriodHns",
        "minimumPeriodHns",
        "streamLatencyHns",
        "rawSupported",
        "effects",
        "spatialMaxDynamicObjects",
        "backend",
        "windowsBuild",
    ] {
        let value = opened
            .details
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .unwrap_or_else(|| panic!("missing probe {key}"));
        if let Detail::Text(text) = value {
            assert!(!text.is_empty(), "empty probe {key}");
        }
    }
    for key in ["driverProvider", "driverVersion"] {
        let found = opened
            .details
            .iter()
            .any(|(k, v)| *k == key && matches!(v,Detail::Text(s) if !s.starts_with("unknown (")));
        eprintln!("{key} found in endpoint store: {found}");
    }
    eprintln!(
        "stream rate {}, channels {}, B {}, P {}",
        opened.format.sample_rate,
        opened.format.channels,
        opened.buffer_frames,
        opened.format.period_frames
    );
    drop(opened.realtime);
    output.close();
    let before = handles();
    let mut minimum_written = u64::MAX;
    for _ in 0..50 {
        let opened = open(&mut output);
        let channels = opened.format.channels;
        start(&mut output);
        let t = thread::spawn(move || {
            silence_loop(opened.realtime, channels, Duration::from_secs(1), true)
        });
        let (half, failure, written) = join(t);
        stop(&mut output);
        drop(half);
        output.close();
        minimum_written = minimum_written.min(written);
        assert!(
            failure.is_none(),
            "device loop failed: {}",
            hresult_text(failure.map_or(0, |v| v.0))
        );
    }
    let after = handles();
    eprintln!("minimum frames written per cycle: {minimum_written}");
    assert!(
        minimum_written > 0,
        "every cycle must write frames within 1 s"
    );
    eprintln!("process handles before {before}, after {after}");
    assert!(after <= before + 16);
}
struct Frame {
    at: u64,
    received: u64,
    level: f32,
    timestamp_error: bool,
}
#[test]
#[ignore = "requires a quiet active render endpoint at the local console and WASAPI loopback capture"]
fn endpoint_stop_tail_by_loopback() {
    local_console();
    let _watchdog = Watchdog::new();
    let _mta = mta();
    let stats = Arc::new(DeviceStats::default());
    let mut output = EndpointOutput::new(EndpointChoice::Default, stats.clone());
    let opened = open(&mut output);
    let id = endpoint_id(&opened);
    let format = opened.format;
    let mask = opened.channel_mask;
    let buffer = opened.buffer_frames;
    let capture_done = Arc::new(AtomicBool::new(false));
    let finished = capture_done.clone();
    let tone_seen = Arc::new(AtomicBool::new(false));
    let seen = tone_seen.clone();
    let (ready, wait) = mpsc::channel();
    let capture = thread::spawn(move || {
        let _mta = mta();
        let enumerator = must("DeviceEnumerator::new", DeviceEnumerator::new());
        let device = must("get_device", enumerator.get_device(&id));
        assert_eq!(
            must("get_state", device.get_state()),
            wasapi::DeviceState::Active,
            "loopback endpoint is not active"
        );
        let mut client = must("get_iaudioclient", device.get_iaudioclient());
        let wave = WaveFormat::new(
            32,
            32,
            SampleType::Float,
            format.sample_rate as usize,
            usize::from(format.channels),
            Some(mask),
        );
        must(
            "loopback Initialize",
            client.initialize_client(
                &wave,
                Direction::Capture,
                StreamMode::EventsShared {
                    autoconvert: true,
                    buffer_duration_hns: 0,
                },
                None,
            ),
        );
        let _event = must("loopback event handle", client.set_get_eventhandle());
        let size = must("loopback buffer size", client.get_buffer_size());
        let capture = must("get_audiocaptureclient", client.get_audiocaptureclient());
        let mut bytes = vec![0_u8; size as usize * usize::from(format.channels) * 4];
        let mut frames = Vec::new();
        must("loopback Start", client.start_stream());
        ready.send(()).unwrap();
        while !finished.load(Ordering::Acquire) {
            if must("GetNextPacketSize", capture.get_next_packet_size()).unwrap_or(0) == 0 {
                thread::sleep(Duration::from_millis(1));
                continue;
            }
            let (count, info) = must(
                "loopback GetBuffer/ReleaseBuffer",
                capture.read_from_device(&mut bytes),
            );
            let received = qpc_hns();
            for (offset, frame) in bytes[..count as usize * usize::from(format.channels) * 4]
                .chunks_exact(usize::from(format.channels) * 4)
                .enumerate()
            {
                let level = frame
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|bytes| f32::from_le_bytes(*bytes).abs())
                    .fold(0.0_f32, f32::max);
                if level > 0.001 {
                    seen.store(true, Ordering::Release);
                }
                frames.push(Frame {
                    at: info.timestamp
                        + (offset as u64 * 10_000_000 / u64::from(format.sample_rate)),
                    received,
                    level,
                    timestamp_error: info.flags.timestamp_error,
                });
            }
        }
        must("loopback Stop", client.stop_stream());
        must("loopback Reset", client.reset_stream());
        frames
    });
    wait.recv_timeout(Duration::from_secs(5))
        .expect("loopback setup deadline");
    let silent = Arc::new(AtomicBool::new(false));
    let flag = silent.clone();
    let first_silent = Arc::new(AtomicU64::new(0));
    let first = first_silent.clone();
    let tone: Vec<f32> = (0..format.sample_rate as usize)
        .flat_map(|i| {
            let sample = (10_f64.powf(-6.0 / 20.0)
                * (std::f64::consts::TAU * 1000.0 * i as f64 / f64::from(format.sample_rate)).sin())
                as f32;
            (0..usize::from(format.channels)).map(move |ch| if ch < 2 { sample } else { 0.0 })
        })
        .collect();
    start(&mut output);
    let rendering = thread::spawn(move || {
        let mut half = opened.realtime;
        let mut failure = half.enter_thread().err();
        let mut cursor = 0;
        let zeros = [0.0_f32; 512 * 8];
        while failure.is_none() {
            let mut frames = match half.wait() {
                WaitResult::Stopped => break,
                WaitResult::Failed(c) => {
                    failure = Some(c);
                    break;
                }
                WaitResult::Frames(n) => n,
            };
            while frames > 0 {
                let n = frames.min(512).min(format.sample_rate as usize - cursor);
                let channels = usize::from(format.channels);
                let samples = if flag.load(Ordering::Acquire) {
                    let _ =
                        first.compare_exchange(0, qpc_hns(), Ordering::Relaxed, Ordering::Relaxed);
                    &zeros[..n * channels]
                } else {
                    &tone[cursor * channels..(cursor + n) * channels]
                };
                if let Err(c) = half.write(samples) {
                    failure = Some(c);
                    break;
                }
                frames -= n;
                cursor = (cursor + n) % format.sample_rate as usize;
            }
        }
        half.leave_thread();
        (half, tone, failure)
    });
    let until = Instant::now() + Duration::from_secs(5);
    while !tone_seen.load(Ordering::Acquire) {
        assert!(
            Instant::now() < until,
            "loopback tone did not exceed -60 dBFS"
        );
        thread::sleep(Duration::from_millis(1));
    }
    thread::sleep(Duration::from_millis(200));
    let padding = stats.padding.load(Ordering::Relaxed);
    let flag_at = qpc_hns();
    silent.store(true, Ordering::Release);
    thread::sleep(Duration::from_secs_f64(
        (buffer + 512) as f64 / f64::from(format.sample_rate) + 0.6,
    ));
    capture_done.store(true, Ordering::Release);
    stop(&mut output);
    let (half, tone, failure) = join(rendering);
    drop(half);
    drop(tone);
    output.close();
    let frames = join(capture);
    let post_flag: Vec<_> = frames.iter().filter(|f| f.at >= flag_at).collect();
    eprintln!(
        "captured frames {}, post-flag frames {}, post-flag peak {}, last level {:?}",
        frames.len(),
        post_flag.len(),
        post_flag.iter().map(|f| f.level).fold(0.0_f32, f32::max),
        post_flag.last().map(|f| f.level)
    );
    assert!(
        failure.is_none(),
        "render failed: {}",
        hresult_text(failure.unwrap_or(0))
    );
    assert!(frames.iter().any(|f| f.at < flag_at && f.level > 0.001));
    assert!(
        frames.last().is_some_and(|f| f.at >= flag_at + 5_000_000),
        "capture ended less than 500 ms after the flag"
    );
    assert!(
        !frames
            .iter()
            .any(|f| f.received >= flag_at && f.timestamp_error),
        "loopback packet has timestamp_error after the flag"
    );
    let after = frames
        .iter()
        .position(|f| f.at >= flag_at)
        .expect("captured post-flag frames");
    let stable = frames
        .iter()
        .enumerate()
        .skip(after)
        .filter(|(_, f)| f.level >= 0.001)
        .map(|(i, _)| i + 1)
        .next_back()
        .unwrap_or(after);
    assert!(
        stable < frames.len(),
        "capture never settled below -60 dBFS"
    );
    let tail = frames[stable].at.saturating_sub(flag_at) as f64 / 10_000_000.0;
    let received_tail = frames[stable].received.saturating_sub(flag_at) as f64 / 10_000_000.0;
    let first = first_silent.load(Ordering::Relaxed);
    assert!(first >= flag_at);
    let bound = (buffer + 512) as f64 / f64::from(format.sample_rate) + 0.050;
    eprintln!(
        "B {buffer}, P {}, padding at flag {padding}, first silent write {:.3} ms, timestamp tail {:.3} ms, received-packet tail {:.3} ms, bound {:.3} ms",
        format.period_frames,
        (first - flag_at) as f64 / 10000.0,
        tail * 1000.0,
        received_tail * 1000.0,
        bound * 1000.0
    );
    assert!(
        tail <= bound,
        "measured stop tail exceeds the tolerance derived from the buffer and the rate"
    );
}
#[test]
#[ignore = "manual loss drill: requires the owner at the local console to unplug or disable the default output in Device Manager"]
fn endpoint_loss_detected_within_one_second() {
    local_console();
    let _watchdog = Watchdog::new();
    let _mta = mta();
    let mut output = EndpointOutput::new(EndpointChoice::Default, Arc::new(DeviceStats::default()));
    let opened = open(&mut output);
    let id = endpoint_id(&opened);
    let channels = opened.format.channels;
    let left = Arc::new(AtomicU64::new(0));
    let state_left = left.clone();
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    let (ready, wait) = mpsc::channel();
    let monitor = thread::spawn(move || {
        let _mta = mta();
        let enumerator = must("DeviceEnumerator::new", DeviceEnumerator::new());
        let device = must("get_device", enumerator.get_device(&id));
        assert_eq!(
            must("get_state", device.get_state()),
            wasapi::DeviceState::Active,
            "the default render endpoint is not active"
        );
        ready.send(()).unwrap();
        while !finished.load(Ordering::Acquire) {
            if !matches!(device.get_state(), Ok(wasapi::DeviceState::Active)) {
                let _ =
                    state_left.compare_exchange(0, qpc_hns(), Ordering::Relaxed, Ordering::Relaxed);
            }
            thread::sleep(Duration::from_millis(10));
        }
        let until = Instant::now() + Duration::from_secs(1);
        while state_left.load(Ordering::Relaxed) == 0 {
            if !matches!(device.get_state(), Ok(wasapi::DeviceState::Active)) {
                state_left.store(qpc_hns(), Ordering::Relaxed);
                break;
            }
            if Instant::now() >= until {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        state_left.load(Ordering::Relaxed) == 0
    });
    wait.recv_timeout(Duration::from_secs(5))
        .expect("endpoint monitor setup deadline");
    let began = qpc_hns();
    start(&mut output);
    let rendering = thread::spawn(move || {
        silence_loop(opened.realtime, channels, Duration::from_secs(65), false)
    });
    eprintln!("unplug the output device now, or disable it in Device Manager");
    let until = Instant::now() + Duration::from_secs(60);
    let mut stuck = false;
    while !rendering.is_finished() && Instant::now() < until {
        let changed = left.load(Ordering::Relaxed);
        if changed != 0 && qpc_hns().saturating_sub(changed) > 50_000_000 {
            stuck = true;
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    let no_loss = !rendering.is_finished();
    stop(&mut output);
    let (half, failure, _) = join(rendering);
    drop(half);
    output.close();
    done.store(true, Ordering::Release);
    let still_active = join(monitor);
    eprintln!("plug the output device in again, or enable it again in Device Manager");
    assert!(
        !stuck,
        "endpoint left Active but the stream kept running for 5 s"
    );
    assert!(!no_loss, "{NO_LOSS}");
    let (code, failed) = failure.expect(NO_LOSS);
    let changed = left.load(Ordering::Relaxed);
    eprintln!(
        "output failed after {:.3} s, HRESULT {}",
        failed.saturating_sub(began) as f64 / 10_000_000.0,
        hresult_text(code)
    );
    if changed != 0 {
        if failed >= changed {
            eprintln!(
                "endpoint left Active after {:.3} s; output failure followed after {:.3} ms",
                changed.saturating_sub(began) as f64 / 10_000_000.0,
                (failed - changed) as f64 / 10000.0
            );
            assert!(failed - changed <= 10_000_000);
        } else {
            eprintln!(
                "endpoint left Active after {:.3} s; output failure came first by {:.3} ms",
                changed.saturating_sub(began) as f64 / 10_000_000.0,
                (changed - failed) as f64 / 10000.0
            );
        }
    } else {
        eprintln!("the output failed before a non-Active endpoint state was observed");
        assert!(
            !still_active,
            "the endpoint is still Active after the stream failure"
        );
    }
}
