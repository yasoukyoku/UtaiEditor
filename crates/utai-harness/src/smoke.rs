// SPDX-License-Identifier: GPL-3.0-or-later
//! Reusable command, wait, orderly-end and judgement operations for a headless run.
use crate::{
    Deadline, Error, Result,
    audit::{self, StreamPolicy},
    client::{Client, Stamped},
    end,
    finding::Finding,
    logs::{self, Line},
    members::{ExpectedProgram, HeldMember, HeldMembers, MemberIdentity},
    plan::Program,
    run::{App, PreparedRun, RunFolder},
    verdict::{self, Context, ExpectedEnd},
    wav::{self, Part, Wav},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use utai_ipc::{RunId, pipe::PipeSuffix};
use utai_protocol::{methods::*, types::*};

pub const DEFAULT_FRAMES: u64 = 60 * 48_000;
pub struct Options {
    pub programs: PathBuf,
    pub runs: PathBuf,
    pub audio: Option<PathBuf>,
    pub frames: u64,
    pub keep: bool,
}
pub struct Outcome {
    pub exit_code: u8,
    pub result: Value,
    pub cleanup_warning: Option<String>,
}
pub struct Media {
    pub source: PathBuf,
    pub tap: PathBuf,
    pub export: PathBuf,
}
impl Media {
    pub fn in_folder(folder: &Path) -> Self {
        Self {
            source: folder.join("source.wav"),
            tap: folder.join("tap.wav"),
            export: folder.join("export.wav"),
        }
    }
}
fn timed<T>(
    seconds: &mut BTreeMap<String, f64>,
    name: &str,
    action: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let start = Instant::now();
    let result = action();
    seconds.insert(name.into(), start.elapsed().as_secs_f64());
    result
}
fn path_text(path: &Path, wait: &Deadline) -> Result<String> {
    path.to_str()
        .map(str::to_string)
        .ok_or_else(|| wait.fail("media path is not UTF-8"))
}

pub fn wait_engine_running(client: &mut Client, wait: &Deadline) -> Result<Stamped<EngineStatus>> {
    loop {
        let status = client.notice::<EngineStatusMethod>(wait)?;
        if status.value.state == EngineState::Running {
            return Ok(status);
        }
    }
}
pub fn new_project(
    client: &mut Client,
    source: &Path,
    frames: u64,
    wait: &Deadline,
) -> Result<u64> {
    let params = BTreeMap::from([
        ("wavPath".into(), Value::String(path_text(source, wait)?)),
        ("lengthFrames".into(), frames.into()),
        ("sampleRateHz".into(), wav::RATE.into()),
    ]);
    Ok(client
        .call::<DocNewTestProjectMethod>(
            &TestProject {
                template: TestTemplate::WavPlayback,
                seed: 1,
                params,
            },
            wait,
        )?
        .value
        .revision)
}
pub fn wait_loaded(app: &App, revision: u64, wait: &Deadline) -> Result<Line> {
    let name = app
        .programs
        .iter()
        .find(|p| p.role == "audio")
        .map(|p| p.log_name.as_str())
        .ok_or_else(|| wait.fail("audio description is missing"))?;
    app.wait_event(
        name,
        "audio.loaded",
        |v| v["f"]["revision"].as_u64() == Some(revision),
        wait,
    )
}
pub fn transport(
    client: &mut Client,
    seq: u64,
    op: TransportOp,
    frame: Option<i64>,
    state: TransportState,
    wait: &Deadline,
) -> Result<Stamped<TransportChanged>> {
    let answer = client
        .call::<TransportCommandMethod>(
            &TransportCommand {
                seq,
                op,
                frame,
                r#loop: None,
                stops: None,
            },
            wait,
        )?
        .value;
    if !answer.accepted || answer.state != state {
        return Err(wait.fail("transport.command was not accepted in the expected state"));
    }
    loop {
        let notice = client.notice::<TransportStateChangedMethod>(wait)?;
        if notice.value.seq == answer.seq && notice.value.state == state {
            return Ok(notice);
        }
    }
}
pub fn wait_tap_growth(app: &App, path: &Path, frames: u64, wait: &Deadline) -> Result<u64> {
    let audio_instance = app
        .programs
        .iter()
        .find(|p| p.role == "audio")
        .map(|p| p.instance.as_str())
        .ok_or_else(|| wait.fail("audio description is missing"))?;
    let bytes = frames
        .checked_mul(8)
        .and_then(|n| n.checked_add(56))
        .ok_or_else(|| wait.fail("tap size overflow"))?;
    loop {
        wait.check()?;
        match fs::metadata(path) {
            Ok(metadata) if metadata.len() >= bytes => return Ok((metadata.len() - 56) / 8),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(wait.os("GetFileInformationByHandle tap growth", e)),
        }
        let guardian = app.logs("guardian", wait)?;
        if guardian
            .iter()
            .any(|l| l.value["evt"] == "proc.ended" && l.value["f"]["instance"] == audio_instance)
        {
            return Err(wait.fail("audio ended before tap growth"));
        }
        if let Some(code) = app.guardian.process().exit_code(wait)? {
            return Err(wait.fail(format!("guardian ended before tap growth; exitCode {code}")));
        }
        wait.pause()?;
    }
}
pub fn start_export(client: &mut Client, output: &Path, wait: &Deadline) -> Result<String> {
    Ok(client
        .call::<ExportStartMethod>(
            &ExportStart {
                output_path: path_text(output, wait)?,
                format: ExportFormat::Wav,
                bit_depth: 32,
                sample_format: SampleFormat::Float,
                range_frames: None,
                include_metronome: false,
            },
            wait,
        )?
        .value
        .task_id)
}
pub fn wait_export(client: &mut Client, task: &str, frames: u64, wait: &Deadline) -> Result<Task> {
    let mut previous = 0;
    loop {
        let update = client.notice::<TaskUpdatedMethod>(wait)?.value.task;
        if update.task_id != task {
            continue;
        }
        let completed = check_task_progress(&update, frames, previous, wait)?;
        previous = update.progress.done;
        if completed {
            return Ok(update);
        }
    }
}
pub fn check_task_progress(
    task: &Task,
    frames: u64,
    previous: u64,
    wait: &Deadline,
) -> Result<bool> {
    if task.progress.done < previous
        || task.progress.done > frames
        || task.progress.total != Some(frames)
        || task.progress.unit != ProgressUnit::Frames
    {
        return Err(
            wait.fail("export task progress went backward or disagreed with its frame total")
        );
    }
    if task.state == TaskState::Completed {
        if task.progress.done != frames {
            return Err(wait.fail("completed export task did not finish every frame"));
        }
        return Ok(true);
    }
    if task.state != TaskState::Running {
        return Err(wait.fail("export task ended without completion"));
    }
    Ok(false)
}
pub fn no_partial_exports(folder: &Path, wait: &Deadline) -> Result<()> {
    for entry in fs::read_dir(folder).map_err(|e| wait.os("read_dir export media", e))? {
        let entry = entry.map_err(|e| wait.os("read_dir export entry", e))?;
        if entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("utai-partial"))
        {
            return Err(wait.fail("completed export left a .utai-partial file"));
        }
    }
    Ok(())
}
pub fn expected_links(core_pid: u32, audio_pid: u32) -> Vec<ExpectedEnd> {
    vec![
        ExpectedEnd::new("core", "audio", "core", audio_pid),
        ExpectedEnd::new("core", "test", "core", std::process::id()),
        ExpectedEnd::new("guardian", "audio", "guardian", audio_pid),
        ExpectedEnd::new("guardian", "core", "guardian", core_pid),
        ExpectedEnd::new("guardian", "test", "guardian", std::process::id()),
    ]
}
fn ended_child(app: &App, instance: &str, pid: u32, wait: &Deadline) -> Result<()> {
    app.wait_event(
        "guardian",
        "proc.ended",
        |v| {
            v["f"]["instance"] == instance
                && v["f"]["pid"].as_u64() == Some(u64::from(pid))
                && v["f"]["exitCode"] == "0x00000000"
        },
        wait,
    )?;
    Ok(())
}
/// A line that does not come within 5 s is the verdict's to find; any other failure ends the step.
pub fn wait_link(app: &App, expected: &ExpectedEnd, wait: &Deadline) -> Result<()> {
    let wait = wait.capped(
        "orderly end",
        "link.stats at surviving end",
        Duration::from_secs(5),
    );
    let name = app
        .programs
        .iter()
        .find(|p| p.role == expected.end)
        .map(|p| p.log_name.as_str())
        .unwrap_or(&expected.end);
    match app.wait_event(
        name,
        "link.stats",
        |v| v["f"]["peerPid"].as_u64() == Some(u64::from(expected.peer_pid)),
        &wait,
    ) {
        Ok(_) => Ok(()),
        Err(error) if error.timed_out => Ok(()),
        Err(error) => Err(error),
    }
}
fn planned_member<'a>(
    app: &App,
    held: &'a HeldMembers,
    role: &str,
    wait: &Deadline,
) -> Result<(String, &'a crate::members::HeldMember)> {
    let program = app
        .programs
        .iter()
        .find(|p| p.role == role)
        .ok_or_else(|| wait.fail(format!("{role} description is missing")))?;
    let lines = app.logs("guardian", wait)?;
    let fields = lines
        .iter()
        .find(|l| l.value["evt"] == "proc.started" && l.value["f"]["instance"] == program.instance)
        .map(|l| &l.value["f"])
        .ok_or_else(|| wait.fail(format!("{role} planned identity is missing")))?;
    let member = held
        .members
        .iter()
        .find(|m| {
            fields["pid"].as_u64() == Some(u64::from(m.pid))
                && fields["processStartTime"] == m.start
        })
        .ok_or_else(|| {
            wait.fail(format!(
                "{role} planned identity has no matching retained handle"
            ))
        })?;
    Ok((program.instance.clone(), member))
}
#[derive(Debug)]
pub struct SkippedEnd {
    pub instance: String,
    pub pid: u32,
    pub start: String,
    pub exit_code: String,
}
impl SkippedEnd {
    pub fn json(&self) -> Value {
        json!({"instance":self.instance,"pid":self.pid,"processStartTime":self.start,"exitCode":self.exit_code})
    }
}
#[derive(Debug)]
pub struct OrderlyEnd {
    pub survivors: Vec<MemberIdentity>,
    pub skipped: Vec<SkippedEnd>,
}
/// Callers choose the exit expected for clients that ended before orderly_end.
pub fn skipped_findings(skipped: &[SkippedEnd], expected: u32) -> Vec<Finding> {
    skipped
        .iter()
        .filter(|ended| ended.exit_code != format!("0x{expected:08X}"))
        .map(|ended| {
            Finding::new(
                "PLANNED_EXIT",
                format!(
                    "{} pid {} start {} ended with {}, expected 0x{expected:08X}",
                    ended.instance, ended.pid, ended.start, ended.exit_code
                ),
            )
        })
        .collect()
}
/// Leave one living reporter per expected link, then prove the final core end with retained handles and logs.
/// Returns the held members that are still running after the guardian exited.
pub fn orderly_end(
    app: &mut App,
    guardian: &mut Client,
    core: &mut Client,
    held: &HeldMembers,
    links: &[ExpectedEnd],
    wait: &Deadline,
) -> Result<OrderlyEnd> {
    let mut skipped = Vec::new();
    held.check_expected_alive(wait)?;
    let (audio_instance, audio) = planned_member(app, held, "audio", wait)?;
    let (core_instance, core_process) = planned_member(app, held, "core", wait)?;
    app.mark_external(&audio_instance);
    end::by_guardian(guardian, audio.pid, &audio.start, Some(0), wait)?;
    while !audio.ended(wait)? {
        wait.pause()?;
    }
    ended_child(app, &audio_instance, audio.pid, wait)?;
    for link in links
        .iter()
        .filter(|l| l.end == "core" && l.peer_pid == audio.pid)
    {
        wait_link(app, link, wait)?;
    }
    // Other planned clients, including a shell, must leave core alive to report their links.
    let starts = app.logs("guardian", wait)?;
    let others: Vec<_> = app
        .programs
        .iter()
        .filter(|p| p.role != "core" && p.role != "audio")
        .cloned()
        .collect();
    for program in others {
        let pid = starts
            .iter()
            .find(|l| {
                l.value["evt"] == "proc.started" && l.value["f"]["instance"] == program.instance
            })
            .and_then(|l| l.value["f"]["pid"].as_u64())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| wait.fail("planned client identity is missing"))?;
        if let Some(ended) = starts.iter().find(|line| {
            line.value["evt"] == "proc.ended"
                && line.value["f"]["instance"] == program.instance
                && line.value["f"]["pid"].as_u64() == Some(u64::from(pid))
        }) {
            let start = starts
                .iter()
                .find(|line| {
                    line.value["evt"] == "proc.started"
                        && line.value["f"]["instance"] == program.instance
                        && line.value["f"]["pid"].as_u64() == Some(u64::from(pid))
                })
                .and_then(|line| line.value["f"]["processStartTime"].as_str())
                .ok_or_else(|| wait.fail("skipped client creation time missing"))?;
            let exit = ended.value["f"]["exitCode"]
                .as_str()
                .ok_or_else(|| wait.fail("skipped client exit code missing"))?;
            skipped.push(SkippedEnd {
                instance: program.instance.clone(),
                pid,
                start: start.into(),
                exit_code: exit.into(),
            });
            for link in links
                .iter()
                .filter(|link| link.end == "core" && link.peer_pid == pid)
            {
                wait_link(app, link, wait)?;
            }
            continue;
        }
        let member = held
            .members
            .iter()
            .find(|m| m.pid == pid)
            .ok_or_else(|| wait.fail("planned client has no retained member handle"))?;
        app.mark_external(&program.instance);
        end::by_guardian(guardian, pid, &member.start, Some(0), wait)?;
        while !member.ended(wait)? {
            wait.pause()?;
        }
        ended_child(app, &program.instance, pid, wait)?;
        for link in links
            .iter()
            .filter(|l| l.end == "core" && l.peer_pid == pid)
        {
            wait_link(app, link, wait)?;
        }
    }
    core.close(wait)?;
    for link in links
        .iter()
        .filter(|l| l.end == "core" && l.peer_pid == std::process::id())
    {
        wait_link(app, link, wait)?;
    }
    app.mark_external(&core_instance);
    let answer = end::by_guardian(
        guardian,
        core_process.pid,
        &core_process.start,
        Some(0),
        wait,
    );
    if let Err(error) = answer
        && !matches!(error.code.as_deref(), Some("IPC_PEER_GONE") | None)
    {
        return Err(error);
    }
    while !core_process.ended(wait)? {
        wait.pause()?;
    }
    ended_child(app, &core_instance, core_process.pid, wait)?;
    let code = app.guardian.process().wait(wait)?;
    if code != 0 {
        return Err(wait.fail(format!("guardian natural exitCode {code}, expected 0")));
    }
    Ok(OrderlyEnd {
        survivors: held
            .wait_ended(&HeldMembers::after_guardian_deadline(wait))?
            .iter()
            .map(|member| member.identity())
            .collect(),
        skipped,
    })
}
/// Waits for the end of a program whose main window the user has closed: the guardian ends core and audio by itself then.
/// `held` was captured before the window was closed. Returns the ends of all planned programs, which [`skipped_findings`]
/// judges, and the held members that are still running after the guardian exited.
pub fn closed_end(app: &App, held: &HeldMembers, wait: &Deadline) -> Result<OrderlyEnd> {
    let code = app.guardian.process().wait(wait)?;
    if code != 0 {
        return Err(wait.fail(format!("guardian exitCode {code}, expected 0")));
    }
    let lines = app.logs("guardian", wait)?;
    let mut ended = Vec::new();
    for program in &app.programs {
        let fields = lines
            .iter()
            .rfind(|line| {
                line.value["evt"] == "proc.ended" && line.value["f"]["instance"] == program.instance
            })
            .map(|line| &line.value["f"])
            .ok_or_else(|| wait.fail(format!("the end of {} is in no log", program.instance)))?;
        let text = |key: &str| fields[key].as_str().unwrap_or("missing").to_owned();
        ended.push(SkippedEnd {
            instance: program.instance.clone(),
            pid: fields["pid"].as_u64().unwrap_or(0) as u32,
            start: text("processStartTime"),
            exit_code: text("exitCode"),
        });
    }
    Ok(OrderlyEnd {
        survivors: held
            .wait_ended(&HeldMembers::after_guardian_deadline(wait))?
            .iter()
            .map(|member| member.identity())
            .collect(),
        skipped: ended,
    })
}
/// Windows may add a console host for a console program; any other image is a finding.
pub fn unexpected_members(members: &[MemberIdentity]) -> Vec<Finding> {
    members
        .iter()
        .filter(|m| {
            !["utai-core.exe", "audio.exe", "conhost.exe"]
                .iter()
                .any(|name| m.image.eq_ignore_ascii_case(name))
        })
        .map(|m| {
            Finding::new(
                "JOB_UNEXPECTED_MEMBER",
                format!(
                    "{} pid {} is in the job, which holds only core, audio or a console host",
                    m.image, m.pid
                ),
            )
        })
        .collect()
}
/// Each held member that outlived the guardian is its own finding.
pub fn survivor_findings(survivors: &[MemberIdentity]) -> Vec<Finding> {
    survivors
        .iter()
        .map(|m| {
            Finding::new(
                "JOB_SURVIVOR",
                format!(
                    "{} pid {} start {} still runs after the guardian ended",
                    m.image, m.pid, m.start
                ),
            )
        })
        .collect()
}

