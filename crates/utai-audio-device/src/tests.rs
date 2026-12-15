// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::{
    thread,
    time::{Duration, Instant},
};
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
