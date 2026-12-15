// SPDX-License-Identifier: GPL-3.0-or-later
//! One control thread owns the output and joins its real-time half before release.
use crate::{
    config::OutputKind,
    rt::{self, Block},
    runtime::write_log,
    unwind,
};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_audio_device::{NullOutput, OutputControl, OutputFormat, rt::NullRealtime};
use utai_audio_wav::{Encoder, SampleFormat, Spec, WavWriter};
use utai_log::{Level, Logger};
pub const NULL_INITIAL_RATE: u32 = 48000;
pub const TAP_SECONDS: usize = 10;
enum Command {
    Rate(u32, mpsc::Sender<bool>),
    StartTap(u32, mpsc::Sender<bool>),
    FinishTap(mpsc::Sender<()>),
    Shutdown,
}
pub struct Control {
    send: mpsc::Sender<Command>,
    thread: Option<JoinHandle<()>>,
}
impl Control {
    pub fn start(
        kind: OutputKind,
        consumer: rtrb::Consumer<Block>,
        shared: Arc<rt::Shared>,
        log: Arc<Logger>,
        tap: Option<PathBuf>,
    ) -> std::io::Result<(Self, bool)> {
        let (send, receive) = mpsc::channel();
        let (ready, wait) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("audio control".into())
            .spawn(move || {
                unwind::outer(|| {
                    let mut host = Host {
                        kind,
                        output: NullOutput::default(),
                        running: None,
                        returned: None,
                        shared,
                        log,
                        tap_path: tap,
                        tap: None,
                        tap_used: false,
                        rate: NULL_INITIAL_RATE,
                        consumer: Some(consumer),
                    };
                    let open = host.open(NULL_INITIAL_RATE);
                    let _ = ready.send(open);
                    loop {
                        host.check_finished();
                        let command = match receive.recv_timeout(Duration::from_millis(10)) {
                            Ok(c) => c,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(_) => break,
                        };
                        match command {
                            Command::Rate(rate, answer) => {
                                host.finish_tap();
                                host.halt();
                                host.output.close();
                                let open = host.open(rate);
                                let _ = answer.send(open);
                            }
                            Command::StartTap(rate, answer) => {
                                let running = host.start_tap(rate);
                                let _ = answer.send(running);
                            }
                            Command::FinishTap(answer) => {
                                host.finish_tap();
                                let _ = answer.send(());
                            }
                            Command::Shutdown => break,
                        }
                    }
                    host.finish_tap();
                    host.halt();
                    host.output.close();
                })
            })?;
        let open = wait.recv().unwrap_or(false);
        Ok((
            Self {
                send,
                thread: Some(thread),
            },
            open,
        ))
    }
    pub fn rate(&self, rate: u32) -> bool {
        let (s, r) = mpsc::channel();
        let _ = self.send.send(Command::Rate(rate, s));
        r.recv().unwrap_or(false)
    }
    /// True when a real-time thread runs afterwards: starting the tap relaunches that thread.
    pub fn start_tap(&self, rate: u32) -> bool {
        let (s, r) = mpsc::channel();
        let _ = self.send.send(Command::StartTap(rate, s));
        r.recv().unwrap_or(false)
    }
    pub fn finish_tap(&self) {
        let (s, r) = mpsc::channel();
        let _ = self.send.send(Command::FinishTap(s));
        let _ = r.recv();
    }
    /// Waits at most `limit`; a late finish completes on control, before its shutdown.
    pub fn finish_tap_within(&self, limit: Duration) {
        let (s, r) = mpsc::channel();
        let _ = self.send.send(Command::FinishTap(s));
        let _ = r.recv_timeout(limit);
    }
    pub fn shutdown(&mut self) {
        self.shutdown_until(Instant::now() + Duration::from_millis(200));
    }
    pub fn shutdown_until(&mut self, deadline: Instant) {
        let _ = self.send.send(Command::Shutdown);
        if let Some(t) = self.thread.take() {
            crate::runtime::join_until(t, deadline);
        }
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        self.shutdown();
    }
}
struct Tap {
    done: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}
