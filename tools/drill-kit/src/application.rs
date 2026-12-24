// SPDX-License-Identifier: GPL-3.0-or-later
//! Slice orchestration. Page and recording sources are replaceable interfaces.
use crate::{
    Check, Status, app_judge,
    desktop::{self, Desktop, Window},
    driver::Driver,
    launch, page_links,
    processes::{self, Identity, Required},
    readings, recorder,
    sound::{self, Moments, Packet, Recording},
    watch::{self, Watch},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use utai_harness::{
    Deadline, Result,
    client::{self, Client, Stamped},
    end,
    finding::Finding,
    logs,
    members::{ExpectedProgram, HeldMembers},
    plan::{Program, Stdout},
    run::{App, PreparedRun, RunFolder},
    smoke, verdict,
    wav::{self, Wav},
};
use utai_ipc::pipe::PipeSuffix;
use utai_protocol::{methods::*, types::*};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Plain,
    Tapped,
    Control,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Tapped => "tapped",
            Self::Control => "control",
        }
    }
}
#[derive(Clone, Debug)]
pub enum PinRule {
    ModulePaths,
    DataFolder { user_data: String },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserRule {
    Separate,
    IsShell,
}
#[derive(Clone, Debug)]
pub struct Engine {
    pub image: &'static str,
    pub folder: &'static str,
    pub floor: usize,
    pub pins: PinRule,
    pub browser: BrowserRule,
    /// Where the engine puts its dumps, below the folder that the shell reports as `crashDumpFolder`; empty for that
    /// folder itself. Electron reports the folder of the crash database and calls the layout inside it a detail that
    /// may change: a dump somewhere else after an upgrade is a finding for a person to look at.
    pub dumps: &'static str,
}
#[derive(Clone, Debug)]
pub struct ShellDescription {
    pub name: &'static str,
    pub image: String,
    pub log: bool,
    pub ready: bool,
    pub engine: Option<Engine>,
    pub pages: bool,
    /// The shell connects to core and to the guardian.
    pub core_link: bool,
    pub args: Vec<String>,
    pub stdout: Stdout,
}
impl ShellDescription {
    pub fn real() -> Self {
        Self::tauri()
    }
    pub fn tauri() -> Self {
        Self {
            name: "tauri",
            image: "utai-ui.exe".into(),
            log: true,
            ready: true,
            engine: Some(Engine {
                image: "msedgewebview2.exe",
                folder: "webview2",
                floor: 5,
                pins: PinRule::ModulePaths,
                browser: BrowserRule::Separate,
                dumps: "",
            }),
            pages: true,
            core_link: true,
            args: vec![],
            stdout: Stdout::Text,
        }
    }
    pub fn electron(user_data: String) -> Self {
        let engine = Engine {
            image: "utai-ui.exe",
            folder: "electron",
            floor: 4,
            pins: PinRule::DataFolder {
                user_data: user_data.clone(),
            },
            browser: BrowserRule::IsShell,
            dumps: "reports",
        };
        // The shell turns on the pages' accessibility tree itself; a switch of the engine would lock its mode.
        let args = vec![format!("--user-data-dir={user_data}")];
        Self {
            name: "electron",
            engine: Some(engine),
            args,
            stdout: Stdout::JsonLines,
            ..Self::tauri()
        }
    }
    pub fn rehearsal() -> Self {
        Self {
            name: "rehearsal",
            image: "test-child.exe".into(),
            log: false,
            ready: false,
            engine: None,
            pages: false,
            core_link: false,
            args: vec![],
            stdout: Stdout::Text,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Options {
    pub mode: Mode,
    pub output: String,
    pub guardian: PathBuf,
    pub core: PathBuf,
    pub audio: PathBuf,
    pub shell: PathBuf,
    pub description: ShellDescription,
    pub leave_guardian: bool,
}
pub struct Outcome {
    pub exit_code: u8,
    pub result: Value,
    pub media: PathBuf,
    pub root_empty: bool,
}
/// Sequence starts, retain skipped/refused evidence and persist the final verdict.
pub fn run_starts(
    modes: &[Mode],
    run_folder: &Path,
    shell: &str,
    mut start: impl FnMut(Mode) -> std::result::Result<Outcome, String>,
) -> Value {
    let mut starts = Vec::new();
    let mut stopped = false;
    for &mode in modes {
        if stopped {
            starts.push(json!({"mode":mode.name(),"exitCode":4,"expectationMet":false,"checks":[{"code":"START_SKIPPED","result":"could not judge","detail":"app root was not empty after the preceding start"}]}));
            continue;
        }
        match start(mode) {
            Ok(outcome) => {
                starts.push(json!({"mode":mode.name(),"exitCode":outcome.exit_code,"expectationMet":app_judge::start_expectation(mode.name(),&outcome.result),"checks":outcome.result["checks"]}));
                if outcome.exit_code == 3 {
                    break;
                }
                stopped = !outcome.root_empty;
            }
            Err(error) => {
                starts.push(json!({"mode":mode.name(),"exitCode":3,"expectationMet":false,"checks":[{"code":"COULD_NOT_BEGIN","result":"could not judge","detail":error}]}));
                break;
            }
        }
    }
    let mut summary = app_judge::run_summary(&starts, shell);
    if let Err(error) = fs::write(run_folder.join("run.json"), summary.to_string()) {
        summary["exitCode"] = json!(1);
        summary["expectationMet"] = json!(false);
        summary["findings"] =
            json!([{"code":"RUN_RESULT_WRITE","number":error.raw_os_error().unwrap_or(0)}]);
    }
    summary
}

pub trait Page {
    fn stream_failures(&self) -> Vec<logs::Line> {
        Vec::new()
    }
    fn attach(
        &mut self,
        folder: &Path,
        shell: u32,
        desktop: Option<&str>,
        wait: &Deadline,
    ) -> Result<Vec<String>>;
    fn windows(&mut self, shell: u32, count: usize, wait: &Deadline) -> Result<Vec<String>>;
    fn press(&mut self, window: &str, id: &str, core: &mut Client, wait: &Deadline) -> Result<i64>;
    fn set_export(&mut self, window: &str, path: &Path, wait: &Deadline) -> Result<()>;
    fn read(&mut self, window: &str, id: &str, wait: &Deadline) -> Result<String>;
    fn task_update(&mut self, _task: &Task) {}
    fn close(
        &mut self,
        window: &str,
        shell: Identity,
        guardian: &mut Client,
        wait: &Deadline,
    ) -> Result<()>;
    fn finish(&mut self, wait: &Deadline) -> Result<()>;
}
/// Allow the shell's notice relay to reach the page after the test client.
pub fn poll_reading(
    page: &mut dyn Page,
    window: &str,
    id: &str,
    code: &'static str,
    expected: impl Fn(&str) -> bool,
    overall: &Deadline,
) -> Result<Check> {
    let wait = overall.capped(
        "page reading",
        "expected relayed notice",
        Duration::from_secs(2),
    );
    let started = Instant::now();
    let mut last = String::new();
    let mut error;
    let mut obtained = false;
    loop {
        match page.read(window, id, overall) {
            Ok(value) => {
                obtained = true;
                last = value;
                error = None;
            }
            Err(failure) => {
                error = Some(failure);
            }
        }
        if expected(&last) || wait.remaining().is_zero() {
            break;
        }
        if wait.pause().is_err() || wait.remaining().is_zero() {
            break;
        }
    }
    if !obtained {
        return Err(error.unwrap_or_else(|| overall.fail("no page reading was obtained")));
    }
    let mut result = app_judge::page_reading(code, &last);
    result.detail = format!("last page {id}: {last}");
    result.numbers = json!({"last":last,"seconds":started.elapsed().as_secs_f64(),"readError":error.map(|failure|failure.to_string())});
    Ok(result)
}
pub fn is_playing(text: &str) -> bool {
    matches!(
        readings::transport(text),
        Ok(readings::Transport::Known {
            state: readings::State::Playing,
            ..
        })
    )
}
pub fn is_export_complete(text: &str) -> bool {
    readings::task(text).ok().flatten().is_some_and(|task| {
        task.state == "completed"
            && task.done == smoke::DEFAULT_FRAMES
            && task.total == Some(smoke::DEFAULT_FRAMES)
    })
}
pub struct RealPage {
    driver: Option<Driver>,
    shell_pid: u32,
    first_window_limit: Duration,
    script: &'static str,
    /// The windows are found by it.
    pub title: &'static str,
}
impl Default for RealPage {
    fn default() -> Self {
        Self::with_driver(crate::driver::SCRIPT, Duration::from_secs(30))
    }
}
impl RealPage {
    /// Fixture parameters use the product launch, attach and command paths.
    pub fn with_driver(script: &'static str, first_window_limit: Duration) -> Self {
        Self {
            driver: None,
            shell_pid: 0,
            first_window_limit,
            script,
            title: "UtaiEditor",
        }
    }
    pub fn ping(&mut self, text: &str, wait: &Deadline) -> Result<String> {
        self.ping_within(text, Duration::from_secs(1), wait)
    }
    fn ping_within(&mut self, text: &str, limit: Duration, wait: &Deadline) -> Result<String> {
        let reply = self
            .driver(wait)?
            .command("ping", json!({"text":text}), limit, wait)?;
        reply.value["data"]["text"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| wait.fail("driver ping did not answer text"))
    }

    /// Adopt the same persistent driver when testing its finalization protocol.
    pub fn from_driver(driver: Driver) -> Self {
        Self {
            driver: Some(driver),
            shell_pid: 0,
            ..Self::default()
        }
    }
    /// From now on the windows are those of this process, such as the next one of the shell.
    pub fn follow(&mut self, pid: u32) {
        self.shell_pid = pid;
    }
    fn driver(&mut self, wait: &Deadline) -> Result<&mut Driver> {
        self.driver
            .as_mut()
            .ok_or_else(|| wait.fail("page driver is not attached"))
    }
    /// Whether the driver is attached and still answers.
    pub fn answers(&self) -> bool {
        self.driver.as_ref().is_some_and(|driver| !driver.is_lost())
    }
    /// Whether the attached driver went unanswered and was given up.
    pub fn lost(&self) -> bool {
        self.driver.as_ref().is_some_and(Driver::is_lost)
    }
    /// The margin that the attached driver adds to each command limit while it waits for the answer; zero without a
    /// driver.
    pub fn answer_margin(&self) -> Duration {
        self.driver
            .as_ref()
            .map_or(Duration::ZERO, |driver| driver.answer_margin)
    }
    /// One read with its own command limit through `Driver::request`: a read that the driver refuses (`ok` false, for
    /// example `timeout` or `notFound`) is an answer, not an error. After an error, `lost` tells a driver that did not
    /// answer and is lost from any other error: the deadline (when it had already passed), the transcript, no driver
    /// attached, or a driver that ended between two commands, so that the command could not be written.
    pub fn request_read(
        &mut self,
        window: &str,
        id: &str,
        limit: Duration,
        wait: &Deadline,
    ) -> Result<Value> {
        let pid = self.shell_pid;
        Ok(self
            .driver(wait)?
            .request(
                "read",
                json!({"pid":pid,"window":window,"idOfControl":id}),
                limit,
                wait,
            )?
            .value)
    }
    /// Presses a button of the page, and gives the time at which the driver was asked to.
    pub fn press_button(&mut self, window: &str, id: &str, wait: &Deadline) -> Result<i64> {
        let pid = self.shell_pid;
        Ok(self
            .driver(wait)?
            .command(
                "press",
                json!({"pid":pid,"window":window,"idOfControl":id}),
                Duration::from_secs(15),
                wait,
            )?
            .writing_qpc)
    }
    /// Closes a window as its button for that does.
    pub fn close_window(&mut self, window: &str, wait: &Deadline) -> Result<()> {
        let pid = self.shell_pid;
        self.driver(wait)?.command(
            "close",
            json!({"pid":pid,"window":window}),
            Duration::from_secs(15),
            wait,
        )?;
        Ok(())
    }
    pub fn refresh_windows(
        &mut self,
        shell: u32,
        count: usize,
        without: &[String],
        wait: &Deadline,
    ) -> Result<Vec<String>> {
        let title = self.title;
        let reply = self.driver(wait)?.command(
            "windows",
            json!({"pid":shell,"title":title,"count":count,"without":without}),
            Duration::from_secs(30),
            wait,
        )?;
        reply.value["data"]["windows"]
            .as_array()
            .ok_or_else(|| wait.fail("driver windows list is missing"))?
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| wait.fail("driver window handle is not text"))
            })
            .collect()
    }
}
impl Page for RealPage {
    fn attach(
        &mut self,
        folder: &Path,
        shell: u32,
        desktop: Option<&str>,
        wait: &Deadline,
    ) -> Result<Vec<String>> {
        self.shell_pid = shell;
        self.driver = Some(Driver::start_script(folder, desktop, wait, self.script)?);
        // Script startup belongs to the start, before the first-window wait begins. A cold PowerShell start can be
        // slow, so the first answer gets a thirty-second command limit (with the driver's answer margin, forty
        // seconds before the driver counts as lost); other pings keep one second.
        self.ping_within("attached", Duration::from_secs(30), wait)?;
        self.windows(
            shell,
            1,
            &wait.capped("page attach", "first window", self.first_window_limit),
        )
    }
    fn windows(&mut self, shell: u32, count: usize, wait: &Deadline) -> Result<Vec<String>> {
        self.refresh_windows(shell, count, &[], wait)
    }
    fn press(
        &mut self,
        window: &str,
        id: &str,
        _core: &mut Client,
        wait: &Deadline,
    ) -> Result<i64> {
        self.press_button(window, id, wait)
    }
    fn set_export(&mut self, window: &str, path: &Path, wait: &Deadline) -> Result<()> {
        let pid = self.shell_pid;
        let path = path
            .to_str()
            .ok_or_else(|| wait.fail("export path must be UTF-8"))?;
        let reply = self.driver(wait)?.command(
            "set",
            json!({"pid":pid,"window":window,"idOfControl":"export-path","text":path}),
            Duration::from_secs(15),
            wait,
        )?;
        if reply.value["data"]["text"] != path {
            return Err(wait.fail("export-path read-back differs"));
        }
        Ok(())
    }
    fn read(&mut self, window: &str, id: &str, wait: &Deadline) -> Result<String> {
        let pid = self.shell_pid;
        self.driver(wait)?
            .command(
                "read",
                json!({"pid":pid,"window":window,"idOfControl":id}),
                Duration::from_secs(30),
                wait,
            )?
            .value["data"]["text"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| wait.fail("driver reading is not text"))
    }
    fn close(
        &mut self,
        window: &str,
        _shell: Identity,
        _guardian: &mut Client,
        wait: &Deadline,
    ) -> Result<()> {
        self.close_window(window, wait)
    }
    fn finish(&mut self, wait: &Deadline) -> Result<()> {
        if let Some(mut driver) = self.driver.take() {
            driver.quit(wait)?;
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct TestPage {
    pub ignore_stop: bool,
    pub wrong_export: bool,
    pub fail_play: bool,
    pub fail_open: bool,
    pub block_final_evidence: bool,
    pub missing_transport: bool,
    pub fail_finish: bool,
    media: Option<PathBuf>,
    pub readings: BTreeMap<String, std::collections::VecDeque<String>>,
    seq: u64,
    playing: bool,
    export: Option<PathBuf>,
    task: Option<Task>,
    opened: usize,
}
impl TestPage {
    pub fn with_faults(ignore_stop: bool, wrong_export: bool) -> Self {
        Self {
            ignore_stop,
            wrong_export,
            ..Self::default()
        }
    }
}
impl Page for TestPage {
    fn attach(
        &mut self,
        folder: &Path,
        _shell: u32,
        _desktop: Option<&str>,
        _wait: &Deadline,
    ) -> Result<Vec<String>> {
        self.opened = 1;
        self.media = Some(folder.to_path_buf());
        Ok(vec!["main".into()])
    }
    fn windows(&mut self, _shell: u32, count: usize, _wait: &Deadline) -> Result<Vec<String>> {
        Ok((1..=count)
            .map(|index| {
                if index == 1 {
                    "main".into()
                } else {
                    format!("w{index}")
                }
            })
            .collect())
    }
    fn press(
        &mut self,
        _window: &str,
        id: &str,
        core: &mut Client,
        wait: &Deadline,
    ) -> Result<i64> {
        let stamp = client::qpc(wait)?;
        match id {
            "play" | "stop" => {
                if id == "stop" && self.ignore_stop {
                    return Ok(stamp);
                }
                self.seq += 1;
                let playing = id == "play";
                let answer = core
                    .call::<TransportCommandMethod>(
                        &TransportCommand {
                            seq: self.seq,
                            op: if playing {
                                TransportOp::Play
                            } else {
                                TransportOp::Stop
                            },
                            frame: None,
                            r#loop: None,
                            stops: None,
                        },
                        wait,
                    )?
                    .value;
                if !answer.accepted {
                    return Err(wait.fail("test page transport request was refused"));
                }
                self.playing = playing;
            }
            "export" => {
                let path = self
                    .export
                    .as_ref()
                    .ok_or_else(|| wait.fail("test page export path was not set"))?;
                let path = if self.wrong_export {
                    path.with_file_name("wrong.wav")
                } else {
                    path.clone()
                };
                smoke::start_export(core, &path, wait)?;
            }
            "open-window" => self.opened += 1,
            _ => return Err(wait.fail("unknown slice button")),
        }
        Ok(stamp)
    }
    fn set_export(&mut self, _window: &str, path: &Path, _wait: &Deadline) -> Result<()> {
        self.export = Some(path.into());
        Ok(())
    }
    fn read(&mut self, window: &str, id: &str, wait: &Deadline) -> Result<String> {
        if id == "transport" && self.missing_transport {
            return Err(wait.fail("page read notFound"));
        }
        if let Some(values) = self.readings.get_mut(id)
            && let Some(value) = values.pop_front()
        {
            return Ok(value);
        }
        match id {
            "window" => Ok(if window == "main" {
                "main main {}".into()
            } else {
                format!("{window} slice {{\"from\":\"main\"}}")
            }),
            "sync" => Ok("offset 0, round trip 1 us".into()),
            "failure" => Ok(if self.fail_play {
                "IPC_PEER_GONE: test page could not send Play".into()
            } else {
                "none".into()
            }),
            "transport" => Ok(if self.playing {
                "playing at frame 0".into()
            } else {
                "stopped at frame 0".into()
            }),
            "task" => Ok(self
                .task
                .as_ref()
                .map(|task| {
                    format!(
                        "export {} {}/{}",
                        if task.state == TaskState::Completed {
                            "completed"
                        } else {
                            "running"
                        },
                        task.progress.done,
                        task.progress.total.unwrap_or(0)
                    )
                })
                .unwrap_or_else(|| "none".into())),
            _ => Err(wait.fail("unknown slice reading")),
        }
    }
    fn task_update(&mut self, task: &Task) {
        self.task = Some(task.clone());
    }
    fn close(
        &mut self,
        _window: &str,
        shell: Identity,
        guardian: &mut Client,
        wait: &Deadline,
    ) -> Result<()> {
        end::by_guardian(guardian, shell.pid, &shell.start.to_string(), Some(0), wait)
    }
    fn finish(&mut self, _wait: &Deadline) -> Result<()> {
        if self.fail_finish {
            return Err(_wait.fail("fixture page finalization failed"));
        }
        if self.block_final_evidence
            && let Some(media) = &self.media
        {
            fs::create_dir(media.join("processes-after.json"))
                .map_err(|error| _wait.os("CreateDirectoryW evidence control", error))?;
            self.block_final_evidence = false;
        }
        Ok(())
    }
    fn stream_failures(&self) -> Vec<logs::Line> {
        if self.fail_open {
            vec![logs::Line {
                file: "test-page-audio.jsonl".into(),
                number: 1,
                value: json!({"evt":"stream.openFailed","code":"AUDIO_OUTPUT_UNAVAILABLE"}),
            }]
        } else {
            Vec::new()
        }
    }
}
pub trait Capture {
    fn finish(&mut self, moments: &[Moments], frequency: u64, wait: &Deadline)
    -> Result<Recording>;
}
impl Capture for recorder::Recorder {
    fn finish(
        &mut self,
        _moments: &[Moments],
        _frequency: u64,
        wait: &Deadline,
    ) -> Result<Recording> {
        recorder::Recorder::finish(self).map_err(|error| wait.fail(error.to_string()))
    }
}
#[derive(Default)]
pub struct MadeUpCapture {
    pub long_tail: bool,
    pub stopped_early: bool,
}
impl Capture for MadeUpCapture {
    fn finish(
        &mut self,
        moments: &[Moments],
        frequency: u64,
        wait: &Deadline,
    ) -> Result<Recording> {
        let first = moments
            .first()
            .ok_or_else(|| wait.fail("synthetic recording needs a Play"))?;
        let last = moments
            .last()
            .ok_or_else(|| wait.fail("synthetic recording needs a Stop"))?;
        let to_ns = |value| {
            sound::counter_ns(value, frequency).map_err(|error| wait.fail(error.to_string()))
        };
        let start = to_ns(first.press)? - 1_200_000_000;
        let end = to_ns(last.stopped)? + 1_800_000_000;
        let phases = moments
            .iter()
            .map(|moments| {
                Ok((
                    to_ns(moments.playing)?,
                    to_ns(moments.stopped)?
                        + if self.long_tail {
                            300_000_000
                        } else {
                            20_000_000
                        },
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut packets = Vec::new();
        let mut at = start.div_euclid(10_000_000) * 10_000_000;
        while at < end {
            let samples = (0..480)
                .flat_map(|frame| {
                    let time = at + i128::from(frame) * 1_000_000_000 / 48000;
                    [if phases
                        .iter()
                        .any(|(start, end)| time >= *start && time < *end)
                    {
                        0.015625
                    } else {
                        0.0
                    }; 2]
                })
                .collect();
            packets.push(Packet {
                arrival_qpc: ((at + 2_000_000) * i128::from(frequency) / 1_000_000_000) as u64,
                device_hns: (at / 100) as u64,
                flags: 0,
                samples,
            });
            at += 10_000_000;
        }
        Ok(Recording {
            frequency,
            rate: 48000,
            channels: 2,
            endpoint_id: "fixture-endpoint".into(),
            remote: false,
            finished: !self.stopped_early,
            errors: if self.stopped_early {
                vec![crate::Error::os(
                    "recorder",
                    "IAudioCaptureClient GetNextPacketSize",
                    0x88890004,
                )]
            } else {
                Vec::new()
            },
            packets,
        })
    }
}

/// Missing or malformed sound evidence never discards the other start checks.
pub fn sound_checks(
    recording: &Recording,
    first_streams: &[Value],
    streams: &[Value],
    moments: &[Moments],
) -> Vec<Check> {
    let mut checks = Vec::new();
    if let Some(first) = moments.first() {
        match sound::first_play(recording, first_streams, *first) {
            Ok(values) => checks.extend(values),
            Err(error) => checks.push(Check::new(
                "SOUND_FIRST_ERROR",
                Status::CouldNotJudge,
                error.to_string(),
            )),
        }
    }
    if let Some(judged) = moments.get(1) {
        match sound::judge(recording, streams, *judged) {
            Ok(values) => checks.extend(values),
            Err(error) => checks.push(Check::new(
                "SOUND_JUDGE_ERROR",
                Status::CouldNotJudge,
                error.to_string(),
            )),
        }
    }
    checks
}
/// The value of a step, or `None` with the step's error kept as a finding under `code`; the stacked and crash cases use
/// it too.
pub(crate) fn retain<T>(value: Result<T>, code: &str, findings: &mut Vec<Finding>) -> Option<T> {
    match value {
        Ok(value) => Some(value),
        Err(error) => {
            findings.push(Finding::new(code, error.to_string()));
            None
        }
    }
}

type StreamSnapshots = std::sync::Arc<std::sync::Mutex<BTreeMap<i64, (Result<Vec<Value>>, f64)>>>;
/// Freeze first-Play stream evidence on the notice reader, before a slow page read returns.
fn stream_snapshot_at_stop(
    app: &App,
    core: &mut Client,
    wait: &Deadline,
) -> Result<StreamSnapshots> {
    let snapshots: StreamSnapshots = Default::default();
    let receiving = snapshots.clone();
    let folder = app.folder.root.join("logs");
    let run = app.folder.run.clone();
    let lifetime = wait.clone();
    core.set_notice_observer(
        Some(std::sync::Arc::new(move |notice| {
            let Ok(state) = utai_ipc::envelope::typed_params::<TransportStateChangedMethod>(
                &notice.value,
                "core",
            ) else {
                return;
            };
            if state.state != TransportState::Stopped {
                return;
            }
            let started = Instant::now();
            let streams = logs::read(&folder, "audio", &run, logs::Completion::Live, &lifetime)
                .map(|lines| {
                    lines
                        .into_iter()
                        .filter(|line| {
                            line.value["evt"]
                                .as_str()
                                .is_some_and(|event| event.starts_with("stream."))
                        })
                        .map(|line| line.value)
                        .collect()
                });
            if let Ok(mut captured) = receiving.lock() {
                captured.insert(notice.qpc, (streams, started.elapsed().as_secs_f64()));
            }
        })),
        wait,
    )?;
    Ok(snapshots)
}
pub(crate) fn save(folder: &Path, name: &str, value: &Value, wait: &Deadline) -> Result<()> {
    let mut file = File::create_new(folder.join(name))
        .map_err(|error| wait.os("CreateFileW run evidence", error))?;
    file.write_all(
        serde_json::to_string_pretty(value)
            .map_err(|_| wait.fail("cannot encode run evidence"))?
            .as_bytes(),
    )
    .map_err(|error| wait.os("WriteFile run evidence", error))
}
fn pause(duration: Duration, wait: &Deadline) -> Result<()> {
    let until = Instant::now() + duration;
    while Instant::now() < until {
        wait.pause()?;
    }
    Ok(())
}
pub(crate) fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |value| value.as_millis() as i64)
}
fn stage(
    current: &mut &'static str,
    next: &'static str,
    at: &mut Instant,
    seconds: &mut BTreeMap<String, f64>,
) {
    *seconds.entry((*current).into()).or_default() += at.elapsed().as_secs_f64();
    *current = next;
    *at = Instant::now();
}
pub(crate) fn check(code: &'static str, good: bool, detail: impl Into<String>) -> Check {
    Check::new(
        code,
        if good { Status::Pass } else { Status::Finding },
        detail,
    )
}
pub(crate) fn check_json(check: &Check) -> Value {
    json!({"code":check.code,"result":match check.status{Status::Pass=>"pass",Status::Finding=>"finding",Status::CouldNotJudge=>"could not judge"},"detail":check.detail,"numbers":check.numbers})
}
pub(crate) fn process_json(process: &processes::Process, root: &str) -> Value {
    json!({"pid":process.pid,"parent":process.parent,"start":process.start.ok().map(|value|value.to_string()),"image":process.image.as_ref().ok().and_then(|image|processes::relative(image,root,root).ok().flatten()),"name":process.name,"error":process.image.as_ref().err().map(|error|json!({"call":error.call,"number":error.number}))})
}
fn frequency(wait: &Deadline) -> Result<u64> {
    Ok(client::hello(wait)?.qpc_frequency as u64)
}
pub(crate) fn identity(app: &App, instance: &str, wait: &Deadline) -> Result<Identity> {
    let lines = app.logs("guardian", wait)?;
    let fields = &lines
        .iter()
        .find(|line| line.value["evt"] == "proc.started" && line.value["f"]["instance"] == instance)
        .ok_or_else(|| wait.fail("planned identity missing"))?
        .value["f"];
    Ok(Identity {
        pid: fields["pid"]
            .as_u64()
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| wait.fail("planned pid missing"))?,
        start: fields["processStartTime"]
            .as_str()
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| wait.fail("planned creation time missing"))?,
    })
}
fn memory(
    guardian: &mut Client,
    query: &std::os::windows::io::OwnedHandle,
    stage: &str,
    wait: &Deadline,
) -> Result<Value> {
    let answer = guardian
        .call::<DiagJobMembersMethod>(&Empty {}, wait)?
        .value;
    let own = launch::private_bytes(query, wait);
    Ok(
        json!({"stage":stage,"qpc":client::qpc(wait)?.to_string(),"members":answer.members,"skipped":answer.skipped,"guardian":{"privateBytes":own.as_ref().ok().map(|value|value.to_string()),"error":own.err().map(|error|error.to_string())}}),
    )
}
pub fn shell_members(description: &ShellDescription, engines: usize) -> Vec<ExpectedProgram> {
    let shell = &description.image;
    match &description.engine {
        None => vec![ExpectedProgram::new(shell, 1)],
        Some(engine) if engine.image.eq_ignore_ascii_case(shell) => {
            vec![ExpectedProgram::at_least(shell, 1 + engines)]
        }
        Some(engine) => vec![
            ExpectedProgram::new(shell, 1),
            ExpectedProgram::at_least(engine.image, engines),
        ],
    }
}

pub fn expected_members(description: &ShellDescription, engines: usize) -> Vec<ExpectedProgram> {
    let mut expected = vec![
        ExpectedProgram::new("utai-core.exe", 1),
        ExpectedProgram::new("audio.exe", 1),
    ];
    expected.extend(shell_members(description, engines));
    expected
}

pub fn shell_required(description: &ShellDescription) -> Vec<Required> {
    let floor = description.engine.as_ref().map_or(0, |engine| engine.floor);
    shell_members(description, floor)
        .into_iter()
        .map(|program| Required {
            name: program.image,
            minimum: program.count,
        })
        .collect()
}

pub fn required_programs(description: &ShellDescription) -> Vec<Required> {
    let mut required: Vec<_> = ["UtaiEditor.exe", "utai-core.exe", "audio.exe"]
        .into_iter()
        .map(|name| Required {
            name: name.into(),
            minimum: 1,
        })
        .collect();
    required.extend(shell_required(description));
    required
}

fn wait_transport(
    core: &mut Client,
    app: &App,
    page: &mut dyn Page,
    window: &str,
    state: TransportState,
    after: u64,
    wait: &Deadline,
) -> Result<Stamped<TransportChanged>> {
    loop {
        let mut audio = app.logs("audio", wait)?;
        audio.extend(page.stream_failures());
        let failure = page.read(window, "failure", wait)?;
        if let Some(check) = app_judge::playing_failure(&audio, &failure) {
            let mut error = wait.fail(check.detail);
            error.code = Some(check.code.into());
            return Err(error);
        }
        let poll = wait.capped(
            "transport notice",
            "expected sequence and state",
            Duration::from_millis(200),
        );
        match core.notice::<TransportStateChangedMethod>(&poll) {
            Ok(notice) if notice.value.state == state && notice.value.seq > after => {
                return Ok(notice);
            }
            Ok(_) => {}
            Err(error) if error.detail == "deadline reached" => {
                wait.check()?;
            }
            Err(error) => return Err(error),
        }
    }
}

pub fn execute(
    folder: RunFolder,
    options: Options,
    page: &mut dyn Page,
    capture: Option<&mut dyn Capture>,
) -> Result<Outcome> {
    execute_inner(folder, options, page, capture)
}
fn execute_inner(
    folder: RunFolder,
    options: Options,
    page: &mut dyn Page,
    mut capture: Option<&mut dyn Capture>,
) -> Result<Outcome> {
    let overall = Deadline::after(
        "slice run",
        "complete application start and judgement",
        Duration::from_secs(240),
    );
    let media = folder.media.clone();
    let root = folder.root.clone();
    let root_text = root
        .to_str()
        .ok_or_else(|| overall.fail("app root must be UTF-8"))?
        .to_string();
    let run = folder.run.as_str().to_string();
    let required = required_programs(&options.description);
    let engine = options.description.engine.as_ref();
    let engine_minimum = engine.map_or(0, |engine| {
        if options.mode == Mode::Plain {
            engine.floor
        } else {
            1
        }
    });
    let initial = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
    let prestart = processes::prestart(&initial, &root_text, &root_text, &required)
        .map_err(|error| overall.fail(error.to_string()))?;
    if !prestart.below_root.is_empty() {
        return Err(overall.fail("app root contains a live process before start"));
    }
    let notes:Vec<_>=prestart.unreadable.iter().map(|process|json!({"code":"PROCESS_PRESTART_UNREADABLE","detail":"matching name unreadable; no evidence it is below this root","process":process_json(process,&root_text)})).collect();
    let mut desktop = if options.description.engine.is_some() {
        Some(Desktop::create(&run).map_err(|error| overall.fail(error.to_string()))?)
    } else {
        None
    };
    let source = media.join("source.wav");
    let tap = media.join("tap.wav");
    let export_folder = media.join("export");
    fs::create_dir(&export_folder).map_err(|error| overall.os("CreateDirectoryW export", error))?;
    let export = export_folder.join("export.wav");
    let mut audio = options.audio.clone();
    if options.mode == Mode::Control {
        let folder = media.join("leak-program");
        fs::create_dir(&folder).map_err(|error| overall.os("CreateDirectoryW control", error))?;
        audio = folder.join("audio.exe");
        fs::copy(&options.audio, &audio)
            .map_err(|error| overall.os("CopyFileW control audio", error))?;
    }
    let mut core_program = Program::new(&options.core, "core", "core");
    core_program.ready_event = Some("core.started".into());
    let mut audio_program = Program::new(audio, "audio", "audio");
    audio_program.ready_event = Some("audio.started".into());
    audio_program.args = vec!["--output".into(), options.output.clone()];
    if options.mode != Mode::Plain {
        audio_program.args.extend([
            "--tap".into(),
            tap.to_str()
                .ok_or_else(|| overall.fail("tap path must be UTF-8"))?
                .into(),
        ]);
    }
    let mut shell_program = Program::new(&options.shell, "shell", "shell");
    shell_program.args = options.description.args.clone();
    shell_program.stdout = options.description.stdout;
    shell_program.connects = false;
    shell_program.ready_timeout_ms = 45_000;
    if options.description.log {
        shell_program.start_event = "shell.policies".into();
    }
    if options.description.ready {
        shell_program.ready_event = Some("core.connected".into());
    } else {
        shell_program.args = vec!["idle".into()];
    }
    let prepared = PreparedRun::new(
        folder,
        &options.guardian,
        vec![core_program, audio_program, shell_program],
        true,
        overall.clone(),
    )?;
    let mut query = None;
    let mut seconds = BTreeMap::<String, f64>::new();
    let began = Instant::now();
    let mut app = prepared.launch_with(|start| {
        let started = launch::prepared(
            start,
            desktop.as_ref().map(|desktop| desktop.hidden_name.as_str()),
            &overall,
        )?;
        query = Some(started.query);
        Ok(started.process)
    })?;
    seconds.insert("start".into(), began.elapsed().as_secs_f64());
    let mut checks = Vec::<Check>::new();
    let mut findings = Vec::<Finding>::new();
    let mut all_held = Vec::<HeldMembers>::new();
    let protected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
        || -> Result<Outcome> {
            let query =
                query.ok_or_else(|| overall.fail("guardian query-only start handle is missing"))?;

            let mut not_asked = Vec::<&str>::new();
            let mut memories = Vec::new();
            let mut moments = Vec::new();
            let mut streams = Vec::new();
            let mut first_streams = Vec::new();
            let mut first_snapshot_seconds = None;
            let mut recording = None;
            let mut sizes = Vec::new();
            let mut links = Vec::new();
            let mut page_records = Vec::new();
            let mut skipped_ends = Vec::new();
            let mut versions = Vec::new();
            let mut round_trip = None;
            let mut tap_frames = 0;

            let mut ending = epoch_ms();
            let mut pre_end = Vec::new();
            let mut shell_pid = 0;
            let mut guardian_client = None;
            let mut core_client = None;
            let mut phase = "start";
            let mut step_at = Instant::now();
            for (asked, name) in [
                (options.description.log, "shell log"),
                (options.description.ready, "shell ready event"),
                (options.description.engine.is_some(), "shell engine check"),
                (options.description.pages, "shell page counts"),
                (options.description.core_link, "shell core link"),
            ] {
                if !asked {
                    not_asked.push(name);
                }
            }
            let activity = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || -> Result<()> {
                    let startup_wait = overall.capped(
                        "guardian start",
                        "guardian.started",
                        Duration::from_millis(app_judge::readiness_limit_ms(&app.programs)),
                    );
                    app.wait_event("guardian", "guardian.started", |_| true, &startup_wait)?;
                    if let Some(check) =
                        app_judge::diagnostic_build(&app.logs("guardian", &startup_wait)?)
                    {
                        let mut error = startup_wait.fail(check.detail);
                        error.code = Some("COULD_NOT_BEGIN".into());
                        return Err(error);
                    }
                    app.wait_started(&startup_wait.capped(
                        "application start",
                        "planned children ready",
                        Duration::from_millis(app_judge::readiness_limit_ms(&app.programs)),
                    ))?;
                    stage(&mut phase, "connect", &mut step_at, &mut seconds);
                    let freq = frequency(&overall)?;
                    guardian_client = Some(Client::connect(
                        &app.folder.run,
                        PipeSuffix::Guardian,
                        "guardian",
                        &overall,
                    )?);
                    core_client = Some(Client::connect(
                        &app.folder.run,
                        PipeSuffix::Core,
                        "core",
                        &overall,
                    )?);
                    let guardian = guardian_client
                        .as_mut()
                        .ok_or_else(|| overall.fail("guardian client missing"))?;
                    let core = core_client
                        .as_mut()
                        .ok_or_else(|| overall.fail("core client missing"))?;
                    smoke::wait_engine_running(
                        core,
                        &overall.capped("engine", "running audio", Duration::from_secs(15)),
                    )?;
                    let shell = identity(&app, "shell", &overall)?;
                    shell_pid = shell.pid;
                    stage(&mut phase, "project", &mut step_at, &mut seconds);
                    wav::fixture(&source, smoke::DEFAULT_FRAMES as usize, &overall)?;
                    let revision =
                        smoke::new_project(core, &source, smoke::DEFAULT_FRAMES, &overall)?;
                    smoke::wait_loaded(
                        &app,
                        revision,
                        &overall.capped(
                            "project",
                            "audio.loaded with answered revision",
                            Duration::from_secs(15),
                        ),
                    )?;
                    if options.mode == Mode::Plain {
                        stage(&mut phase, "memory ready", &mut step_at, &mut seconds);
                        pause(Duration::from_secs(5), &overall)?;
                        memories.push(memory(
                            guardian,
                            &query,
                            "ready after five seconds",
                            &overall,
                        )?);
                    }
                    stage(&mut phase, "page attach", &mut step_at, &mut seconds);
                    let handles = page.attach(
                        &media,
                        shell.pid,
                        desktop.as_ref().map(|desktop| desktop.hidden_name.as_str()),
                        &overall,
                    )?;
                    let main = handles
                        .first()
                        .ok_or_else(|| overall.fail("main window handle missing"))?
                        .clone();
                    let sync_wait = overall.capped(
                        "page sync",
                        "offset clock measurement",
                        Duration::from_secs(30),
                    );
                    loop {
                        match readings::sync(&page.read(&main, "sync", &sync_wait)?)
                            .map_err(|error| sync_wait.fail(error.to_string()))?
                        {
                            readings::Sync::Measured { round_trip_us, .. } => {
                                round_trip = Some(round_trip_us);
                                break;
                            }
                            readings::Sync::Waiting => sync_wait.pause()?,
                            readings::Sync::Failed { code, .. } => {
                                return Err(sync_wait.fail(format!("page sync failed {code}")));
                            }
                        }
                    }
                    if options.mode == Mode::Plain {
                        stage(&mut phase, "open windows", &mut step_at, &mut seconds);
                        let before = app
                            .logs("shell", &overall)?
                            .iter()
                            .filter(|line| line.value["evt"] == "window.opened")
                            .count();
                        page.press(&main, "open-window", core, &overall)?;
                        page.press(&main, "open-window", core, &overall)?;
                        if options.description.pages {
                            loop {
                                let count = app
                                    .logs("shell", &overall)?
                                    .iter()
                                    .filter(|line| line.value["evt"] == "window.opened")
                                    .count();
                                if count >= before + 2 {
                                    break;
                                }
                                overall.pause()?;
                            }
                        }
                        let windows = page.windows(shell.pid, 3, &overall)?;
                        let mut ids = BTreeSet::new();
                        for window in &windows {
                            let reading = readings::window(&page.read(window, "window", &overall)?)
                                .map_err(|error| overall.fail(error.to_string()))?;
                            ids.insert(reading.id);
                        }
                        checks.push(app_judge::page_windows(&ids));
                    }
                    stage(&mut phase, "process evidence", &mut step_at, &mut seconds);
                    let held = HeldMembers::capture(
                        guardian,
                        &expected_members(&options.description, engine_minimum),
                        &overall.capped(
                            "members",
                            "complete stable members",
                            Duration::from_secs(10),
                        ),
                    )?;
                    let before =
                        processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
                    let answer = guardian
                        .call::<DiagJobMembersMethod>(&Empty {}, &overall)?
                        .value;
                    let after =
                        processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
                    let guardian_identity = Identity {
                        pid: app.guardian.process().pid,
                        start: app
                            .guardian
                            .process()
                            .creation_time(&overall)?
                            .parse()
                            .map_err(|_| overall.fail("guardian start time not numeric"))?,
                    };
                    let request = processes::Request {
                        root: &root_text,
                        base: &root_text,
                        guardian: guardian_identity,
                        shell,
                        required: &required,
                        engine: engine.map_or("", |engine| engine.image),
                        engine_minimum,
                    };
                    checks.extend(
                        processes::judge(
                            &before,
                            &after,
                            &processes::Answer::from_protocol(&answer)
                                .map_err(|error| overall.fail(error.to_string()))?,
                            &request,
                        )
                        .map_err(|error| overall.fail(error.to_string()))?,
                    );
                    let lists =
                        processes::lists(&before, &after, &root_text, &root_text, shell, &required)
                            .map_err(|error| overall.fail(error.to_string()))?;
                    save(
                        &media,
                        "processes.json",
                        &json!({"before":before.iter().map(|process|process_json(process,&root_text)).collect::<Vec<_>>(),"after":after.iter().map(|process|process_json(process,&root_text)).collect::<Vec<_>>(),"root":lists.root.iter().map(|process|process_json(process,&root_text)).collect::<Vec<_>>(),"tree":lists.tree.iter().map(|process|process_json(process,&root_text)).collect::<Vec<_>>(),"job":answer}),
                        &overall,
                    )?;
                    if let Some(engine) = engine {
                        let runtime = format!(
                            "{root_text}/app/{}/{}",
                            env!("CARGO_PKG_VERSION"),
                            engine.folder
                        );
                        checks.push(app_judge::engine_images(
                            &lists.tree,
                            shell,
                            engine.image,
                            &runtime,
                            &root_text,
                        ));
                    }
                    let expected_windows = if options.mode == Mode::Plain { 3 } else { 1 };
                    let (windows, hidden, own, enumerations): (
                        Vec<Window>,
                        String,
                        String,
                        Vec<Value>,
                    ) = if let Some(desktop) = &desktop {
                        let enumerations = desktop
                            .enumerate()
                            .map_err(|error| overall.fail(error.to_string()))?;
                        let windows = enumerations
                            .iter()
                            .flat_map(|enumeration| enumeration.windows.clone())
                            .collect();
                        let records:Vec<_>=enumerations.iter().map(|enumeration|json!({"desktop":enumeration.desktop,"returned":enumeration.returned,"error":enumeration.error,"callbacks":enumeration.callbacks,"staleSkipped":enumeration.stale_skipped})).collect();
                        (
                            windows,
                            desktop.hidden_name.clone(),
                            desktop.own_name.clone(),
                            records,
                        )
                    } else {
                        (
                            (0..expected_windows)
                                .map(|_| Window {
                                    desktop: "made-up-hidden".into(),
                                    class: "made-up-shell".into(),
                                    title: "UtaiEditor".into(),
                                    pid: shell.pid,
                                    visible: true,
                                })
                                .collect(),
                            "made-up-hidden".into(),
                            "made-up-own".into(),
                            vec![],
                        )
                    };
                    let members: Vec<_> = held
                        .members
                        .iter()
                        .map(|member| (member.pid, member.image.clone()))
                        .collect();
                    checks.extend(desktop::judge(
                        &windows,
                        &members,
                        shell.pid,
                        expected_windows,
                        &hidden,
                        &own,
                    ));
                    save(
                        &media,
                        "windows.json",
                        &json!({"source":if options.description.engine.is_some(){"EnumDesktopWindows"}else{"made up"},"ownDesktop":own,"hiddenDesktop":hidden,"enumerations":enumerations,"windows":desktop::records(&windows,&members)}),
                        &overall,
                    )?;
                    all_held.push(held);
                    if options.mode == Mode::Plain {
                        stage(&mut phase, "first play", &mut step_at, &mut seconds);
                        let first_capture = stream_snapshot_at_stop(&app, core, &overall)?;
                        let press = page.press(&main, "play", core, &overall)?;
                        let playing = wait_transport(
                            core,
                            &app,
                            page,
                            &main,
                            TransportState::Playing,
                            0,
                            &overall.capped(
                                "first play",
                                "playing notice",
                                Duration::from_secs(15),
                            ),
                        )?;
                        app.wait_event("audio", "stream.open", |_| true, &overall)?;
                        pause(Duration::from_secs(1), &overall)?;
                        page.press(&main, "stop", core, &overall)?;
                        let stopped = wait_transport(
                            core,
                            &app,
                            page,
                            &main,
                            TransportState::Stopped,
                            playing.value.seq,
                            &overall.capped(
                                "first stop",
                                "stopped notice",
                                Duration::from_secs(15),
                            ),
                        )?;
                        let captured = first_capture
                            .lock()
                            .map_err(|_| overall.fail("first stream snapshot lock poisoned"))
                            .and_then(|mut snapshots| {
                                snapshots.remove(&stopped.qpc).ok_or_else(|| {
                                    overall.fail("stream snapshot at first stopped arrival missing")
                                })
                            });
                        match captured.and_then(|(value, seconds)| {
                            first_snapshot_seconds = Some(seconds);
                            value
                        }) {
                            Ok(values) => first_streams = values,
                            Err(error) => checks.push(Check::new(
                                "SOUND_FIRST_EVIDENCE",
                                Status::CouldNotJudge,
                                error.to_string(),
                            )),
                        }
                        core.set_notice_observer(None, &overall)?;
                        moments.push(Moments {
                            press: press as u64,
                            playing: playing.qpc as u64,
                            stopped: stopped.qpc as u64,
                        });
                        pause(Duration::from_secs(2), &overall)?;
                        memories.push(memory(
                            guardian,
                            &query,
                            "after first Play and Stop",
                            &overall,
                        )?);
                        stage(&mut phase, "judged play", &mut step_at, &mut seconds);
                        let press = page.press(&main, "play", core, &overall)?;
                        let playing = wait_transport(
                            core,
                            &app,
                            page,
                            &main,
                            TransportState::Playing,
                            stopped.value.seq,
                            &overall.capped(
                                "judged play",
                                "playing notice",
                                Duration::from_secs(15),
                            ),
                        )?;
                        checks.push(poll_reading(
                            page,
                            &main,
                            "transport",
                            "PAGE_PLAYING",
                            is_playing,
                            &overall,
                        )?);
                        memories.push(memory(guardian, &query, "during judged Play", &overall)?);
                        pause(Duration::from_secs(3), &overall)?;
                        stage(&mut phase, "judged stop", &mut step_at, &mut seconds);
                        page.press(&main, "stop", core, &overall)?;
                        let stopped = wait_transport(
                            core,
                            &app,
                            page,
                            &main,
                            TransportState::Stopped,
                            playing.value.seq,
                            &overall.capped(
                                "judged stop",
                                "stopped notice",
                                Duration::from_secs(15),
                            ),
                        )?;
                        moments.push(Moments {
                            press: press as u64,
                            playing: playing.qpc as u64,
                            stopped: stopped.qpc as u64,
                        });
                        pause(Duration::from_millis(1500), &overall)?;
                        checks.push(app_judge::page_reading(
                            "PAGE_STOPPED",
                            &page.read(&main, "transport", &overall)?,
                        ));
                        memories.push(memory(guardian, &query, "after judged Stop", &overall)?);
                        stage(&mut phase, "recording end", &mut step_at, &mut seconds);
                        if let Some(capture) = capture.as_mut() {
                            match capture.finish(&moments, freq, &overall) {
                                Ok(value) => recording = Some(value),
                                Err(error) => checks.push(Check::new(
                                    "SOUND_RECORDER_EARLY",
                                    Status::CouldNotJudge,
                                    error.to_string(),
                                )),
                            }
                        }
                        streams = app
                            .logs("audio", &overall)?
                            .into_iter()
                            .filter(|line| {
                                line.value["evt"]
                                    .as_str()
                                    .is_some_and(|event| event.starts_with("stream."))
                            })
                            .map(|line| line.value)
                            .collect();
                        let held = HeldMembers::capture(
                            guardian,
                            &expected_members(&options.description, 2),
                            &overall.capped(
                                "ending members",
                                "still-running programs and helpers",
                                Duration::from_secs(10),
                            ),
                        )?;
                        pre_end = processes::snapshot()
                            .map_err(|error| overall.fail(error.to_string()))?;
                        ending = epoch_ms();
                        stage(&mut phase, "end guardian", &mut step_at, &mut seconds);
                        if !options.leave_guardian {
                            let report = end::guardian_and_members(&mut app, &held, &overall)?;
                            findings.extend(smoke::survivor_findings(&report.survivors));
                        }
                        all_held.push(held);
                    } else {
                        stage(&mut phase, "tapped play", &mut step_at, &mut seconds);
                        let press = page.press(&main, "play", core, &overall)?;
                        let playing = wait_transport(
                            core,
                            &app,
                            page,
                            &main,
                            TransportState::Playing,
                            0,
                            &overall.capped(
                                "tapped play",
                                "playing notice",
                                Duration::from_secs(15),
                            ),
                        )?;
                        smoke::wait_tap_growth(
                            &app,
                            &tap,
                            144_000,
                            &overall.capped(
                                "tap growth",
                                "three seconds of source frames",
                                Duration::from_secs(15),
                            ),
                        )?;
                        stage(&mut phase, "tapped stop", &mut step_at, &mut seconds);
                        page.press(&main, "stop", core, &overall)?;
                        let stopped = wait_transport(
                            core,
                            &app,
                            page,
                            &main,
                            TransportState::Stopped,
                            playing.value.seq,
                            &overall.capped(
                                "tapped stop",
                                "stopped notice",
                                Duration::from_secs(15),
                            ),
                        )?;
                        moments.push(Moments {
                            press: press as u64,
                            playing: playing.qpc as u64,
                            stopped: stopped.qpc as u64,
                        });
                        stage(&mut phase, "export", &mut step_at, &mut seconds);
                        let mut watch = match Watch::start(&export_folder) {
                            Ok(watch) => Some(watch),
                            Err(error) => {
                                checks.push(watch::not_ready(&error));
                                None
                            }
                        };
                        let mut evidence = watch::Evidence::default();
                        let completed_capture =
                            watch::CompletionCapture::attach(core, &export_folder, &overall)?;
                        page.set_export(&main, &export, &overall)?;
                        page.press(&main, "export", core, &overall)?;
                        let mut previous = 0;
                        let mut task_id = None;
                        let completed_times;
                        loop {
                            let task_notice = core.notice::<TaskUpdatedMethod>(&overall.capped(
                                "export",
                                "completed task with every frame",
                                Duration::from_secs(30),
                            ))?;
                            let task = task_notice.value.task;
                            if task_id.as_ref().is_some_and(|id| id != &task.task_id) {
                                return Err(overall.fail("page export changed task identity"));
                            }
                            task_id = Some(task.task_id.clone());
                            let done = smoke::check_task_progress(
                                &task,
                                smoke::DEFAULT_FRAMES,
                                previous,
                                &overall,
                            )?;
                            previous = task.progress.done;
                            page.task_update(&task);
                            if done {
                                let state = completed_capture.take(
                                    &task.task_id,
                                    Some(task_notice.qpc),
                                    &overall,
                                )?;
                                completed_times =
                                    (state.notice_qpc, state.sampled_qpc, state.snapshot_seconds);
                                evidence.at_completed = state.names;
                                break;
                            }
                        }
                        core.set_notice_observer(None, &overall)?;
                        if let Some(watch) = &mut watch {
                            while watch
                                .poll(20)
                                .map_err(|error| overall.fail(error.to_string()))?
                            {
                                overall.check()?;
                            }
                            watch
                                .stop()
                                .map_err(|error| overall.fail(error.to_string()))?;
                            evidence.ready_before_press = watch.evidence.ready_before_press;
                            evidence.overflow = watch.evidence.overflow;
                            evidence.events = watch.evidence.events.clone();
                        }
                        evidence.at_end = Watch::snapshot(&export_folder)
                            .map_err(|error| overall.fail(error.to_string()))?;
                        let task_id =
                            task_id.ok_or_else(|| overall.fail("page export task id missing"))?;
                        if watch.is_some() {
                            checks.push(
                                watch::judge(&evidence, "export.wav", &task_id)
                                    .map_err(|error| overall.fail(error.to_string()))?,
                            );
                        }
                        save(
                            &media,
                            "watch.json",
                            &json!({"readyBeforePress":evidence.ready_before_press,"overflow":evidence.overflow,"task":task_id,"completedNoticeQpc":completed_times.0.to_string(),"completedSnapshotQpc":completed_times.1.to_string(),"completedSnapshotSeconds":completed_times.2,"events":evidence.events.iter().map(|event|json!({"action":format!("{:?}",event.action),"name":event.name})).collect::<Vec<_>>(),"atCompleted":evidence.at_completed,"atEnd":evidence.at_end}),
                            &overall,
                        )?;
                        checks.push(poll_reading(
                            page,
                            &main,
                            "task",
                            "PAGE_EXPORT",
                            is_export_complete,
                            &overall,
                        )?);
                        checks.push(poll_reading(
                            page,
                            &main,
                            "failure",
                            "PAGE_FAILURE",
                            |text| text == "none",
                            &overall,
                        )?);
                        stage(&mut phase, "close shell", &mut step_at, &mut seconds);
                        // Before the goodbye of the shell, which ends core and audio too.
                        let held = HeldMembers::capture(
                            guardian,
                            &[
                                ExpectedProgram::new("utai-core.exe", 1),
                                ExpectedProgram::new("audio.exe", 1),
                            ],
                            &overall,
                        )?;
                        pre_end = processes::snapshot()
                            .map_err(|error| overall.fail(error.to_string()))?;
                        ending = epoch_ms();
                        if !options.description.core_link {
                            app.mark_external("shell");
                        }
                        page.close(&main, shell, guardian, &overall)?;
                        app.wait_event(
                            "guardian",
                            "proc.ended",
                            |line| {
                                line["f"]["instance"] == "shell"
                                    && line["f"]["exitCode"] == "0x00000000"
                            },
                            &overall.capped(
                                "shell end",
                                "shell exits zero after closing main",
                                Duration::from_secs(15),
                            ),
                        )?;
                        let engine_wait = overall.capped(
                            "engine end",
                            "earlier held engines",
                            Duration::from_secs(10),
                        );
                        let engine_started = Instant::now();
                        let mut remaining = Vec::new();
                        let mut observations = Vec::new();
                        loop {
                            remaining.clear();
                            for member in &all_held[0].members {
                                if member.pid != shell.pid
                                    && engine.is_some_and(|engine| {
                                        member.image.eq_ignore_ascii_case(engine.image)
                                    })
                                    && !member.ended(&engine_wait)?
                                {
                                    remaining.push(json!({"pid":member.pid,"start":member.start}));
                                }
                            }
                            observations.push(
                    json!({"seconds":engine_started.elapsed().as_secs_f64(),"alive":remaining}),
                );
                            if remaining.is_empty() || engine_wait.remaining().is_zero() {
                                break;
                            }
                            let _ = engine_wait.pause();
                        }
                        save(
                            &media,
                            "engines-after-shell.json",
                            &json!({"seconds":engine_started.elapsed().as_secs_f64(),"stillAlive":remaining,"observations":observations}),
                            &overall,
                        )?;
                        stage(&mut phase, "orderly end", &mut step_at, &mut seconds);
                        let ended = if options.description.core_link {
                            smoke::closed_end(&app, &held, &overall)?
                        } else {
                            // The stand-in of the rehearsal says no goodbye.
                            let pid = |image| {
                                let member = held.members.iter().find(|it| it.image == image);
                                let member = member.ok_or_else(|| overall.fail("not held"))?;
                                Ok(member.pid)
                            };
                            let expected =
                                smoke::expected_links(pid("utai-core.exe")?, pid("audio.exe")?);
                            smoke::orderly_end(
                                &mut app, guardian, core, &held, &expected, &overall,
                            )?
                        };
                        findings.extend(smoke::survivor_findings(&ended.survivors));
                        findings.extend(smoke::skipped_findings(&ended.skipped, 0));
                        skipped_ends.extend(ended.skipped.iter().map(smoke::SkippedEnd::json));
                        all_held.push(held);
                    }
                    Ok(())
                },
            ));
            seconds.insert("activity".into(), began.elapsed().as_secs_f64());
            *seconds.entry(phase.into()).or_default() += step_at.elapsed().as_secs_f64();
            let activity_succeeded = matches!(&activity, Ok(Ok(())));
            match activity {
                Ok(Ok(())) => {}
                Ok(Err(error)) if error.code.as_deref() == Some("COULD_NOT_BEGIN") => {
                    checks.push(Check::new(
                        "COULD_NOT_BEGIN",
                        Status::CouldNotJudge,
                        error.to_string(),
                    ));
                }
                Ok(Err(error)) if phase == "start" => {
                    let mut lines = Vec::new();
                    let evidence_wait = Deadline::after(
                        "startup evidence",
                        "last child log lines",
                        Duration::from_secs(2),
                    );
                    for name in ["guardian", "core", "audio", "shell"] {
                        match app.logs(name, &evidence_wait) {
                            Ok(values) => lines.extend(values),
                            Err(failure) => {
                                findings.push(Finding::new("START_LOGS", failure.to_string()))
                            }
                        }
                    }
                    let ready = app_judge::not_ready(&app.programs, &lines, &error.to_string());
                    checks.push(ready);
                    let _ = retain(
                        save(
                            &media,
                            "startup-failure.json",
                            &json!(
                                lines
                                    .iter()
                                    .rev()
                                    .take(20)
                                    .map(|line| &line.value)
                                    .collect::<Vec<_>>()
                            ),
                            &evidence_wait,
                        ),
                        "START_EVIDENCE",
                        &mut findings,
                    );
                }
                Ok(Err(error)) => findings.push(Finding::new(
                    error
                        .code
                        .as_deref()
                        .filter(|code| matches!(*code, "SOUND_OPEN_FAILED" | "PAGE_PLAY_FAILED"))
                        .unwrap_or("STEP_FAILED"),
                    format!("{phase}: {error}"),
                )),
                Err(_) => findings.push(Finding::new(
                    "STEP_PANIC",
                    format!("{phase}: panic during application step"),
                )),
            }
            let cleanup = Deadline::after(
                "final evidence",
                "guardian, members and final logs",
                Duration::from_secs(20),
            );
            let guardian_running = retain(
                app.guardian.process().exit_code(&cleanup),
                "GUARDIAN_STATUS",
                &mut findings,
            )
            .flatten()
            .is_none();
            let guardian_check = app_judge::guardian_cleanup(activity_succeeded, guardian_running);
            if guardian_check.status == Status::Finding {
                checks.push(guardian_check);
            }
            if guardian_running {
                let hold_wait = Deadline::after(
                    "cleanup membership",
                    "retain current job handles",
                    Duration::from_secs(2),
                );
                if guardian_client.is_none() {
                    guardian_client = retain(
                        Client::connect(
                            &app.folder.run,
                            PipeSuffix::Guardian,
                            "guardian",
                            &hold_wait,
                        ),
                        "CLEANUP_CLIENT",
                        &mut findings,
                    );
                }
                if let Some(guardian) = &mut guardian_client
                    && let Some(held) = retain(
                        HeldMembers::capture(guardian, &[], &hold_wait),
                        "CLEANUP_MEMBERS",
                        &mut findings,
                    )
                {
                    all_held.push(held);
                }
                ending = epoch_ms();
                if let Err(error) = app.end(&cleanup) {
                    findings.push(Finding::new("STEP_FAILED", error.to_string()));
                }
            }
            for held in &all_held {
                match held.wait_ended(&HeldMembers::after_guardian_deadline(&cleanup)) {
                    Ok(survivors) => findings.extend(smoke::survivor_findings(
                        &survivors
                            .iter()
                            .map(|member| member.identity())
                            .collect::<Vec<_>>(),
                    )),
                    Err(error) => findings.push(Finding::new("STEP_FAILED", error.to_string())),
                }
            }
            if let Err(error) = page.finish(&cleanup) {
                findings.push(Finding::new("STEP_FAILED", error.to_string()));
            }
            let scanned = retain(
                processes::scan_until_empty(
                    &root_text,
                    &root_text,
                    &required,
                    &Deadline::after(
                        "final app-root scan",
                        "no survivors",
                        Duration::from_secs(10),
                    ),
                )
                .map_err(|error| cleanup.fail(error.to_string())),
                "PROCESS_SCAN",
                &mut findings,
            );
            let root_empty = scanned.as_ref().is_some_and(Vec::is_empty);
            let remaining = scanned.unwrap_or_default();
            let guardian_start = retain(
                app.guardian
                    .process()
                    .creation_time(&cleanup)
                    .and_then(|value| {
                        value
                            .parse()
                            .map_err(|_| cleanup.fail("guardian creation time not numeric"))
                    }),
                "PROCESS_IDENTITY",
                &mut findings,
            );
            let guardian_identity = Identity {
                pid: app.guardian.process().pid,
                start: guardian_start.unwrap_or(0),
            };
            let shell_identity = Identity {
                pid: shell_pid,
                start: pre_end
                    .iter()
                    .find(|process| process.pid == shell_pid)
                    .and_then(|process| process.start.ok())
                    .unwrap_or(0),
            };
            let end_request = processes::Request {
                root: &root_text,
                base: &root_text,
                guardian: guardian_identity,
                shell: shell_identity,
                required: &required,
                engine: engine.map_or("", |engine| engine.image),
                engine_minimum: 0,
            };
            if guardian_start.is_some()
                && let Some(check) = retain(
                    processes::judge_end(&pre_end, &remaining, &end_request)
                        .map_err(|error| cleanup.fail(error.to_string())),
                    "PROCESS_END_JUDGEMENT",
                    &mut findings,
                )
            {
                checks.push(check);
            }
            retain(
                save(
                    &media,
                    "processes-after.json",
                    &json!(
                        remaining
                            .iter()
                            .map(|process| process_json(process, &root_text))
                            .collect::<Vec<_>>()
                    ),
                    &cleanup,
                ),
                "PROCESS_EVIDENCE",
                &mut findings,
            );
            if let Some(desktop) = &desktop
                && let Some(windows) = retain(
                    desktop
                        .enumerate()
                        .map_err(|error| cleanup.fail(error.to_string())),
                    "WINDOW_ENUMERATION",
                    &mut findings,
                )
                && let Some(list) = windows.first()
            {
                checks.push(app_judge::windows_ended(&list.windows, shell_pid));
            }
            if let Some(recording) = &recording {
                if let Err(error) = recorder::write(recording, &media.join("recording")) {
                    checks.push(Check::new(
                        "SOUND_RECORDING_WRITE",
                        Status::CouldNotJudge,
                        error.to_string(),
                    ));
                }
                let mut sound = sound_checks(recording, &first_streams, &streams, &moments);
                for check in &mut sound {
                    if check.code.starts_with("SOUND_FIRST") {
                        check.numbers["streamSnapshotSeconds"] = json!(first_snapshot_seconds);
                    }
                }
                checks.extend(sound);
            } else if options.output == "null" {
                checks.push(Check::new(
                    "SOUND_NULL",
                    Status::CouldNotJudge,
                    "null output supplies no audible-device evidence",
                ));
            }
            let all_lines =
                retain(app.all_logs(&cleanup), "FINAL_LOGS", &mut findings).unwrap_or_default();
            if options.mode != Mode::Control {
                checks.push(app_judge::ordinary_audio(&all_lines));
            }
            let mut process_logs = Vec::new();
            let mut streams = Vec::new();
            for stream in ["stdout", "stderr"] {
                if let Some(value) = retain(
                    audit_guardian(&app, stream, &cleanup),
                    "GUARDIAN_STREAM",
                    &mut findings,
                ) {
                    streams.push(value);
                }
            }
            for (name, event, log, policy) in [
                (
                    "guardian",
                    "guardian.started",
                    true,
                    utai_harness::audit::StreamPolicy::Empty,
                ),
                (
                    "core",
                    "core.started",
                    true,
                    utai_harness::audit::StreamPolicy::Empty,
                ),
                (
                    "audio",
                    "audio.started",
                    true,
                    utai_harness::audit::StreamPolicy::Empty,
                ),
                (
                    "shell",
                    "shell.policies",
                    options.description.log,
                    utai_harness::audit::StreamPolicy::Shell,
                ),
            ] {
                if log {
                    let own = retain(
                        logs::read(
                            &root.join("logs"),
                            name,
                            &app.folder.run,
                            app.final_completion(name),
                            &cleanup,
                        ),
                        "PROCESS_LOG_READ",
                        &mut findings,
                    )
                    .unwrap_or_default();
                    if let Some(value) = retain(
                        utai_harness::audit::process_log(
                            &root,
                            name,
                            event,
                            &app.folder.run,
                            own,
                            &cleanup,
                        ),
                        "PROCESS_LOG_AUDIT",
                        &mut findings,
                    ) {
                        process_logs.push(value);
                    }
                }
                if name != "guardian"
                    && let Some(value) = retain(
                        utai_harness::audit::child_stream(
                            &root,
                            name,
                            &app.folder.run,
                            policy,
                            &cleanup,
                        ),
                        "CHILD_STREAM",
                        &mut findings,
                    )
                {
                    streams.push(value);
                }
            }
            let log_judgement = app_judge::logs(
                &all_lines,
                &process_logs,
                &streams,
                &root_text,
                env!("CARGO_PKG_VERSION"),
                ending,
                engine,
            );
            findings.extend(log_judgement.findings);
            checks.extend(log_judgement.checks);
            versions.extend(log_judgement.versions);
            if options.mode != Mode::Plain {
                let source_wav = Wav::read(&source, &cleanup);
                let tap_wav = Wav::read(&tap, &cleanup);
                let export_wav = Wav::read(&export, &cleanup);
                match (&source_wav, &tap_wav) {
                    (Ok(source), Ok(tap)) => {
                        tap_frames = tap.frames() as u64;
                        match wav::compare_tap(
                            source,
                            tap,
                            &[wav::Part {
                                source_frame: 0,
                                minimum_frames: 96000,
                            }],
                            &cleanup,
                        ) {
                            Ok(_) => checks.push(check(
                                "TAP_BITS",
                                true,
                                "one tap part matches source from zero",
                            )),
                            Err(error) => {
                                findings.push(Finding::new("TAP_BITS", error.to_string()))
                            }
                        }
                    }
                    (_, Err(error)) => findings.push(Finding::new("TAP_WAV", error.to_string())),
                    (Err(error), _) => findings.push(Finding::new("SOURCE_WAV", error.to_string())),
                }
                match (&source_wav, &export_wav) {
                    (Ok(source), Ok(export)) => match wav::compare_export(source, export, &cleanup)
                    {
                        Ok(()) => checks.push(check(
                            "EXPORT_BITS",
                            true,
                            "whole export matches the input bits",
                        )),
                        Err(error) => findings.push(Finding::new("EXPORT_BITS", error.to_string())),
                    },
                    (_, Err(error)) => findings.push(Finding::new("EXPORT_WAV", error.to_string())),
                    _ => {}
                }
                if let (Ok(tap), Ok(export)) = (&tap_wav, &export_wav) {
                    checks.push(app_judge::tap_export(tap, export));
                }
                let core = retain(
                    identity(&app, "core", &cleanup),
                    "LINK_CORE_IDENTITY",
                    &mut findings,
                )
                .map_or(0, |value| value.pid);
                let audio = retain(
                    identity(&app, "audio", &cleanup),
                    "LINK_AUDIO_IDENTITY",
                    &mut findings,
                )
                .map_or(0, |value| value.pid);
                let expected = if options.description.core_link {
                    let test = std::process::id();
                    let mut ends = page_links::expected_process_links(core, audio, shell_pid, test);
                    ends.push(page_links::expected_shell_session(shell_pid));
                    ends
                } else {
                    smoke::expected_links(core, audio)
                };
                let context = verdict::Context {
                    tap_frames,
                    path_json_bytes: smoke::path_json_bytes(&smoke::Media {
                        source: source.clone(),
                        tap: tap.clone(),
                        export: export.clone(),
                    }),
                    members: all_held
                        .iter()
                        .map(|held| held.members.len())
                        .max()
                        .unwrap_or(0) as u64,
                };
                let byte_verdict = (|| -> Result<verdict::Verdict> {
                    Ok(if options.description.pages {
                        let expected_pages = vec![page_links::PageExpected::new(
                            "main",
                            1,
                            1,
                            &[
                                "shell.qpcSync",
                                "transport.command",
                                "transport.stateChanged",
                                "export.start",
                                "task.updated",
                            ],
                        )];
                        let (verdict, records) = page_links::judge(
                            &all_lines,
                            &expected,
                            &expected_pages,
                            &context,
                            &cleanup,
                        )?;
                        page_records = records;
                        verdict
                    } else {
                        verdict::judge(
                            &verdict::read(&all_lines, &expected),
                            &expected,
                            &verdict::table(),
                            &context,
                            &cleanup,
                        )?
                    })
                })();
                if let Some(byte_verdict) = retain(byte_verdict, "LINK_JUDGEMENT", &mut findings) {
                    sizes = byte_verdict.rows;
                    links = byte_verdict.links;
                    findings.extend(byte_verdict.findings);
                }
            } else {
                not_asked.push("link byte verdict after forced end");
            }
            if let Some(desktop) = &mut desktop {
                retain(
                    desktop
                        .close()
                        .map_err(|error| cleanup.fail(error.to_string())),
                    "DESKTOP_CLOSE",
                    &mut findings,
                );
            }
            if options.mode == Mode::Control {
                checks.push(page_links::assess_start_control(
                    &findings,
                    &checks,
                    smoke::leak_samples(&all_lines) == Some(json!(true)),
                ));
            }
            findings.extend(
                checks
                    .iter()
                    .filter(|check| check.status == Status::Finding)
                    .map(|check| Finding::new(check.code, &check.detail)),
            );
            app_judge::deduplicate(&mut findings);
            let exit_code = app_judge::start_exit(&checks, &findings);
            let result = json!({"runId":run,"mode":options.mode.name(),"exitCode":exit_code,"checks":checks.iter().map(check_json).collect::<Vec<_>>(),"findings":findings.iter().map(Finding::json).collect::<Vec<_>>(),"notAsked":not_asked,"notes":notes,"seconds":seconds,"sizes":sizes,"links":links,"pages":page_records,"skippedEnds":skipped_ends,"memory":memories,"pinVersions":versions,"roundTripUs":round_trip,"tapFrames":tap_frames,"moments":moments.iter().map(|moments|json!({"pressQpc":moments.press.to_string(),"playingQpc":moments.playing.to_string(),"stoppedQpc":moments.stopped.to_string()})).collect::<Vec<_>>(),"survivors":remaining.iter().map(|process|process_json(process,&root_text)).collect::<Vec<_>>()});
            let mut result = result;
            app_judge::record_shell(&mut result, options.description.name);
            if let Some(leak) = smoke::leak_samples(&all_lines) {
                result["leakSamples"] = leak;
            }
            let mut exit_code = exit_code;
            if let Err(error) = save(&media, "result.json", &result, &cleanup) {
                findings.push(Finding::new("RESULT_WRITE", error.to_string()));
                if options.mode == Mode::Control {
                    checks.retain(|check| check.code != "CONTROL_LEAK");
                    checks.push(page_links::assess_start_control(
                        &findings,
                        &checks,
                        smoke::leak_samples(&all_lines) == Some(json!(true)),
                    ));
                    result["checks"] = json!(checks.iter().map(check_json).collect::<Vec<_>>());
                }
                exit_code = 1;
                result["exitCode"] = json!(exit_code);
                result["findings"] = json!(findings.iter().map(Finding::json).collect::<Vec<_>>());
                let _ = fs::write(media.join("result.json"), result.to_string());
            }
            Ok(Outcome {
                exit_code,
                result,
                media: media.clone(),
                root_empty,
            })
        },
    ));
    match protected {
        Ok(Ok(outcome)) => Ok(outcome),
        failed => {
            let detail = match failed {
                Ok(Err(error)) => error.to_string(),
                _ => "panic during start finalization".into(),
            };
            findings.push(Finding::new("FINALIZATION_FAILED", detail));
            if options.mode == Mode::Control {
                checks.retain(|check| check.code != "CONTROL_LEAK");
                checks.push(page_links::assess_start_control(&findings, &checks, false));
            }
            let cleanup = Deadline::after(
                "failed start cleanup",
                "guardian and held members exit",
                Duration::from_secs(15),
            );
            let _ = retain(app.end(&cleanup), "GUARDIAN_END", &mut findings);
            for held in &all_held {
                if let Some(survivors) =
                    retain(held.wait_ended(&cleanup), "MEMBER_WAIT", &mut findings)
                {
                    findings.extend(smoke::survivor_findings(
                        &survivors
                            .iter()
                            .map(|member| member.identity())
                            .collect::<Vec<_>>(),
                    ));
                }
            }
            let _ = retain(page.finish(&cleanup), "DRIVER_END", &mut findings);
            let scanned = retain(
                processes::scan_until_empty(
                    &root_text,
                    &root_text,
                    &required,
                    &Deadline::after(
                        "failed start scan",
                        "no root survivors",
                        Duration::from_secs(10),
                    ),
                )
                .map_err(|error| cleanup.fail(error.to_string())),
                "PROCESS_SCAN",
                &mut findings,
            );
            let root_empty = scanned.as_ref().is_some_and(Vec::is_empty);
            if let Some(desktop) = &mut desktop {
                let _ = retain(
                    desktop
                        .close()
                        .map_err(|error| cleanup.fail(error.to_string())),
                    "DESKTOP_CLOSE",
                    &mut findings,
                );
            }
            findings.extend(
                checks
                    .iter()
                    .filter(|check| check.status == Status::Finding)
                    .map(|check| Finding::new(check.code, &check.detail)),
            );
            app_judge::deduplicate(&mut findings);
            let mut result = json!({"mode":options.mode.name(),"exitCode":1,"checks":checks.iter().map(check_json).collect::<Vec<_>>(),"findings":findings.iter().map(Finding::json).collect::<Vec<_>>()});
            app_judge::record_shell(&mut result, options.description.name);
            if let Err(error) = fs::write(media.join("result.json"), result.to_string()) {
                findings.push(Finding::new(
                    "RESULT_WRITE",
                    cleanup.os("WriteFile result", error).to_string(),
                ));
                result["findings"] = json!(findings.iter().map(Finding::json).collect::<Vec<_>>());
            }
            Ok(Outcome {
                exit_code: 1,
                result,
                media,
                root_empty,
            })
        }
    }
}
fn audit_guardian(
    app: &App,
    stream: &str,
    wait: &Deadline,
) -> Result<utai_harness::audit::Streams> {
    utai_harness::audit::guardian_stream(&app.folder.root, stream, &app.folder.run, wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_and_helper_counts_share_one_entry_for_the_same_image() {
        let electron = ShellDescription::electron("webview/electron-45".into());
        for (description, count, expected) in [
            (
                ShellDescription::tauri(),
                5,
                vec![
                    ExpectedProgram::new("utai-ui.exe", 1),
                    ExpectedProgram::at_least("msedgewebview2.exe", 5),
                ],
            ),
            (
                electron.clone(),
                4,
                vec![ExpectedProgram::at_least("utai-ui.exe", 5)],
            ),
            (
                electron.clone(),
                1,
                vec![ExpectedProgram::at_least("utai-ui.exe", 2)],
            ),
            (
                electron.clone(),
                2,
                vec![ExpectedProgram::at_least("utai-ui.exe", 3)],
            ),
            (
                ShellDescription::rehearsal(),
                0,
                vec![ExpectedProgram::new("test-child.exe", 1)],
            ),
        ] {
            assert_eq!(
                format!("{:?}", shell_members(&description, count)),
                format!("{expected:?}")
            );
        }
        let required = required_programs(&electron);
        assert_eq!(
            required
                .iter()
                .map(|p| (p.name.as_str(), p.minimum))
                .collect::<Vec<_>>(),
            [
                ("UtaiEditor.exe", 1),
                ("utai-core.exe", 1),
                ("audio.exe", 1),
                ("utai-ui.exe", 5)
            ]
        );
    }
}
