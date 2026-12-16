// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use rt::{
    DeviceStats,
    endpoint::{DeviceCalls, EMPTY_SLICES, EndpointRealtime, WAIT_SLICE_MS, Wake},
};
use std::{
    collections::VecDeque,
    sync::{Mutex, atomic::Ordering},
};
use std::{
    thread,
    time::{Duration, Instant},
};
#[derive(Default)]
struct Script {
    wakes: VecDeque<Wake>,
    paddings: VecDeque<Result<u32, u32>>,
    calls: Vec<String>,
    bytes: Vec<u8>,
    get_error: Option<u32>,
    release_error: Option<u32>,
    enter_error: Option<u32>,
}
struct FakeCalls(Arc<Mutex<Script>>);
// SAFETY: The fake reserves frames * 2 * 4 writable bytes on acquisition and
// no script operation changes the allocation before release.
unsafe impl DeviceCalls for FakeCalls {
    fn enter(&mut self, _: &DeviceStats) -> Result<(), u32> {
        let mut s = self.0.lock().unwrap();
        s.calls.push("enter".into());
        s.enter_error.map_or(Ok(()), Err)
    }
    fn leave(&mut self) {
        self.0.lock().unwrap().calls.push("leave".into());
    }
    fn wait(&mut self, timeout: u32) -> Wake {
        let mut s = self.0.lock().unwrap();
        s.calls.push(format!("wait {timeout}"));
        s.wakes.pop_front().expect("script wake")
    }
    fn padding(&mut self) -> Result<u32, u32> {
        let mut s = self.0.lock().unwrap();
        s.calls.push("padding".into());
        s.paddings.pop_front().expect("script padding")
    }
    fn get_buffer(&mut self, frames: u32) -> Result<*mut u8, u32> {
        let mut s = self.0.lock().unwrap();
        s.calls.push(format!("get {frames}"));
        if let Some(error) = s.get_error {
            return Err(error);
        }
        s.bytes.resize(frames as usize * 2 * 4 + 4, 0xaa);
        Ok(s.bytes.as_mut_ptr())
    }
    fn release_buffer(&mut self, frames: u32) -> Result<(), u32> {
        let mut s = self.0.lock().unwrap();
        s.calls.push(format!("release {frames}"));
        s.release_error.map_or(Ok(()), Err)
    }
}
fn endpoint_fake(
    script: Script,
) -> (
    EndpointRealtime<FakeCalls>,
    Arc<Mutex<Script>>,
    Arc<DeviceStats>,
) {
    let script = Arc::new(Mutex::new(script));
    let stats = Arc::new(DeviceStats::default());
    (
        EndpointRealtime::new(FakeCalls(script.clone()), 512, 2, stats.clone()),
        script,
        stats,
    )
}
#[test]
fn endpoint_events_padding_and_starvation() {
    let (mut half, _, stats) = endpoint_fake(Script {
        wakes: [Wake::Event, Wake::Event].into(),
        paddings: [Ok(512), Ok(12)].into(),
        ..Script::default()
    });
    assert_eq!(half.wait(), WaitResult::Frames(500));
    assert_eq!(stats.starvation.load(Ordering::Relaxed), 0);
    let (mut half, script, stats) = endpoint_fake(Script {
        wakes: [Wake::Event, Wake::Event, Wake::Event].into(),
        paddings: [Ok(12), Ok(512), Ok(0)].into(),
        ..Script::default()
    });
    assert_eq!(half.wait(), WaitResult::Frames(500));
    assert_eq!(stats.padding.load(Ordering::Relaxed), 12);
    assert_eq!(half.wait(), WaitResult::Frames(512));
    assert_eq!(stats.padding.load(Ordering::Relaxed), 0);
    assert_eq!(stats.starvation.load(Ordering::Relaxed), 1);
    assert_eq!(
        script.lock().unwrap().calls,
        [
            "wait 250", "padding", "wait 250", "padding", "wait 250", "padding"
        ]
    );
}
#[test]
fn endpoint_timeout_probes_reset_and_bound() {
    const { assert!(WAIT_SLICE_MS * EMPTY_SLICES <= 750) };
    let (mut half, _, _) = endpoint_fake(Script {
        wakes: [
            Wake::Timeout,
            Wake::Timeout,
            Wake::Event,
            Wake::Timeout,
            Wake::Timeout,
            Wake::Event,
        ]
        .into(),
        paddings: [Ok(0), Ok(0), Ok(512), Ok(0), Ok(0), Ok(12)].into(),
        ..Script::default()
    });
    assert_eq!(half.wait(), WaitResult::Frames(500));
    let (mut half, script, _) = endpoint_fake(Script {
        wakes: [
            Wake::Timeout,
            Wake::Timeout,
            Wake::Event,
            Wake::Timeout,
            Wake::Timeout,
            Wake::Timeout,
        ]
        .into(),
        paddings: [Ok(0), Ok(0), Ok(512), Ok(0), Ok(0), Ok(0)].into(),
        ..Script::default()
    });
    assert_eq!(half.wait(), WaitResult::Failed(0x800705B4));
    assert_eq!(script.lock().unwrap().wakes.len(), 0);
    assert_eq!(
        script
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|c| c.starts_with("wait"))
            .count(),
        6
    );
    assert!(
        script
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|c| !c.starts_with("wait") || c == &format!("wait {WAIT_SLICE_MS}"))
    );
    let (mut half, _, _) = endpoint_fake(Script {
        wakes: [Wake::Timeout].into(),
        paddings: [Err(0x88890004)].into(),
        ..Script::default()
    });
    assert_eq!(half.wait(), WaitResult::Failed(0x88890004));
}
#[test]
fn endpoint_stop_wait_failure_and_enter_failure() {
    let (mut half, script, _) = endpoint_fake(Script {
        wakes: [Wake::Stop, Wake::Failed(0x88890004)].into(),
        enter_error: Some(0x80070005),
        ..Script::default()
    });
    assert_eq!(half.enter_thread(), Err(0x80070005));
    assert_eq!(half.wait(), WaitResult::Stopped);
    assert_eq!(half.wait(), WaitResult::Failed(0x88890004));
    half.leave_thread();
    assert_eq!(
        script.lock().unwrap().calls,
        ["enter", "wait 250", "wait 250", "leave"]
    );
}
#[test]
fn endpoint_write_bytes_and_failures() {
    let (mut half, script, _) = endpoint_fake(Script::default());
    assert_eq!(half.write(&[]), Ok(()));
    assert_eq!(half.write(&[0.0]), Err(0x80070057));
    assert!(script.lock().unwrap().calls.is_empty());
    for failure in 0..3 {
        let samples = [-0.0_f32, 1.0, -1.0, f32::from_bits(1)];
        let (mut half, script, _) = endpoint_fake(Script {
            bytes: vec![0xaa; 20],
            get_error: (failure == 1).then_some(0x88890004),
            release_error: (failure == 2).then_some(0x80070005),
            ..Script::default()
        });
        let result = half.write(&samples);
        let s = script.lock().unwrap();
        if failure == 1 {
            assert_eq!(result, Err(0x88890004));
            assert_eq!(s.calls, ["get 2"]);
            assert_eq!(s.bytes, [0xaa; 20]);
        } else {
            assert_eq!(
                result,
                if failure == 2 {
                    Err(0x80070005)
                } else {
                    Ok(())
                }
            );
            assert_eq!(s.calls, ["get 2", "release 2"]);
            assert_eq!(
                s.bytes[..16],
                samples
                    .iter()
                    .flat_map(|v| v.to_ne_bytes())
                    .collect::<Vec<_>>()
            );
            assert_eq!(s.bytes[16..], [0xaa; 4]);
        }
    }
}
#[test]
fn hresults_masks_and_null_errors() {
    for (raw, converted, text) in [
        (0, 0, "0x00000000"),
        (87, 0x80070057, "0x80070057"),
        (1460, 0x800705B4, "0x800705B4"),
        (0x88890004, 0x88890004, "0x88890004"),
    ] {
        assert_eq!(rt::hresult_from_win32(raw), converted);
        assert_eq!(hresult_text(converted), text);
    }
    assert_eq!(hresult_text(87), "0x00000057");
    assert_eq!(hresult_text(1460), "0x000005B4");
    for (channels, mask) in [
        (0, 0),
        (1, 4),
        (2, 3),
        (3, 0),
        (4, 0x33),
        (5, 0),
        (6, 0x3f),
        (7, 0),
        (8, 0x63f),
        (9, 0),
    ] {
        assert_eq!(default_mask(channels), mask);
    }
    let mut output = NullOutput::default();
    assert_eq!(
        output
            .open(OutputFormat {
                sample_rate: 0,
                channels: 2,
                period_frames: 512
            })
            .err(),
        Some(OpenError {
            step: "null",
            hresult: 0x80070057
        })
    );
}
#[test]
fn mmcss_counts_only_a_complete_refusal_and_keeps_the_last_error() {
    use rt::endpoint::join_mmcss;
    let stats = DeviceStats::default();
    let handle = std::ptr::dangling_mut::<u8>().cast();
    for (answers, outcome, error, refusals) in [
        (vec![Ok(handle)], 1, 0, 0),
        (vec![Err(0x80070005), Ok(handle)], 2, 0x80070005, 0),
        (vec![Err(0x80070005), Err(0x800705B4)], 3, 0x800705B4, 1),
        (vec![Err(0x80070005), Err(0x800705B4)], 3, 0x800705B4, 2),
    ] {
        let mut answers: VecDeque<_> = answers.into();
        let mut names = Vec::new();
        let joined = join_mmcss(&stats, |name| {
            names.push(String::from_utf16(&name[..name.len() - 1]).unwrap());
            answers.pop_front().unwrap()
        });
        assert!(answers.is_empty());
        assert_eq!(joined.is_null(), outcome == 3);
        assert_eq!(stats.mmcss.load(Ordering::Acquire), outcome);
        assert_eq!(stats.mmcss_error.load(Ordering::Relaxed), error);
        assert_eq!(stats.mmcss_refusals.load(Ordering::Relaxed), refusals);
        assert_eq!(names[0], "Pro Audio");
        if names.len() == 2 {
            assert_eq!(names[1], "Audio");
        }
    }
}
#[test]
fn null_reports_its_actual_buffer_and_default_layout() {
    let mut output = NullOutput::default();
    let opened = output
        .open(OutputFormat {
            sample_rate: 48000,
            channels: 6,
            period_frames: 512,
        })
        .unwrap();
    assert_eq!(opened.channel_mask, 0x3f);
    assert_eq!(opened.buffer_frames, 512);
    assert!(opened.details.is_empty());
    drop(opened.realtime);
    output.close();
}
#[test]
fn null_paces_ten_seconds_against_absolute_deadlines() {
    let mut control = NullOutput::default();
    let format = OutputFormat {
        sample_rate: 48000,
        channels: 2,
        period_frames: 512,
    };
    let mut half = control.open(format).unwrap().realtime;
    control.start().unwrap();
    half.enter_thread().unwrap();
    let start = Instant::now();
    let mut frames = 0;
    let mut seconds = 0.0;
    let mut worst_lead = f64::NEG_INFINITY;
    while start.elapsed() < Duration::from_secs(10) {
        assert_eq!(half.wait(), WaitResult::Frames(512));
        frames += 512;
        seconds = start.elapsed().as_secs_f64();
        // Each period is due at an absolute deadline, so the output never runs ahead of the
        // clock by more than a period. A late wake of this thread only makes it look behind.
        worst_lead = worst_lead.max(f64::from(frames) - seconds * 48000.0);
        half.write(&[0.0; 1024]).unwrap();
    }
    assert!(
        worst_lead <= 512.0,
        "null output ran {worst_lead} frames ahead of the clock"
    );
    // Lag only counts in the cumulative result after the last wait: the deadlines let the
    // output catch up after any stall of this thread.
    let lag = seconds * 48000.0 - f64::from(frames);
    assert!(
        lag <= seconds * 480.0 + 512.0,
        "null output fell {lag} frames behind in {seconds} s"
    );
    half.leave_thread();
    control.stop().unwrap();
    drop(half);
    control.close();
}
#[test]
fn stop_wakes_a_wait_promptly_and_half_returns_to_control() {
    let mut control = NullOutput::default();
    let opened = control
        .open(OutputFormat {
            sample_rate: 8000,
            channels: 2,
            period_frames: 80000,
        })
        .unwrap();
    control.start().unwrap();
    let (entered, receive) = std::sync::mpsc::channel();
    let (finished, returned) = std::sync::mpsc::channel();
    let stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observing = stopped.clone();
    let thread = thread::spawn(move || {
        let mut half = opened.realtime;
        half.enter_thread().unwrap();
        entered.send(()).unwrap();
        let result = half.wait();
        assert!(
            observing.load(std::sync::atomic::Ordering::Acquire),
            "wait returned before stop was called"
        );
        half.leave_thread();
        finished.send(()).unwrap();
        (half, result)
    });
    receive.recv_timeout(Duration::from_secs(1)).unwrap();
    thread::sleep(Duration::from_millis(100));
    assert!(
        matches!(
            returned.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ),
        "wait must still be blocked"
    );
    let start = Instant::now();
    stopped.store(true, std::sync::atomic::Ordering::Release);
    control.stop().unwrap();
    returned
        .recv_timeout(Duration::from_millis(250))
        .expect("null stop wait deadline");
    let until = start + Duration::from_millis(250);
    while !thread.is_finished() && Instant::now() < until {
        thread::sleep(Duration::from_millis(1));
    }
    assert!(thread.is_finished(), "null stop thread join deadline");
    let (half, result) = thread.join().unwrap();
    assert_eq!(result, WaitResult::Stopped);
    assert!(start.elapsed() < Duration::from_millis(250));
    drop(half);
    control.close();
}