pub struct Judgement {
    pub findings: Vec<Finding>,
    pub sizes: Vec<Value>,
    pub links: Vec<Value>,
    pub tap_parts: Vec<usize>,
    pub events: Value,
    pub leak_samples: Option<Value>,
}
/// The field is recorded with whatever value it has: a plain build must not write it at all.
pub fn leak_samples(lines: &[Line]) -> Option<Value> {
    lines
        .iter()
        .filter(|line| line.value["evt"] == "audio.started")
        .find_map(|line| line.value["f"].get("leakSamples").cloned())
}
/// The longest path that a message of this run can carry, as JSON text: the source, or the export
/// under its temporary name.
pub fn path_json_bytes(media: &Media) -> u64 {
    [&media.source, &media.export]
        .iter()
        .filter_map(|path| path.to_str())
        .map(|path| json!(path).to_string().len() as u64)
        .max()
        .unwrap_or(0)
        + ".00000000.utai-partial".len() as u64
}
/// Every independent judge runs, even after a different judge found a problem.
pub fn judge(
    app: &App,
    media: &Media,
    seek: usize,
    expected: &[ExpectedEnd],
    members: usize,
    before_end_ms: i64,
    wait: &Deadline,
) -> Judgement {
    let mut result = Judgement {
        findings: vec![],
        sizes: vec![],
        links: vec![],
        tap_parts: vec![],
        events: json!({}),
        leak_samples: None,
    };
    let source = Wav::read(&media.source, wait);
    let export = Wav::read(&media.export, wait);
    let tap = Wav::read(&media.tap, wait);
    if let Err(error) = source.as_ref() {
        result
            .findings
            .push(Finding::new("SOURCE_WAV", error.to_string()));
    }
    match (source.as_ref(), export) {
        (Ok(source), Ok(export)) => {
            if let Err(error) = wav::compare_export(source, &export, wait) {
                result
                    .findings
                    .push(Finding::new("EXPORT_BITS", error.to_string()));
            }
        }
        (_, Err(error)) => result
            .findings
            .push(Finding::new("EXPORT_WAV", error.to_string())),
        _ => {}
    }
    let tap_frames = tap.as_ref().map(|tap| tap.frames()).unwrap_or(0);
    match (source.as_ref(), tap) {
        (Ok(source), Ok(tap)) => match wav::compare_tap(
            source,
            &tap,
            &[
                Part {
                    source_frame: 0,
                    minimum_frames: 48_000,
                },
                Part {
                    source_frame: seek,
                    minimum_frames: 48_000,
                },
            ],
            wait,
        ) {
            Ok(parts) => result.tap_parts = parts,
            Err(error) => result
                .findings
                .push(Finding::new("TAP_BITS", error.to_string())),
        },
        (_, Err(error)) => result
            .findings
            .push(Finding::new("TAP_WAV", error.to_string())),
        _ => {}
    }
    let mut lines = vec![];
    let mut process_logs = vec![];
    let mut streams = vec![];
    let descriptions = std::iter::once(("guardian".to_string(), "guardian.started".to_string()))
        .chain(
            app.programs
                .iter()
                .map(|p| (p.log_name.clone(), p.start_event.clone())),
        );
    for (name, start) in descriptions {
        let completion = app.final_completion(&name);
        let own = match logs::read(
            &app.folder.root.join("logs"),
            &name,
            &app.folder.run,
            completion,
            wait,
        ) {
            Ok(lines) => lines,
            Err(error) => {
                result
                    .findings
                    .push(Finding::new("LOG_READ", error.to_string()));
                vec![]
            }
        };
        match audit::process_log(
            &app.folder.root,
            &name,
            &start,
            &app.folder.run,
            own.clone(),
            wait,
        ) {
            Ok(log) => process_logs.push(log),
            Err(error) => result
                .findings
                .push(Finding::new("LOG_READ", error.to_string())),
        }
        lines.extend(own);
    }
    let mut stream_inputs = vec![
        audit::guardian_stream(&app.folder.root, "stdout", &app.folder.run, wait),
        audit::guardian_stream(&app.folder.root, "stderr", &app.folder.run, wait),
    ];
    stream_inputs.extend(app.programs.iter().map(|p| {
        audit::child_stream(
            &app.folder.root,
            &p.instance,
            &app.folder.run,
            if p.role == "shell" {
                StreamPolicy::Shell
            } else {
                StreamPolicy::Empty
            },
            wait,
        )
    }));
    for stream in stream_inputs {
        match stream {
            Ok(stream) => streams.push(stream),
            Err(error) => result
                .findings
                .push(Finding::new("LOG_STREAM_READ", error.to_string())),
        }
    }
    result
        .findings
        .extend(audit::check(&process_logs, &streams));
    let mut counts: BTreeMap<String, BTreeMap<String, BTreeMap<String, usize>>> = BTreeMap::new();
    counts.insert("guardian".into(), BTreeMap::new());
    for program in &app.programs {
        counts.insert(program.log_name.clone(), BTreeMap::new());
    }
    result.leak_samples = leak_samples(&lines);
    for line in &lines {
        let value = &line.value;
        if let (Some(level @ ("warn" | "error")), Some(event), Some(_role)) = (
            value["lvl"].as_str(),
            value["evt"].as_str(),
            value["role"].as_str(),
        ) {
            *counts
                .entry(
                    line.file
                        .split('.')
                        .next()
                        .unwrap_or("unknown")
                        .escape_default()
                        .to_string(),
                )
                .or_default()
                .entry(level.into())
                .or_default()
                .entry(event.escape_default().to_string())
                .or_default() += 1;
        }
    }
    result.events = json!(counts);
    result
        .findings
        .extend(event_findings(&lines, before_end_ms));
    match verdict::judge(
        &verdict::read(&lines, expected),
        expected,
        &verdict::table(),
        &Context {
            tap_frames: tap_frames as u64,
            path_json_bytes: path_json_bytes(media),
            members: members as u64,
        },
        wait,
    ) {
        Ok(verdict) => {
            result.sizes = verdict.rows;
            result.links = verdict.links;
            result.findings.extend(verdict.findings);
        }
        Err(error) => result
            .findings
            .push(Finding::new("LINK_INPUT", error.to_string())),
    }
    result
}