// Spawn drops its closure on the caller if it fails. Recover resources there;
// on success take() leaves an empty guard, whose Drop never sends on real-time.
struct Launch {
    returned: Option<rt::Returned<NullRealtime>>,
    recover: mpsc::SyncSender<rt::Returned<NullRealtime>>,
}
impl Launch {
    fn take(&mut self) -> rt::Returned<NullRealtime> {
        self.returned.take().expect("real-time handoff")
    }
}
impl Drop for Launch {
    fn drop(&mut self) {
        if let Some(returned) = self.returned.take() {
            let _ = self.recover.send(returned);
        }
    }
}
struct Host {
    kind: OutputKind,
    output: NullOutput,
    running: Option<JoinHandle<(rt::Returned<NullRealtime>, Launch)>>,
    returned: Option<rt::Returned<NullRealtime>>,
    consumer: Option<rtrb::Consumer<Block>>,
    shared: Arc<rt::Shared>,
    log: Arc<Logger>,
    rate: u32,
    tap_path: Option<PathBuf>,
    tap: Option<Tap>,
    tap_used: bool,
}
impl Host {
    fn check_finished(&mut self) {
        if self.running.as_ref().is_some_and(|t| t.is_finished()) {
            self.halt();
            if let Some(returned) = self.returned.take() {
                self.consumer = Some(returned.consumer);
            }
            self.output.close();
            write_log(
                &self.log,
                Level::Warn,
                "stream.failed",
                json!({"failureCode":self.shared.failure.load(Ordering::Acquire)}),
                None,
            );
        }
    }
    fn launch(&mut self, returned: rt::Returned<NullRealtime>) -> bool {
        let shared = self.shared.clone();
        let (recover, recovery) = mpsc::sync_channel(1);
        let mut launch = Launch {
            returned: Some(returned),
            recover,
        };
        // Cleared before the thread can store its own failure: the value then tells whether a
        // real-time thread runs, also after a relaunch that follows a failed one.
        self.shared.failure.store(0, Ordering::Release);
        match thread::Builder::new()
            .name("audio realtime".into())
            .spawn(move || {
                unwind::outer(|| {
                    let returned = launch.take();
                    let returned =
                        rt::run(returned.output, returned.consumer, &shared, returned.tap);
                    // Return even the empty guard: its channel drops only on control.
                    (returned, launch)
                })
            }) {
            Ok(thread) => {
                self.running = Some(thread);
                true
            }
            Err(error) => {
                let os_error = error.raw_os_error().unwrap_or(0);
                self.shared.failure.store(
                    u32::try_from(os_error)
                        .ok()
                        .filter(|&c| c != 0)
                        .unwrap_or(1),
                    Ordering::Release,
                );
                let _ = self.output.stop();
                // Spawn has dropped its closure when it returns, so the guard has sent by now or
                // never will; waiting could block control for ever.
                self.returned = recovery.try_recv().ok();
                let lost = self.returned.is_none();
                write_log(
                    &self.log,
                    Level::Warn,
                    "stream.failed",
                    json!({"os_error":os_error,"reason":error.to_string(),"resourcesLost":lost}),
                    Some("AUDIO_OUTPUT_UNAVAILABLE"),
                );
                false
            }
        }
    }
    fn halt(&mut self) {
        let _ = self.output.stop();
        if let Some(t) = self.running.take() {
            let (returned, launch) = t.join().expect("real-time thread outer boundary");
            self.returned = Some(returned);
            drop(launch);
        }
    }
    fn open(&mut self, rate: u32) -> bool {
        self.rate = rate;
        if let Some(returned) = self.returned.take() {
            self.consumer = Some(returned.consumer);
        }
        if matches!(self.kind, OutputKind::Default) {
            write_log(
                &self.log,
                Level::Warn,
                "stream.unavailable",
                json!({"kind":"default"}),
                Some("AUDIO_OUTPUT_UNAVAILABLE"),
            );
            return false;
        }
        let Some(consumer) = self.consumer.take() else {
            // A failed thread start lost the real-time half and the ring with it.
            write_log(
                &self.log,
                Level::Warn,
                "stream.unavailable",
                json!({"kind":"null","resourcesLost":true}),
                Some("AUDIO_OUTPUT_UNAVAILABLE"),
            );
            return false;
        };
        let format = OutputFormat {
            sample_rate: rate,
            channels: rt::CHANNELS as u16,
            period_frames: rt::BLOCK_FRAMES,
        };
        match self.output.open(format) {
            Ok(opened) => {
                if self.output.start().is_err() {
                    self.output.close();
                    self.consumer = Some(consumer);
                    return false;
                }
                if !self.launch(rt::Returned {
                    output: opened.realtime,
                    consumer,
                    tap: None,
                }) {
                    return false;
                }
                write_log(
                    &self.log,
                    Level::Info,
                    "stream.open",
                    json!({"kind":"null","sampleRateHz":rate,"channels":format.channels,"periodFrames":format.period_frames}),
                    None,
                );
                true
            }
            Err(code) => {
                self.consumer = Some(consumer);
                write_log(
                    &self.log,
                    Level::Warn,
                    "stream.unavailable",
                    json!({"failureCode":code}),
                    Some("AUDIO_OUTPUT_UNAVAILABLE"),
                );
                false
            }
        }
    }
    fn realtime_runs(&self) -> bool {
        self.running.as_ref().is_some_and(|t| !t.is_finished())
    }
    /// Answers whether a real-time thread runs afterwards.
    fn start_tap(&mut self, rate: u32) -> bool {
        if self.tap_used || self.tap_path.is_none() {
            return self.realtime_runs();
        }
        self.tap_used = true;
        self.halt();
        let spec = Spec {
            sample_rate: rate,
            channels: rt::CHANNELS as u16,
            format: SampleFormat::Float32,
        };
        let writer = WavWriter::create_streaming(self.tap_path.as_ref().expect("tap path"), spec);
        if let Ok(mut writer) = writer {
            let (producer, mut consumer) =
                rtrb::RingBuffer::<f32>::new(rate as usize * TAP_SECONDS * rt::CHANNELS);
            let done = Arc::new(AtomicBool::new(false));
            let stopped = done.clone();
            let shared = self.shared.clone();
            let log = self.log.clone();
            let thread = thread::Builder::new()
                .name("audio tap writer".into())
                .spawn(move || {
                    unwind::outer(|| {
                        let mut overflow_logged = false;
                        let mut samples = [0.0_f32; rt::BLOCK_FRAMES * rt::CHANNELS];
                        loop {
                            if shared.tap_broken.load(Ordering::Acquire) && !overflow_logged {
                                write_log(&log, Level::Warn, "tap.overflow", json!({}), None);
                                overflow_logged = true;
                            }
                            let (filled, _) = consumer.pop_partial_slice(&mut samples);
                            if !filled.is_empty() {
                                if writer.write_frames(filled).is_err() {
                                    shared.tap_broken.store(true, Ordering::Release);
                                    write_log(&log, Level::Warn, "tap.failed", json!({}), None);
                                    break;
                                }
                            } else {
                                if stopped.load(Ordering::Acquire) || overflow_logged {
                                    break;
                                }
                                thread::sleep(Duration::from_millis(1));
                            }
                        }
                        let _ = writer.finish();
                    })
                });
            match thread {
                Ok(thread) => {
                    self.tap = Some(Tap { done, thread });
                    self.shared.tap_active.store(true, Ordering::Release);
                    if let Some(returned) = self.returned.as_mut() {
                        returned.tap = Some(producer);
                    }
                }
                Err(error) => {
                    self.shared.tap_broken.store(true, Ordering::Release);
                    write_log(
                        &self.log,
                        Level::Warn,
                        "tap.failed",
                        json!({"os_error":error.raw_os_error().unwrap_or(0),"reason":error.to_string()}),
                        None,
                    );
                }
            }
        } else {
            write_log(&self.log, Level::Warn, "tap.failed", json!({}), None);
        }
        if !self.resume() {
            // The Play is refused, so this recording ends at once; later plays do not tap.
            self.end_tap();
            return false;
        }
        true
    }
    fn resume(&mut self) -> bool {
        match self.returned.take() {
            Some(returned) => {
                let _ = self.output.start();
                self.launch(returned)
            }
            None => false,
        }
    }
    /// Ends the recording while no real-time thread runs.
    fn end_tap(&mut self) {
        let Some(tap) = self.tap.take() else {
            return;
        };
        self.shared.tap_active.store(false, Ordering::Release);
        if let Some(returned) = self.returned.as_mut() {
            returned.tap = None;
        }
        tap.done.store(true, Ordering::Release);
        let _ = tap.thread.join();
    }
    fn finish_tap(&mut self) {
        if self.tap.is_none() {
            return;
        }
        self.halt();
        self.end_tap();
        self.resume();
    }
}
