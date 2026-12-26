// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::{
    collections::VecDeque,
    fs,
    rc::Rc,
    sync::{Mutex, MutexGuard, PoisonError, atomic::AtomicU32},
};
use utai_audio_device::{
    Opened,
    rt::{DeviceStats, RealtimeOutput, WaitResult},
};
/// For whatever has to come: a guard against a hang, never a judgement.
const HANG: Duration = Duration::from_secs(60);
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let run = utai_ipc::RunId::generate().unwrap();
        let folder = std::env::temp_dir().join(format!("audio-control-test-{run}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test.marker"), b"control test").unwrap();
        Self(folder)
    }
    fn logger(&self) -> Arc<Logger> {
        Arc::new(
            Logger::new(
                &self.0,
                "control-test",
                "audio",
                "0123456789abcdef0123456789abcdef",
            )
            .unwrap(),
        )
    }
    fn lines(&self) -> Vec<Value> {
        fs::read_to_string(self.0.join("control-test.01234567.0.jsonl"))
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        if !thread::panicking()
            && fs::read(self.0.join("test.marker")).ok().as_deref() == Some(b"control test")
        {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}
#[derive(Default)]
struct Scenario {
    events: Vec<&'static str>,
    open_errors: VecDeque<Option<OpenError>>,
    /// The first open waits until the test sends something here.
    held: Option<mpsc::Receiver<()>>,
    starts: usize,
    start_error_at: Option<usize>,
    fail_after: Option<usize>,
    fail_code: u32,
    fail_now: bool,
    partial: bool,
    open: bool,
    alive: bool,
    violations: Vec<String>,
}
fn scenario_lock(scenario: &Mutex<Scenario>) -> MutexGuard<'_, Scenario> {
    scenario.lock().unwrap_or_else(PoisonError::into_inner)
}
impl Scenario {
    fn control_thread(&mut self, operation: &str) {
        let current = thread::current();
        if current.name() != Some("audio control") {
            self.violations.push(format!(
                "{operation} on wrong thread: {}",
                current.name().unwrap_or("unnamed")
            ));
        }
    }
}
/// Declared before the control object, so cleanup completes before the test-thread check.
#[derive(Default)]
struct ScenarioChecks {
    scenarios: Vec<Arc<Mutex<Scenario>>>,
}
impl ScenarioChecks {
    fn scenario(&mut self, value: Scenario) -> Arc<Mutex<Scenario>> {
        let scenario = Arc::new(Mutex::new(value));
        self.scenarios.push(scenario.clone());
        scenario
    }
}
impl Drop for ScenarioChecks {
    fn drop(&mut self) {
        if thread::panicking() {
            return;
        }
        for scenario in &self.scenarios {
            let scenario = scenario_lock(scenario);
            assert!(
                scenario.violations.is_empty(),
                "fake output violations: {}",
                scenario.violations.join("; ")
            );
        }
    }
}
struct FakeOutput {
    scenario: Arc<Mutex<Scenario>>,
    stop: Arc<AtomicBool>,
    stats: Arc<DeviceStats>,
    _not_send: Rc<()>,
}
struct FakeRealtime {
    scenario: Arc<Mutex<Scenario>>,
    stop: Arc<AtomicBool>,
    stats: Arc<DeviceStats>,
    waits: usize,
    fail_after: Option<usize>,
}
impl Drop for FakeRealtime {
    fn drop(&mut self) {
        let mut s = scenario_lock(&self.scenario);
        s.control_thread("drop");
        s.events.push("drop");
        s.alive = false;
    }
}
impl RealtimeOutput for FakeRealtime {
    fn enter_thread(&mut self) -> Result<(), u32> {
        self.stats.mmcss.store(1, Ordering::Release);
        scenario_lock(&self.scenario).events.push("enter");
        Ok(())
    }
    fn leave_thread(&mut self) {
        scenario_lock(&self.scenario).events.push("leave");
    }
    fn wait(&mut self) -> WaitResult {
        thread::sleep(Duration::from_millis(2));
        self.waits = self.waits.saturating_add(1);
        if self.stop.load(Ordering::Acquire) {
            WaitResult::Stopped
        } else if self.fail_after.is_some_and(|n| self.waits >= n)
            || scenario_lock(&self.scenario).fail_now
        {
            let code = scenario_lock(&self.scenario).fail_code;
            WaitResult::Failed(if code == 0 { 0x88890004 } else { code })
        } else {
            WaitResult::Frames(512)
        }
    }
    fn write(&mut self, _: &[f32]) -> Result<(), u32> {
        Ok(())
    }
}
impl OutputControl for FakeOutput {
    type Realtime = FakeRealtime;
    fn open(&mut self, format: OutputFormat) -> Result<Opened<Self::Realtime>, OpenError> {
        let (held, error, fail_after) = {
            let mut s = scenario_lock(&self.scenario);
            s.control_thread("open");
            s.events.push("open");
            s.partial = true;
            let error = s.open_errors.pop_front().flatten();
            (s.held.take(), error, s.fail_after)
        };
        if let Some(held) = held {
            let _ = held.recv_timeout(HANG);
        }
        if let Some(error) = error {
            return Err(error);
        }
        {
            let mut s = scenario_lock(&self.scenario);
            s.open = true;
            s.alive = true;
        }
        Ok(Opened {
            format,
            channel_mask: 3,
            buffer_frames: 1024,
            details: vec![],
            realtime: FakeRealtime {
                scenario: self.scenario.clone(),
                stop: self.stop.clone(),
                stats: self.stats.clone(),
                waits: 0,
                fail_after,
            },
        })
    }
    fn start(&mut self) -> Result<(), OpenError> {
        let mut s = scenario_lock(&self.scenario);
        s.events.push("start");
        s.starts = s.starts.saturating_add(1);
        if s.start_error_at == Some(s.starts) {
            return Err(OpenError {
                step: "reset",
                hresult: 0x80070005,
            });
        }
        self.stop.store(false, Ordering::Release);
        Ok(())
    }
    fn stop(&mut self) -> Result<(), u32> {
        scenario_lock(&self.scenario).events.push("stop");
        self.stop.store(true, Ordering::Release);
        Ok(())
    }
    fn close(&mut self) {
        let mut s = scenario_lock(&self.scenario);
        if s.alive {
            s.violations
                .push("close preceded the real-time half's drop".into());
        }
        if s.partial {
            s.events.push("close");
            s.open = false;
            s.partial = false;
        }
    }
}
impl Drop for FakeOutput {
    fn drop(&mut self) {
        // A direct Host test may unwind while its real-time half still runs.
        self.stop.store(true, Ordering::Release);
    }
}
fn start_fake(
    scenario: Arc<Mutex<Scenario>>,
    folder: &Folder,
    tap: bool,
) -> (Control, Arc<rt::Shared>) {
    let (_, consumer) = crate::render::ring();
    let shared = Arc::new(rt::Shared::default());
    shared.publish_transport(1, false);
    let stats = shared.device.clone();
    let path = tap.then(|| folder.0.join("tap.wav"));
    let (control, spec) = Control::start_with(
        move || FakeOutput {
            scenario,
            stop: Arc::new(AtomicBool::new(false)),
            stats,
            _not_send: Rc::new(()),
        },
        Policy::Lazy("default"),
        consumer,
        shared.clone(),
        folder.logger(),
        path,
        HANG,
    )
    .unwrap();
    assert_eq!(spec, None);
    (control, shared)
}
fn await_condition(mut condition: impl FnMut() -> bool) {
    let until = Instant::now() + HANG;
    while !condition() {
        assert!(Instant::now() < until, "control test deadline");
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn tap_write_and_finish_failures_report_only_the_first_step() {
    struct Writer {
        fail_write: bool,
        fail_finish: bool,
        number: Option<i32>,
        finished: bool,
    }
    impl Writer {
        fn error(&self) -> std::io::Error {
            self.number.map_or_else(
                || std::io::Error::other("Injected writer failure."),
                std::io::Error::from_raw_os_error,
            )
        }
    }
    impl Encoder for Writer {
        fn write_frames(&mut self, _: &[f32]) -> std::io::Result<()> {
            if self.fail_write {
                Err(self.error())
            } else {
                Ok(())
            }
        }
        fn finish(&mut self) -> std::io::Result<()> {
            self.finished = true;
            if self.fail_finish {
                Err(self.error())
            } else {
                Ok(())
            }
        }
    }
    for (fail_write, fail_finish, step, number) in [
        (true, false, "write", Some(5)),
        (false, true, "finish", Some(112)),
        (true, true, "write", Some(5)),
        (true, true, "write", None),
    ] {
        let folder = Folder::new();
        let log = folder.logger();
        let shared = rt::Shared::default();
        let (mut producer, mut consumer) = rtrb::RingBuffer::new(8);
        producer.push(0.25).unwrap();
        producer.push(-0.25).unwrap();
        let mut writer = Writer {
            fail_write,
            fail_finish,
            number,
            finished: false,
        };
        drain_tap(
            &mut writer,
            &mut consumer,
            &AtomicBool::new(true),
            &shared,
            &log,
        );
        assert!(writer.finished);
        assert!(shared.tap_broken.load(Ordering::Acquire));
        let lines = folder.lines();
        let failed: Vec<_> = lines
            .iter()
            .filter(|line| line["evt"] == "tap.failed")
            .collect();
        assert_eq!(failed.len(), 1);
        let expected = if let Some(number) = number {
            json!({"step":step,"osError":number})
        } else {
            json!({"step":step})
        };
        assert_eq!(failed[0]["f"], expected);
    }
}
#[test]
fn lazy_start_is_deferred_and_open_is_idempotent() {
    let mut checks = ScenarioChecks::default();
    let folder = Folder::new();
    let scenario = checks.scenario(Scenario::default());
    let (mut control, _) = start_fake(scenario.clone(), &folder, false);
    assert!(scenario.lock().unwrap().events.is_empty());
    assert_eq!(folder.lines()[0]["evt"], "stream.deferred");
    let expected = Opening::Opened(StreamSpec {
        rate: 48000,
        channels: 2,
        mask: 3,
        buffer_frames: 1024,
        period_frames: 512,
    });
    assert_eq!(control.open(), expected);
    assert_eq!(control.open(), expected);
    assert_eq!(
        scenario
            .lock()
            .unwrap()
            .events
            .iter()
            .filter(|e| **e == "open")
            .count(),
        1
    );
    control.shutdown_until(Instant::now() + HANG);
    let events = &scenario.lock().unwrap().events;
    let drop_at = events.iter().position(|e| *e == "drop").unwrap();
    let close_at = events.iter().position(|e| *e == "close").unwrap();
    assert!(drop_at < close_at);
    assert!(events[..drop_at].contains(&"leave"));
}
#[test]
fn failed_open_and_start_close_and_next_open_retries() {
    let mut checks = ScenarioChecks::default();
    let folder = Folder::new();
    let scenario = checks.scenario(Scenario {
        open_errors: [
            Some(OpenError {
                step: "mixFormat",
                hresult: 0x80004005,
            }),
            None,
        ]
        .into(),
        ..Scenario::default()
    });
    let (mut control, _) = start_fake(scenario.clone(), &folder, false);
    assert_eq!(
        control.open(),
        Opening::Failed {
            step: "mixFormat",
            hresult: 0x80004005
        }
    );
    assert!(!scenario.lock().unwrap().open);
    assert!(!scenario.lock().unwrap().partial);
    assert!(
        scenario
            .lock()
            .unwrap()
            .events
            .ends_with(&["open", "close"])
    );
    assert!(matches!(control.open(), Opening::Opened(_)));
    control.shutdown_until(Instant::now() + HANG);
    let folder = Folder::new();
    let scenario = checks.scenario(Scenario {
        start_error_at: Some(1),
        ..Scenario::default()
    });
    let (mut control, _) = start_fake(scenario.clone(), &folder, false);
    assert_eq!(
        control.open(),
        Opening::Failed {
            step: "reset",
            hresult: 0x80070005
        }
    );
    assert!(
        scenario
            .lock()
            .unwrap()
            .events
            .ends_with(&["drop", "close"])
    );
    assert!(matches!(control.open(), Opening::Opened(_)));
    control.shutdown_until(Instant::now() + HANG);
}
#[test]
fn a_request_of_the_program_waits_three_seconds() {
    let folder = Folder::new();
    let (_, consumer) = crate::render::ring();
    let shared = Arc::new(rt::Shared::default());
    let (mut control, _) =
        Control::start(OutputKind::Null, consumer, shared, folder.logger(), None).unwrap();
    assert_eq!(control.limit, Duration::from_secs(3));
    control.shutdown_until(Instant::now() + HANG);
}
#[test]
fn an_open_timeout_closes_its_late_success() {
    let mut checks = ScenarioChecks::default();
    let folder = Folder::new();
    let (release, held) = mpsc::channel();
    let scenario = checks.scenario(Scenario {
        held: Some(held),
        ..Scenario::default()
    });
    let (mut control, _) = start_fake(scenario.clone(), &folder, false);
    control.limit = Duration::from_millis(300);
    let started = Instant::now();
    assert_eq!(
        control.open(),
        Opening::Failed {
            step: "timeout",
            hresult: TIMEOUT
        }
    );
    assert!(started.elapsed() >= control.limit);
    // The output opens only now, after the request has given up.
    release.send(()).unwrap();
    await_condition(|| folder.lines().iter().any(|v| v["evt"] == "stream.closed"));
    assert!(!scenario.lock().unwrap().open);
    let lines = folder.lines();
    assert!(lines.iter().any(|v| v["evt"] == "stream.openFailed"
        && v["f"]["step"] == "timeout"
        && v["f"]["serial"] == 1
        && v["f"]["hresult"] == "0x800705B4"));
    assert!(lines.iter().any(|v| v["evt"] == "stream.closed"
        && v["f"]["reason"] == "late"
        && v["f"]["serial"] == 1));
    control.shutdown_until(Instant::now() + HANG);
}
#[test]
fn ended_thread_is_joined_dropped_closed_and_logged_with_hresult() {
    let mut checks = ScenarioChecks::default();
    let folder = Folder::new();
    let scenario = checks.scenario(Scenario {
        fail_after: Some(5),
        fail_code: 1460,
        ..Scenario::default()
    });
    let (mut control, shared) = start_fake(scenario.clone(), &folder, false);
    assert!(matches!(control.open(), Opening::Opened(_)));
    await_condition(|| scenario.lock().unwrap().events.contains(&"close"));
    assert_eq!(shared.failure.load(Ordering::Acquire), 0x800705B4);
    await_condition(|| folder.lines().iter().any(|v| v["evt"] == "stream.failed"));
    let lines = folder.lines();
    let failed = lines.iter().find(|v| v["evt"] == "stream.failed").unwrap();
    assert_eq!(failed["f"]["hresult"], "0x800705B4");
    let s = scenario.lock().unwrap();
    let drop_at = s.events.iter().position(|e| *e == "drop").unwrap();
    let close_at = s.events.iter().position(|e| *e == "close").unwrap();
    assert!(drop_at < close_at);
    drop(s);
    control.shutdown_until(Instant::now() + HANG);
}
#[test]
fn failed_tap_relaunch_closes_the_output_and_preserves_failure() {
    let mut checks = ScenarioChecks::default();
    let folder = Folder::new();
    let scenario = checks.scenario(Scenario {
        start_error_at: Some(2),
        ..Scenario::default()
    });
    let (mut control, shared) = start_fake(scenario.clone(), &folder, true);
    assert!(matches!(control.open(), Opening::Opened(_)));
    assert!(!control.start_tap(48000));
    assert_eq!(shared.failure.load(Ordering::Acquire), 0x80070005);
    assert!(!scenario.lock().unwrap().open);
    assert!(!shared.tap_active.load(Ordering::Acquire));
    control.shutdown_until(Instant::now() + HANG);
}
#[test]
fn failure_while_tapping_is_logged_and_never_relaunched() {
    let mut checks = ScenarioChecks::default();
    let scenario = checks.scenario(Scenario::default());
    // Drive Host directly so FinishTap handles the failure before the periodic check.
    thread::Builder::new()
        .name("audio control".into())
        .spawn(move || {
            let folder = Folder::new();
            let shared = Arc::new(rt::Shared::default());
            let (_, consumer) = crate::render::ring();
            let mut host = Host {
                policy: Policy::Lazy("default"),
                output: FakeOutput {
                    scenario: scenario.clone(),
                    stop: Arc::new(AtomicBool::new(false)),
                    stats: shared.device.clone(),
                    _not_send: Rc::new(()),
                },
                running: None,
                returned: None,
                consumer: Some(consumer),
                shared: shared.clone(),
                log: folder.logger(),
                spec: None,
                tap_path: Some(folder.0.join("tap.wav")),
                tap: None,
                tap_used: false,
                com_error: None,
            };
            assert!(matches!(host.ensure_open(1), Opening::Opened(_)));
            assert!(host.start_tap(48000));
            assert!(shared.tap_active.load(Ordering::Acquire));
            assert_eq!(scenario.lock().unwrap().starts, 2);
            scenario.lock().unwrap().fail_now = true;
            await_condition(|| shared.failure.load(Ordering::Acquire) != 0);
            host.finish_tap();
            assert_eq!(shared.failure.load(Ordering::Acquire), 0x88890004);
            assert_eq!(scenario.lock().unwrap().starts, 2);
            assert!(!scenario.lock().unwrap().open);
            assert!(!shared.tap_active.load(Ordering::Acquire));
            assert!(host.running.is_none());
            let lines = folder.lines();
            let failures: Vec<_> = lines
                .iter()
                .filter(|v| v["evt"] == "stream.failed")
                .collect();
            assert_eq!(failures.len(), 1);
            assert_eq!(failures[0]["f"]["hresult"], "0x88890004");
            // A returned half with a stored failure must also be refused by resume itself.
            assert!(matches!(host.ensure_open(2), Opening::Opened(_)));
            host.halt();
            let starts = scenario.lock().unwrap().starts;
            shared.failure.store(0x88890004, Ordering::Release);
            assert!(!host.resume());
            assert_eq!(scenario.lock().unwrap().starts, starts);
            assert!(!scenario.lock().unwrap().open);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_lost_consumer_uses_the_policy_specific_log_fields() {
    let mut checks = ScenarioChecks::default();
    let folder = Folder::new();
    let log = folder.logger();
    for policy in [
        Policy::Follow,
        Policy::Fixed(
            OutputFormat {
                sample_rate: 48000,
                channels: 2,
                period_frames: 512,
            },
            3,
        ),
        Policy::Lazy("default"),
    ] {
        let scenario = checks.scenario(Scenario::default());
        let shared = Arc::new(rt::Shared::default());
        let mut host = Host {
            policy,
            output: FakeOutput {
                scenario,
                stop: Arc::new(AtomicBool::new(false)),
                stats: shared.device.clone(),
                _not_send: Rc::new(()),
            },
            running: None,
            returned: None,
            consumer: None,
            shared,
            log: log.clone(),
            spec: None,
            tap_path: None,
            tap: None,
            tap_used: false,
            com_error: None,
        };
        assert_eq!(
            host.open_stream(48000, 7, Instant::now()),
            Opening::Failed {
                step: "resources",
                hresult: 0x80004005,
            }
        );
        let lines = folder.lines();
        let line = lines.last().unwrap();
        if policy.lazy() {
            assert_eq!(line["evt"], "stream.openFailed");
            assert_eq!(line["f"]["step"], "resources");
            assert_eq!(line["f"]["hresult"], "0x80004005");
        } else {
            assert_eq!(line["evt"], "stream.unavailable");
            assert_eq!(line["f"], json!({"kind":"null","resourcesLost":true}));
        }
    }
}
#[test]
fn open_line_preserves_unicode_values_and_unknown_hresult_text() {
    let folder = Folder::new();
    let logger = folder.logger();
    let name = "\u{97f3}\u{58f0}";
    let details = vec![
        ("friendlyName", Detail::Text(name.into())),
        (
            "driverVersion",
            Detail::Text("unknown (HRESULT 0x80070005)".into()),
        ),
    ];
    let stats = DeviceStats {
        mmcss: AtomicU32::new(3),
        mmcss_error: AtomicU32::new(0x80070005),
        ..DeviceStats::default()
    };
    let fields = stream_fields(
        StreamSpec {
            rate: 48000,
            channels: 2,
            mask: 3,
            buffer_frames: 512,
            period_frames: 512,
        },
        details,
        Policy::Lazy("id"),
        7,
        &stats,
        12,
    );
    write_log(&logger, Level::Info, "stream.open", fields, None);
    let lines = folder.lines();
    let line = &lines[0];
    assert_eq!(line["f"]["friendlyName"], name);
    assert_eq!(line["f"]["driverVersion"], "unknown (HRESULT 0x80070005)");
    assert_eq!(line["f"]["mmcssResult"], "unknown (HRESULT 0x80070005)");
    for key in ["msg", "evt", "code"] {
        assert!(line[key].as_str().is_none_or(str::is_ascii));
    }
}