pub fn event_findings(lines: &[Line], before_end_ms: i64) -> Vec<Finding> {
    let mut findings = Vec::new();
    for line in lines {
        let value = &line.value;
        if matches!(value["evt"].as_str(), Some("tap.failed" | "tap.overflow")) {
            findings.push(
                Finding::new("TAP_RECORDING", "audio tap failed or overflowed").location(
                    &line.file,
                    line.number,
                    "evt",
                ),
            );
        }
        if value["lvl"] == "error"
            && value["t"]
                .as_str()
                .and_then(verdict::timestamp_ms)
                .is_none_or(|t| t - 62_135_596_800_000 <= before_end_ms)
        {
            findings.push(
                Finding::new("PROCESS_ERROR", "error-level event before orderly end").location(
                    &line.file,
                    line.number,
                    "lvl",
                ),
            );
        }
    }
    findings
}
fn write_result(root: &Path, result: &Value, wait: &Deadline) -> Result<()> {
    let mut file = fs::File::create_new(root.join("result.json"))
        .map_err(|e| wait.os("CreateFileW result.json", e))?;
    file.write_all(
        serde_json::to_string_pretty(result)
            .map_err(|_| wait.fail("cannot encode result.json"))?
            .as_bytes(),
    )
    .map_err(|e| wait.os("write result.json", e))
}
fn could_not_begin(
    root: &Path,
    run: &RunId,
    error: Error,
    seconds: &BTreeMap<String, f64>,
    wait: &Deadline,
) -> Result<Outcome> {
    let result = json!({"runId":run.as_str(),"exitCode":3,"findings":[Finding::new("COULD_NOT_BEGIN", error.to_string()).json()],"seconds":seconds,"sizes":[],"links":[],"tapPartsFrames":[],"events":{}});
    write_result(root, &result, wait)?;
    Ok(Outcome {
        exit_code: 3,
        result,
        cleanup_warning: None,
    })
}
/// A pass stays a pass when its folder cannot be removed: the reason becomes a warning.
pub fn remove_passed_run(folder: RunFolder) -> Option<String> {
    folder
        .remove_passed(&Deadline::after(
            "passed cleanup",
            "owned run folder removal",
            Duration::from_secs(5),
        ))
        .err()
        .map(|error| format!("WARNING: the passed run folder was kept: {error}"))
}
pub fn run(options: Options) -> Result<Outcome> {
    let overall = Deadline::after("smoke", "complete headless run", Duration::from_secs(120));
    if options.frames == 0 || options.frames > u64::from(u32::MAX) / 8 {
        return Err(overall.fail("--frames must be positive and fit a stereo float32 RIFF file"));
    }
    let programs = fs::canonicalize(&options.programs)
        .map_err(|e| overall.os("resolve programs folder", e))?;
    let guardian = programs.join("UtaiEditor.exe");
    let core = programs.join("utai-core.exe");
    let audio = options
        .audio
        .as_ref()
        .map(|p| std::path::absolute(p).map_err(|e| overall.os("resolve audio program", e)))
        .transpose()?
        .unwrap_or_else(|| programs.join("audio.exe"));
    for (path, command) in [
        (
            &guardian,
            "cargo build --locked --offline -p utai-guardian --features diag",
        ),
        (
            &core,
            "cargo build --locked --offline -p utai-core --features diag",
        ),
        (
            &audio,
            "cargo build --locked --offline -p utai-audio-engine --features diag",
        ),
    ] {
        if !path.is_file() {
            return Err(overall.fail(format!("a required program is missing; run {command}")));
        }
    }
    fs::create_dir_all(&options.runs).map_err(|e| overall.os("CreateDirectoryW run parent", e))?;
    let folder = RunFolder::create(&options.runs, &overall)?;
    let root = folder.root.clone();
    let run = folder.run.clone();
    let media = Media::in_folder(&folder.media);
    let mut core_program = Program::new(core, "core", "core");
    core_program.ready_event = Some("core.started".into());
    let mut audio_program = Program::new(audio, "audio", "audio");
    audio_program.ready_event = Some("audio.started".into());
    audio_program.args = vec![
        "--output".into(),
        "null".into(),
        "--tap".into(),
        path_text(&media.tap, &overall)?,
    ];
    let mut seconds = BTreeMap::new();
    let started = timed(&mut seconds, "start", || {
        PreparedRun::new(
            folder,
            &guardian,
            vec![core_program, audio_program],
            true,
            overall.clone(),
        )?
        .start()
    });
    let mut app = match started {
        Ok(app) => app,
        Err(error) => return could_not_begin(&root, &run, error, &seconds, &overall),
    };
    let connected = timed(&mut seconds, "connect", || {
        let mut guardian = Client::connect(&run, PipeSuffix::Guardian, "guardian", &overall)?;
        let mut core = Client::connect(&run, PipeSuffix::Core, "core", &overall)?;
        wait_engine_running(
            &mut core,
            &overall.capped("start", "engine.status running", Duration::from_secs(15)),
        )?;
        let held = HeldMembers::capture(
            &mut guardian,
            &[
                ExpectedProgram::new("utai-core.exe", 1),
                ExpectedProgram::new("audio.exe", 1),
            ],
            &overall.capped(
                "members",
                "stable complete job membership",
                Duration::from_secs(5),
            ),
        )?;
        Ok((guardian, core, held))
    });
    let (mut guardian_client, mut core_client, held) = match connected {
        Ok(value) => value,
        Err(error) => return could_not_begin(&root, &run, error, &seconds, &overall),
    };
    let audio_pid = held
        .members
        .iter()
        .find(|m| m.image.eq_ignore_ascii_case("audio.exe"))
        .map(|m| m.pid)
        .ok_or_else(|| overall.fail("audio member missing"))?;
    let core_pid = held
        .members
        .iter()
        .find(|m| m.image.eq_ignore_ascii_case("utai-core.exe"))
        .map(|m| m.pid)
        .ok_or_else(|| overall.fail("core member missing"))?;
    let links = expected_links(core_pid, audio_pid);
    let seek = (options.frames / 2) as usize;
    let mut findings = unexpected_members(
        &held
            .members
            .iter()
            .map(HeldMember::identity)
            .collect::<Vec<_>>(),
    );
    let mut before_end_ms = i64::MAX;
    let action = (|| -> Result<OrderlyEnd> {
        timed(&mut seconds, "load", || {
            wav::fixture(&media.source, options.frames as usize, &overall)?;
            let wait = overall.capped(
                "load",
                "audio.loaded with answered revision",
                Duration::from_secs(15),
            );
            let revision = new_project(&mut core_client, &media.source, options.frames, &wait)?;
            wait_loaded(&app, revision, &wait)?;
            Ok(())
        })?;
        let first = timed(&mut seconds, "play", || {
            let wait = overall.capped(
                "play",
                "playing state and two seconds of tap growth",
                Duration::from_secs(15),
            );
            transport(
                &mut core_client,
                1,
                TransportOp::Play,
                None,
                TransportState::Playing,
                &wait,
            )?;
            wait_tap_growth(&app, &media.tap, 96_000, &wait)
        })?;
        timed(&mut seconds, "seek", || {
            let wait = overall.capped(
                "seek",
                "playing seek and two more seconds of tap growth",
                Duration::from_secs(15),
            );
            transport(
                &mut core_client,
                2,
                TransportOp::Seek,
                Some(seek as i64),
                TransportState::Playing,
                &wait,
            )?;
            wait_tap_growth(&app, &media.tap, first + 96_000, &wait)?;
            Ok(())
        })?;
        timed(&mut seconds, "stop", || {
            transport(
                &mut core_client,
                3,
                TransportOp::Stop,
                None,
                TransportState::Stopped,
                &overall.capped(
                    "stop",
                    "stopped state and finished tap",
                    Duration::from_secs(10),
                ),
            )?;
            Ok(())
        })?;
        timed(&mut seconds, "export", || {
            let wait = overall.capped(
                "export",
                "completed float32 export task",
                Duration::from_secs(40),
            );
            let task = start_export(&mut core_client, &media.export, &wait)?;
            wait_export(&mut core_client, &task, options.frames, &wait)?;
            no_partial_exports(&app.folder.media, &wait)
        })?;
        before_end_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| overall.fail("system clock is before Unix epoch"))?
            .as_millis() as i64;
        timed(&mut seconds, "end", || {
            orderly_end(
                &mut app,
                &mut guardian_client,
                &mut core_client,
                &held,
                &links,
                &overall.capped(
                    "orderly end",
                    "quiet links and guardian exit",
                    Duration::from_secs(25),
                ),
            )
        })
    })();
    let survivors = match action {
        Ok(report) => {
            findings.extend(skipped_findings(&report.skipped, 0));
            report.survivors
        }
        Err(error) => {
            findings.push(Finding::new("STEP_FAILED", error.to_string()));
            if let Err(error) = app.end(&Deadline::after(
                "give up",
                "guardian exit through held handle",
                Duration::from_secs(5),
            )) {
                findings.push(Finding::new("CLEANUP_FAILED", error.to_string()));
            }
            match held.wait_ended(&Deadline::after(
                "give up",
                "held job member exits",
                Duration::from_secs(10),
            )) {
                Ok(survivors) => survivors.iter().map(|m| m.identity()).collect(),
                Err(error) => {
                    findings.push(Finding::new("CLEANUP_FAILED", error.to_string()));
                    vec![]
                }
            }
        }
    };
    findings.extend(survivor_findings(&survivors));
    let judged = timed(&mut seconds, "judge", || {
        Ok(judge(
            &app,
            &media,
            seek,
            &links,
            held.members.len(),
            before_end_ms,
            &overall,
        ))
    })?;
    findings.extend(judged.findings);
    let exit_code = u8::from(!findings.is_empty());
    let survivors: Vec<_> = survivors
        .iter()
        .map(|m| json!({"image":m.image,"pid":m.pid,"start":m.start}))
        .collect();
    let mut result = json!({"runId":run.as_str(),"exitCode":exit_code,"findings":findings.iter().map(Finding::json).collect::<Vec<_>>(),
        "sizes":judged.sizes,"links":judged.links,"tapPartsFrames":judged.tap_parts,"seconds":seconds,"events":judged.events,"survivors":survivors});
    if let Some(value) = judged.leak_samples {
        result["leakSamples"] = value;
    }
    write_result(&root, &result, &overall)?;
    drop(core_client);
    drop(guardian_client);
    let App {
        folder, guardian, ..
    } = app;
    drop(guardian);
    let cleanup_warning = if exit_code == 0 && !options.keep {
        remove_passed_run(folder)
    } else {
        None
    };
    Ok(Outcome {
        exit_code,
        result,
        cleanup_warning,
    })
}

