// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::{
    collections::VecDeque,
    fs,
    rc::Rc,
    sync::{Mutex, atomic::AtomicU32},
};
use utai_audio_device::{
    Opened,
    rt::{DeviceStats, RealtimeOutput, WaitResult},
};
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
    delay: Duration,
    starts: usize,
    start_error_at: Option<usize>,
    fail_after: Option<usize>,
    fail_code: u32,
    fail_now: bool,
    partial: bool,
    open: bool,
    alive: bool,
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
        assert_eq!(thread::current().name(), Some("audio control"));
        let mut s = self.scenario.lock().unwrap();
        s.events.push("drop");
        s.alive = false;
    }
}
impl RealtimeOutput for FakeRealtime {
    fn enter_thread(&mut self) -> Result<(), u32> {
        self.stats.mmcss.store(1, Ordering::Release);
        self.scenario.lock().unwrap().events.push("enter");
        Ok(())
    }
    fn leave_thread(&mut self) {
        self.scenario.lock().unwrap().events.push("leave");
    }
    fn wait(&mut self) -> WaitResult {
        thread::sleep(Duration::from_millis(2));
        self.waits += 1;
        if self.stop.load(Ordering::Acquire) {
            WaitResult::Stopped
        } else if self.fail_after.is_some_and(|n| self.waits >= n)
            || self.scenario.lock().unwrap().fail_now
        {
            let code = self.scenario.lock().unwrap().fail_code;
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
        assert_eq!(thread::current().name(), Some("audio control"));
        let (delay, error, fail_after) = {
            let mut s = self.scenario.lock().unwrap();
            s.events.push("open");
            s.partial = true;
            (s.delay, s.open_errors.pop_front().flatten(), s.fail_after)
        };
        thread::sleep(delay);
        if let Some(error) = error {
            return Err(error);
        }
        {
            let mut s = self.scenario.lock().unwrap();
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
        let mut s = self.scenario.lock().unwrap();
        s.events.push("start");
        s.starts += 1;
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
        self.scenario.lock().unwrap().events.push("stop");
        self.stop.store(true, Ordering::Release);
        Ok(())
    }
    fn close(&mut self) {
        let mut s = self.scenario.lock().unwrap();
        assert!(!s.alive, "close preceded the real-time half's drop");
        if s.partial {
            s.events.push("close");
            s.open = false;
            s.partial = false;
        }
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
    )
    .unwrap();
    assert_eq!(spec, None);
    (control, shared)
}
fn await_condition(mut condition: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(Instant::now() < until, "control test deadline");
        thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn lazy_start_is_deferred_and_open_is_idempotent() {
    let folder = Folder::new();
    let scenario = Arc::new(Mutex::new(Scenario::default()));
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
    control.shutdown_until(Instant::now() + Duration::from_secs(2));
    let events = &scenario.lock().unwrap().events;
    let drop_at = events.iter().position(|e| *e == "drop").unwrap();
    let close_at = events.iter().position(|e| *e == "close").unwrap();
    assert!(drop_at < close_at);
    assert!(events[..drop_at].contains(&"leave"));
}
#[test]
fn failed_open_and_start_close_and_next_open_retries() {
    let folder = Folder::new();
    let scenario = Arc::new(Mutex::new(Scenario {
        open_errors: [
            Some(OpenError {
                step: "mixFormat",
                hresult: 0x80004005,
            }),
            None,
        ]
        .into(),
        ..Scenario::default()
    }));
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
    control.shutdown_until(Instant::now() + Duration::from_secs(2));
    let folder = Folder::new();
    let scenario = Arc::new(Mutex::new(Scenario {
        start_error_at: Some(1),
        ..Scenario::default()
    }));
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
    control.shutdown_until(Instant::now() + Duration::from_secs(2));
}
#[test]
fn an_open_timeout_closes_its_late_success() {
    let folder = Folder::new();
    let scenario = Arc::new(Mutex::new(Scenario {
        delay: Duration::from_secs(4),
        ..Scenario::default()
    }));
    let (mut control, _) = start_fake(scenario.clone(), &folder, false);
    let started = Instant::now();
    assert_eq!(
        control.open(),
        Opening::Failed {
            step: "timeout",
            hresult: TIMEOUT
        }
    );
    assert!(started.elapsed() >= CONTROL_LIMIT && started.elapsed() < Duration::from_secs(4));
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
    control.shutdown_until(Instant::now() + Duration::from_secs(2));
}
#[test]
fn ended_thread_is_joined_dropped_closed_and_logged_with_hresult() {
    let folder = Folder::new();
    let scenario = Arc::new(Mutex::new(Scenario {
        fail_after: Some(5),
        fail_code: 1460,
        ..Scenario::default()
    }));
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
    control.shutdown_until(Instant::now() + Duration::from_secs(2));
}
#[test]
fn failed_tap_relaunch_closes_the_output_and_preserves_failure() {
    let folder = Folder::new();
    let scenario = Arc::new(Mutex::new(Scenario {
        start_error_at: Some(2),
        ..Scenario::default()
    }));
    let (mut control, shared) = start_fake(scenario.clone(), &folder, true);
    assert!(matches!(control.open(), Opening::Opened(_)));
    assert!(!control.start_tap(48000));
    assert_eq!(shared.failure.load(Ordering::Acquire), 0x80070005);
    assert!(!scenario.lock().unwrap().open);
    assert!(!shared.tap_active.load(Ordering::Acquire));
    control.shutdown_until(Instant::now() + Duration::from_secs(2));
}
#[test]
fn failure_while_tapping_is_logged_and_never_relaunched() {
    // Drive Host directly so FinishTap handles the failure before the periodic check.
    thread::Builder::new()
        .name("audio control".into())
        .spawn(|| {
            let folder = Folder::new();
            let scenario = Arc::new(Mutex::new(Scenario::default()));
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
        let scenario = Arc::new(Mutex::new(Scenario::default()));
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
