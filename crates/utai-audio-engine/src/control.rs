// SPDX-License-Identifier: GPL-3.0-or-later
//! One control thread owns output objects and joins the device half before release.
use crate::{
    config::OutputKind,
    convert,
    render::StreamSpec,
    rt::{self, Block},
    runtime::write_log,
    unwind,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_audio_device::{
    Detail, EndpointChoice, EndpointOutput, NullOutput, OpenError, OutputControl, OutputFormat,
    hresult_text, rt::hresult_from_win32,
};
use utai_audio_wav::{Encoder, SampleFormat, Spec, WavWriter};
use utai_log::{Level, Logger};
pub const NULL_INITIAL_RATE: u32 = 48000;
pub const TAP_SECONDS: usize = 10;
pub const CONTROL_LIMIT: Duration = Duration::from_secs(3);
const MMCSS_WAIT: Duration = Duration::from_millis(200);
const TIMEOUT: u32 = 0x800705B4;
#[derive(Clone, Copy)]
pub(crate) enum Policy {
    Follow,
    Fixed(OutputFormat, u32),
    Lazy(&'static str),
}
impl Policy {
    fn endpoint(self) -> &'static str {
        match self {
            Self::Lazy(name) => name,
            _ => "null",
        }
    }
    fn lazy(self) -> bool {
        matches!(self, Self::Lazy(_))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    Opened(StreamSpec),
    Failed { step: &'static str, hresult: u32 },
}
enum Command {
    Open(u64, mpsc::Sender<Opening>),
    Rate(u32, mpsc::Sender<Option<StreamSpec>>),
    StartTap(u32, mpsc::Sender<bool>),
    FinishTap(mpsc::Sender<()>),
    Shutdown,
}
pub struct Control {
    send: mpsc::Sender<Command>,
    thread: Option<JoinHandle<()>>,
    serial: AtomicU64,
    endpoint: &'static str,
    log: Arc<Logger>,
    /// How long a request waits for the thread: `CONTROL_LIMIT`, or what a test beside this file gives.
    limit: Duration,
}
impl Control {
    pub fn start(
        kind: OutputKind,
        consumer: rtrb::Consumer<Block>,
        shared: Arc<rt::Shared>,
        log: Arc<Logger>,
        tap: Option<PathBuf>,
    ) -> std::io::Result<(Self, Option<StreamSpec>)> {
        let limit = CONTROL_LIMIT;
        match kind {
            OutputKind::Null => Self::start_with(
                NullOutput::default,
                Policy::Follow,
                consumer,
                shared,
                log,
                tap,
                limit,
            ),
            OutputKind::Default => {
                let stats = shared.device.clone();
                Self::start_with(
                    move || EndpointOutput::new(EndpointChoice::Default, stats),
                    Policy::Lazy("default"),
                    consumer,
                    shared,
                    log,
                    tap,
                    limit,
                )
            }
            OutputKind::Id(id) => {
                let stats = shared.device.clone();
                Self::start_with(
                    move || EndpointOutput::new(EndpointChoice::Id(id), stats),
                    Policy::Lazy("id"),
                    consumer,
                    shared,
                    log,
                    tap,
                    limit,
                )
            }
            OutputKind::NullFixed {
                rate,
                channels,
                mask,
                fail_after,
            } => {
                let policy = Policy::Fixed(
                    OutputFormat {
                        sample_rate: rate,
                        channels,
                        period_frames: rt::BLOCK_FRAMES,
                    },
                    mask,
                );
                #[cfg(feature = "diag")]
                {
                    let observing = shared.clone();
                    Self::start_with(
                        move || DiagnosticOutput::new(observing, fail_after),
                        policy,
                        consumer,
                        shared,
                        log,
                        tap,
                        limit,
                    )
                }
                #[cfg(not(feature = "diag"))]
                {
                    let _ = fail_after;
                    Self::start_with(
                        NullOutput::default,
                        policy,
                        consumer,
                        shared,
                        log,
                        tap,
                        limit,
                    )
                }
            }
        }
    }
    pub(crate) fn start_with<O, M>(
        make: M,
        policy: Policy,
        consumer: rtrb::Consumer<Block>,
        shared: Arc<rt::Shared>,
        log: Arc<Logger>,
        tap: Option<PathBuf>,
        limit: Duration,
    ) -> std::io::Result<(Self, Option<StreamSpec>)>
    where
        O: OutputControl + 'static,
        O::Realtime: Send + 'static,
        M: FnOnce() -> O + Send + 'static,
    {
        let (send, receive) = mpsc::channel();
        let (ready, wait) = mpsc::channel();
        let endpoint = policy.endpoint();
        let control_log = log.clone();
        let thread = thread::Builder::new()
            .name("audio control".into())
            .spawn(move || {
                unwind::outer(|| {
                    // Declared before Host: all COM resources drop before the apartment guard.
                    let mta = policy
                        .lazy()
                        .then(utai_audio_device::endpoint::MtaGuard::join);
                    let com_error = mta.as_ref().and_then(|r| r.as_ref().err()).copied();
                    let mut host = Host {
                        policy,
                        output: make(),
                        running: None,
                        returned: None,
                        consumer: Some(consumer),
                        shared,
                        log,
                        tap_path: tap,
                        tap: None,
                        tap_used: false,
                        spec: None,
                        com_error,
                    };
                    let initial = if policy.lazy() {
                        write_log(
                            &host.log,
                            Level::Info,
                            "stream.deferred",
                            json!({"endpoint":endpoint}),
                            None,
                        );
                        None
                    } else {
                        match host.open_stream(NULL_INITIAL_RATE, 0, Instant::now()) {
                            Opening::Opened(spec) => Some(spec),
                            Opening::Failed { .. } => None,
                        }
                    };
                    if ready.send(initial).is_err() && initial.is_some() {
                        host.close_late(0);
                    }
                    loop {
                        host.check_finished();
                        let command = match receive.recv_timeout(Duration::from_millis(10)) {
                            Ok(c) => c,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(_) => break,
                        };
                        match command {
                            Command::Open(serial, answer) => {
                                let opened = host.ensure_open(serial);
                                if answer.send(opened).is_err()
                                    && matches!(opened, Opening::Opened(_))
                                {
                                    host.close_late(serial);
                                }
                            }
                            Command::Rate(rate, answer) => {
                                let spec = if matches!(policy, Policy::Follow) {
                                    host.finish_tap();
                                    host.halt();
                                    host.close_resources();
                                    match host.open_stream(rate, 0, Instant::now()) {
                                        Opening::Opened(spec) => Some(spec),
                                        Opening::Failed { .. } => None,
                                    }
                                } else {
                                    host.spec
                                };
                                if answer.send(spec).is_err() && spec.is_some() {
                                    host.close_late(0);
                                }
                            }
                            Command::StartTap(rate, answer) => {
                                let running = host.start_tap(rate);
                                if answer.send(running).is_err() && running {
                                    host.finish_tap();
                                }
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
                    host.close_resources();
                })
            })?;
        let answer = wait.recv_timeout(limit);
        drop(wait);
        let spec = match answer {
            Ok(spec) => spec,
            Err(_) => {
                open_failed(&control_log, endpoint, 0, "timeout", TIMEOUT);
                None
            }
        };
        Ok((
            Self {
                send,
                thread: Some(thread),
                serial: AtomicU64::new(0),
                endpoint,
                log: control_log,
                limit,
            },
            spec,
        ))
    }
    pub fn open(&self) -> Opening {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed) + 1;
        let (s, r) = mpsc::channel();
        let _ = self.send.send(Command::Open(serial, s));
        let answer = r.recv_timeout(self.limit);
        drop(r);
        answer.unwrap_or_else(|_| {
            open_failed(&self.log, self.endpoint, serial, "timeout", TIMEOUT);
            Opening::Failed {
                step: "timeout",
                hresult: TIMEOUT,
            }
        })
    }
    pub fn rate(&self, rate: u32) -> Option<StreamSpec> {
        let (s, r) = mpsc::channel();
        let _ = self.send.send(Command::Rate(rate, s));
        r.recv_timeout(self.limit).unwrap_or(None)
    }
    pub fn start_tap(&self, rate: u32) -> bool {
        let (s, r) = mpsc::channel();
        let _ = self.send.send(Command::StartTap(rate, s));
        r.recv_timeout(self.limit).unwrap_or(false)
    }
    pub fn finish_tap(&self) {
        self.finish_tap_within(self.limit);
    }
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
#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;

fn tap_failed(shared: &rt::Shared, log: &Logger, step: &str, error: &std::io::Error) {
    shared.tap_broken.store(true, Ordering::Release);
    let mut fields = json!({"step":step});
    if let Some(number) = error.raw_os_error() {
        fields["osError"] = json!(number);
    }
    write_log(log, Level::Warn, "tap.failed", fields, None);
}
fn drain_tap(
    writer: &mut impl Encoder,
    consumer: &mut rtrb::Consumer<f32>,
    stopped: &AtomicBool,
    shared: &rt::Shared,
    log: &Logger,
) {
    let mut overflow_logged = false;
    let mut write_failed = false;
    let mut samples = [0.0_f32; rt::BLOCK_FRAMES * rt::CHANNELS];
    loop {
        if shared.tap_broken.load(Ordering::Acquire) && !overflow_logged {
            write_log(log, Level::Warn, "tap.overflow", json!({}), None);
            overflow_logged = true;
        }
        let (filled, _) = consumer.pop_partial_slice(&mut samples);
        if !filled.is_empty() {
            if let Err(error) = writer.write_frames(filled) {
                tap_failed(shared, log, "write", &error);
                write_failed = true;
                break;
            }
        } else {
            if stopped.load(Ordering::Acquire) || overflow_logged {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
    }
    // Finish even after a failed write, but report only the first failure of this tap.
    if let Err(error) = writer.finish()
        && !write_failed
    {
        tap_failed(shared, log, "finish", &error);
    }
}

struct Tap {
    done: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}
// Spawn drops its closure on failure; the empty guard comes back with the half on success.
struct Launch<O: OutputControl> {
    returned: Option<rt::Returned<O::Realtime>>,
    recover: mpsc::SyncSender<rt::Returned<O::Realtime>>,
}
impl<O: OutputControl> Launch<O> {
    fn take(&mut self) -> rt::Returned<O::Realtime> {
        self.returned.take().expect("real-time handoff")
    }
}
impl<O: OutputControl> Drop for Launch<O> {
    fn drop(&mut self) {
        if let Some(returned) = self.returned.take() {
            let _ = self.recover.send(returned);
        }
    }
}
type Running<O> = JoinHandle<(rt::Returned<<O as OutputControl>::Realtime>, Launch<O>)>;
struct Host<O: OutputControl> {
    policy: Policy,
    output: O,
    running: Option<Running<O>>,
    returned: Option<rt::Returned<O::Realtime>>,
    consumer: Option<rtrb::Consumer<Block>>,
    shared: Arc<rt::Shared>,
    log: Arc<Logger>,
    spec: Option<StreamSpec>,
    tap_path: Option<PathBuf>,
    tap: Option<Tap>,
    tap_used: bool,
    com_error: Option<u32>,
}
fn open_failed(log: &Logger, endpoint: &str, serial: u64, step: &str, hresult: u32) {
    write_log(
        log,
        Level::Warn,
        "stream.openFailed",
        json!({"serial":serial,"endpoint":endpoint,"step":step,"hresult":hresult_text(hresult)}),
        Some("AUDIO_OUTPUT_OPEN_FAILED"),
    );
}
pub(crate) fn stream_fields(
    spec: StreamSpec,
    details: Vec<(&'static str, Detail)>,
    policy: Policy,
    serial: u64,
    stats: &utai_audio_device::rt::DeviceStats,
    open_ms: u64,
) -> Value {
    let (target, clamped) = convert::fill_target(spec.buffer_frames, spec.rate);
    let mut fields = json!({"kind":if policy.lazy(){"wasapi"}else{"null"},"sampleRateHz":spec.rate,"channels":spec.channels,"periodFrames":spec.period_frames,"bufferFrames":spec.buffer_frames,"channelMask":format!("0x{:08X}",spec.mask),"fillTargetFrames":target});
    if matches!(policy, Policy::Fixed(..)) {
        fields["fixed"] = json!(true);
    }
    if policy.lazy() {
        for (key, value) in details {
            fields[key] = match value {
                Detail::Text(s) => json!(s),
                Detail::Number(n) => json!(n),
                Detail::Flag(b) => json!(b),
            };
        }
        let mmcss = stats.mmcss.load(Ordering::Acquire);
        let task = match mmcss {
            1 => "Pro Audio",
            2 => "Audio",
            _ => "none",
        };
        let result = match mmcss {
            1 | 2 => "ok".into(),
            3 => format!(
                "unknown (HRESULT {})",
                hresult_text(stats.mmcss_error.load(Ordering::Relaxed))
            ),
            _ => "unknown (pending)".into(),
        };
        fields["endpoint"] = json!(policy.endpoint());
        fields["serial"] = json!(serial);
        fields["mmcssTask"] = json!(task);
        fields["mmcssResult"] = json!(result);
        fields["fillTargetClamped"] = json!(clamped);
        fields["openMs"] = json!(open_ms);
    }
    fields
}
impl<O: OutputControl + 'static> Host<O>
where
    O::Realtime: Send + 'static,
{
    fn close_resources(&mut self) {
        if let Some(returned) = self.returned.take() {
            let rt::Returned {
                output,
                consumer,
                tap,
            } = returned;
            self.consumer = Some(consumer);
            drop(output);
            drop(tap);
        }
        self.output.close();
        self.spec = None;
    }
    fn close_late(&mut self, serial: u64) {
        self.halt();
        self.close_resources();
        write_log(
            &self.log,
            Level::Info,
            "stream.closed",
            json!({"reason":"late","serial":serial}),
            None,
        );
    }
    fn check_finished(&mut self) {
        if self.running.as_ref().is_some_and(|t| t.is_finished()) {
            self.halt();
            self.close_resources();
        }
    }
    fn launch(&mut self, returned: rt::Returned<O::Realtime>) -> bool {
        let Some(spec) = self.spec else {
            self.returned = Some(returned);
            return false;
        };
        let format = OutputFormat {
            sample_rate: spec.rate,
            channels: spec.channels,
            period_frames: spec.period_frames,
        };
        self.shared.buffer_frames.store(
            spec.buffer_frames.min(u32::MAX as usize) as u32,
            Ordering::Relaxed,
        );
        self.shared.period_frames.store(
            spec.period_frames.min(u32::MAX as usize) as u32,
            Ordering::Relaxed,
        );
        self.shared.device.mmcss.store(0, Ordering::Release);
        let refusals = self.shared.device.mmcss_refusals.load(Ordering::Relaxed);
        let shared = self.shared.clone();
        let (recover, recovery) = mpsc::sync_channel(1);
        let mut launch = Launch::<O> {
            returned: Some(returned),
            recover,
        };
        self.shared.failure.store(0, Ordering::Release);
        match thread::Builder::new()
            .name("audio realtime".into())
            .spawn(move || {
                unwind::outer(|| {
                    let returned = launch.take();
                    let returned = rt::run(
                        returned.output,
                        returned.consumer,
                        &shared,
                        returned.tap,
                        format,
                    );
                    (returned, launch)
                })
            }) {
            Ok(thread) => {
                self.running = Some(thread);
                if self.policy.lazy() {
                    let until = Instant::now() + MMCSS_WAIT;
                    while self.shared.device.mmcss.load(Ordering::Acquire) == 0
                        && Instant::now() < until
                    {
                        thread::sleep(Duration::from_millis(5));
                    }
                    if self.shared.device.mmcss_refusals.load(Ordering::Relaxed) > refusals {
                        write_log(
                            &self.log,
                            Level::Warn,
                            "stream.mmcssRefused",
                            json!({"hresult":hresult_text(self.shared.device.mmcss_error.load(Ordering::Relaxed))}),
                            None,
                        );
                    }
                }
                true
            }
            Err(error) => {
                let code = hresult_from_win32(
                    u32::try_from(error.raw_os_error().unwrap_or(0))
                        .ok()
                        .filter(|c| *c != 0)
                        .unwrap_or(1),
                );
                self.shared.failure.store(code, Ordering::Release);
                let _ = self.output.stop();
                self.returned = recovery.try_recv().ok();
                write_log(
                    &self.log,
                    Level::Warn,
                    "stream.failed",
                    json!({"hresult":hresult_text(code),"reason":"The real-time thread could not start.","os_error":error.raw_os_error().unwrap_or(0),"resourcesLost":self.returned.is_none()}),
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
            let code = hresult_from_win32(self.shared.failure.load(Ordering::Acquire));
            if code != 0 {
                self.shared.failure.store(code, Ordering::Release);
                write_log(
                    &self.log,
                    Level::Warn,
                    "stream.failed",
                    json!({"hresult":hresult_text(code)}),
                    None,
                );
            }
        }
    }
    fn fail_open(&mut self, serial: u64, error: OpenError) -> Opening {
        if self.policy.lazy() {
            open_failed(
                &self.log,
                self.policy.endpoint(),
                serial,
                error.step,
                error.hresult,
            );
        } else {
            write_log(
                &self.log,
                Level::Warn,
                "stream.unavailable",
                if error.step == "resources" {
                    json!({"kind":"null","resourcesLost":true})
                } else {
                    json!({"hresult":hresult_text(error.hresult)})
                },
                Some("AUDIO_OUTPUT_UNAVAILABLE"),
            );
        }
        Opening::Failed {
            step: error.step,
            hresult: error.hresult,
        }
    }
    fn ensure_open(&mut self, serial: u64) -> Opening {
        let started = Instant::now();
        if let Some(hresult) = self.com_error {
            return self.fail_open(
                serial,
                OpenError {
                    step: "com",
                    hresult,
                },
            );
        }
        if self.shared.failure.load(Ordering::Acquire) != 0 {
            while self.running.as_ref().is_some_and(|t| !t.is_finished()) {
                thread::sleep(Duration::from_millis(1));
            }
        }
        self.check_finished();
        if self.realtime_runs()
            && let Some(spec) = self.spec
        {
            return Opening::Opened(spec);
        }
        self.halt();
        self.close_resources();
        self.open_stream(NULL_INITIAL_RATE, serial, started)
    }
    fn open_stream(&mut self, rate: u32, serial: u64, started: Instant) -> Opening {
        if let Some(returned) = self.returned.take() {
            let rt::Returned {
                output,
                consumer,
                tap,
            } = returned;
            self.consumer = Some(consumer);
            drop(output);
            drop(tap);
        }
        let Some(consumer) = self.consumer.take() else {
            return self.fail_open(
                serial,
                OpenError {
                    step: "resources",
                    hresult: 0x80004005,
                },
            );
        };
        let requested = match self.policy {
            Policy::Fixed(format, _) => format,
            _ => OutputFormat {
                sample_rate: rate,
                channels: rt::CHANNELS as u16,
                period_frames: rt::BLOCK_FRAMES,
            },
        };
        let opened = match self.output.open(requested) {
            Ok(opened) => opened,
            Err(error) => {
                self.consumer = Some(consumer);
                self.output.close();
                return self.fail_open(serial, error);
            }
        };
        let spec = StreamSpec {
            rate: opened.format.sample_rate,
            channels: opened.format.channels,
            mask: match self.policy {
                Policy::Fixed(_, mask) => mask,
                _ => opened.channel_mask,
            },
            buffer_frames: opened.buffer_frames,
            period_frames: opened.format.period_frames,
        };
        if let Err(error) = self.output.start() {
            drop(opened.realtime);
            self.consumer = Some(consumer);
            self.output.close();
            self.spec = None;
            self.shared.failure.store(error.hresult, Ordering::Release);
            return self.fail_open(serial, error);
        }
        self.spec = Some(spec);
        if !self.launch(rt::Returned {
            output: opened.realtime,
            consumer,
            tap: None,
        }) {
            let error = OpenError {
                step: "thread",
                hresult: self.shared.failure.load(Ordering::Acquire),
            };
            if self.policy.lazy() {
                self.close_resources();
                return self.fail_open(serial, error);
            }
            return Opening::Failed {
                step: error.step,
                hresult: error.hresult,
            };
        }
        let fields = stream_fields(
            spec,
            opened.details,
            self.policy,
            serial,
            &self.shared.device,
            started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        );
        write_log(&self.log, Level::Info, "stream.open", fields, None);
        Opening::Opened(spec)
    }
    fn realtime_runs(&self) -> bool {
        self.running.as_ref().is_some_and(|t| !t.is_finished())
    }
    /// Answers whether a real-time thread runs afterwards.
    fn start_tap(&mut self, rate: u32) -> bool {
        self.check_finished();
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
                        drain_tap(&mut writer, &mut consumer, &stopped, &shared, &log);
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
                    tap_failed(&self.shared, &self.log, "thread", &error);
                }
            }
        } else if let Err(error) = writer {
            tap_failed(&self.shared, &self.log, "create", &error);
        }
        if !self.resume() {
            // The Play is refused, so this recording ends at once; later plays do not tap.
            self.end_tap();
            return false;
        }
        true
    }
    fn resume(&mut self) -> bool {
        if self.shared.failure.load(Ordering::Acquire) != 0 {
            self.close_resources();
            return false;
        }
        match self.returned.take() {
            Some(returned) => {
                if let Err(error) = self.output.start() {
                    self.shared.failure.store(error.hresult, Ordering::Release);
                    self.returned = Some(returned);
                    self.close_resources();
                    return false;
                }
                let running = self.launch(returned);
                if !running && self.policy.lazy() {
                    self.close_resources();
                }
                running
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
        self.check_finished();
        if self.tap.is_none() {
            return;
        }
        self.halt();
        self.end_tap();
        self.resume();
    }
}
#[cfg(feature = "diag")]
struct DiagnosticOutput {
    inner: NullOutput,
    shared: Arc<rt::Shared>,
    remaining: Arc<std::sync::atomic::AtomicU32>,
}
#[cfg(feature = "diag")]
impl DiagnosticOutput {
    fn new(shared: Arc<rt::Shared>, count: Option<u32>) -> Self {
        Self {
            inner: NullOutput::default(),
            shared,
            remaining: Arc::new(std::sync::atomic::AtomicU32::new(count.unwrap_or(0))),
        }
    }
}
#[cfg(feature = "diag")]
impl OutputControl for DiagnosticOutput {
    type Realtime = rt::diagnostic::FailingNull;
    fn open(
        &mut self,
        format: OutputFormat,
    ) -> Result<utai_audio_device::Opened<Self::Realtime>, OpenError> {
        let opened = self.inner.open(format)?;
        Ok(utai_audio_device::Opened {
            format: opened.format,
            channel_mask: opened.channel_mask,
            buffer_frames: opened.buffer_frames,
            details: opened.details,
            realtime: rt::diagnostic::FailingNull {
                inner: opened.realtime,
                shared: self.shared.clone(),
                remaining: self.remaining.clone(),
            },
        })
    }
    fn start(&mut self) -> Result<(), OpenError> {
        self.inner.start()
    }
    fn stop(&mut self) -> Result<(), u32> {
        self.inner.stop()
    }
    fn close(&mut self) {
        self.inner.close();
    }
}