pub fn render(result: &Value) -> String {
    let mut text =
        String::from("link | end | method | messages in/out | bytes in/out | largest | ceiling\n");
    if let Some(rows) = result["sizes"].as_array() {
        for row in rows {
            text.push_str(&format!(
                "{} | {} | {} | {}/{} | {}/{} | {} | {}\n",
                row["link"].as_str().unwrap_or("?"),
                row["end"].as_str().unwrap_or("?"),
                row["method"].as_str().unwrap_or("?"),
                row["msgsIn"],
                row["msgsOut"],
                row["bytesIn"],
                row["bytesOut"],
                row["maxBytes"],
                row["ceiling"]
            ));
        }
    }
    if let Some(links) = result["links"].as_array() {
        for link in links {
            text.push_str(&format!("{} {}: total {} / budget {}; bytes/s {} / CONTROL_TRAFFIC_BYTES_PER_SEC {}; unsent {}; waits {}; discarded {}\n", link["link"].as_str().unwrap_or("?"), link["end"].as_str().unwrap_or("?"), link["totalBytes"], link["budget"], link["bytesPerSecond"], link["CONTROL_TRAFFIC_BYTES_PER_SEC"], link["unsentFrames"], link["inboundWaits"], link["discardedEvents"]));
        }
    }
    text.push_str(&format!("result {}\n", result));
    text
}
