// SPDX-License-Identifier: GPL-3.0-or-later
//! The start and the end of a case that does something with the main window of the whole application, whose sound goes
//! nowhere.
use crate::{
    Check, Status, app_judge,
    application::{self, Outcome, Page as _, RealPage, check, retain},
    desktop, engine, held, launch,
    processes::{self, Identity},
    shell_layout::Layout,
    stacked,
};
use serde_json::{Value, json};
use std::{
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    time::Duration,
};
use utai_harness::{
    Deadline, Result, audit,
    client::Client,
    finding::Finding,
    logs::Line,
    plan::Program,
    run::{App, PreparedRun, RunFolder},
    smoke, wav,
};
use utai_ipc::pipe::PipeSuffix;

/// The part of the limit of a case that is left for its last step and the end of the application. When the whole limit is
/// over, the watchdog of the harness ends the guardian.
const RESERVE: Duration = Duration::from_secs(30);

/// What a case has while the application runs.
pub struct Running<'a> {
    pub app: &'a App,
    pub page: &'a mut RealPage,
    /// The handle of the main window, as the page driver writes it.
    pub main: &'a str,
    pub shell: Identity,
    pub layout: &'a Layout,
    /// The desktop of the application, or `None` for that of the calling program.
    pub desktop: Option<&'a str>,
    /// Ends before the watchdog of the application does its work.
    pub wait: &'a Deadline,
}

pub trait Case {
    /// Names the case in its result and in its errors.
    const NAME: &'static str;
    /// Whether audio starts again as the plan of the product says. How often it starts is then for the case to judge.
    const AUDIO_COMES_BACK: bool = false;
    /// Whether everything is as for a user: audio and the shell start again as the plan of the product says, the shell has
    /// a link to the guardian, and the guardian has no standard streams, so it has a report window. How often the shell
    /// starts is then for the case to judge.
    const FOR_A_USER: bool = false;
    /// For the whole application, from its start to the request that ends it.
    fn limit(&self) -> Duration;
    /// The length of the project, whose source is noise of the same length.
    fn frames(&self) -> u64 {
        smoke::DEFAULT_FRAMES
    }
    /// The arguments of audio. `media` is the folder of the run.
    fn audio(&self, _media: &Path) -> Vec<String> {
        vec!["--output".into(), "null".into()]
    }
    /// Runs while the application does. An error is a finding, so a case that could not be judged says so in `judge`.
    fn steps(&mut self, running: &mut Running) -> Result<()>;
    /// Judges what `steps` saw, with every log line of the run, after the application has ended.
    fn judge(&self, lines: &[Line]) -> Vec<Check>;
    /// Whether the case itself made a process write this line, so that the rule on unexpected events must not see it.
    fn caused(&self, _line: &Line) -> bool {
        false
    }
    /// Adds what the case saw to its result.
    fn record(&self, result: &mut Value);
}

/// Runs the case on the desktop of this name, or on that of the calling program.
pub fn run<C: Case>(
    case: &mut C,
    root: &Path,
    layout: &Layout,
    desktop: Option<&str>,
) -> Result<Outcome> {
    held::keep_evidence(
        root,
        layout,
        (C::NAME, C::NAME),
        json!({"case": C::NAME}),
        |started, media| inner(case, root, layout, desktop, started, media),
    )
}

fn inner<C: Case>(
    case: &mut C,
    root: &Path,
    layout: &Layout,
    desktop: Option<&str>,
    did_start: &mut bool,
    media_out: &mut Option<PathBuf>,
) -> Result<Outcome> {
    let overall = Deadline::after(C::NAME, "the end of the case", case.limit());
    let root =
        fs::canonicalize(root).map_err(|error| overall.os("GetFullPathNameW app root", error))?;
    let root_text = root
        .to_str()
        .ok_or_else(|| overall.fail("UTF-8 app root required"))?;
    let description = &layout.description;
    let pins = &description
        .engine
        .as_ref()
        .ok_or_else(|| overall.fail("shell engine missing"))?
        .pins;
    let required = application::required_programs(description);
    let listed = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
    if !processes::prestart(&listed, root_text, root_text, &required)
        .map_err(|error| overall.fail(error.to_string()))?
        .below_root
        .is_empty()
    {
        return Err(overall.fail("a process of the app root runs already"));
    }
    let folder = RunFolder::assembled(&root, &overall)?;
    let media = folder.media.clone();
    *media_out = Some(media.clone());
    let run = folder.run.as_str().to_string();
    let mut programs = programs(&root, layout, case.audio(&media));
    if C::AUDIO_COMES_BACK || C::FOR_A_USER {
        as_planned(&root, &mut programs, "audio", &overall)?;
    }
    if C::FOR_A_USER {
        as_planned(&root, &mut programs, "shell", &overall)?;
    }
    let prepared = PreparedRun::new(
        folder,
        &root.join("UtaiEditor.exe"),
        programs,
        true,
        overall.clone(),
    )?;
    let mut app = prepared.start_with(|start| {
        let started = if C::FOR_A_USER {
            launch::without_streams(start, desktop, &overall)
        } else {
            launch::prepared(start, desktop, &overall)
        };
        Ok(started?.process)
    })?;
    *did_start = true;
    let mut page = RealPage::default();
    // Stays until the guardian has ended, so that no log tells of a lost client.
    let mut core = None::<Client>;
    let mut findings = Vec::new();
    let steps = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        let core = core.insert(Client::connect(
            &app.folder.run,
            PipeSuffix::Core,
            "core",
            &overall,
        )?);
        // The page may change the document. The next start removes the journal only if a test project is in it.
        let source = media.join("source.wav");
        wav::fixture(&source, case.frames() as usize, &overall)?;
        smoke::new_project(core, &source, case.frames(), &overall)?;
        let shell = application::identity(&app, "shell", &overall)?;
        let main = page
            .attach(&media, shell.pid, desktop, &overall)?
            .first()
            .ok_or_else(|| overall.fail("main handle missing"))?
            .clone();
        let wait = overall.capped(
            C::NAME,
            "the steps of the case",
            overall.remaining().saturating_sub(RESERVE),
        );
        case.steps(&mut Running {
            app: &app,
            page: &mut page,
            main: &main,
            shell,
            layout,
            desktop,
            wait: &wait,
        })
    }));
    match steps {
        Ok(Ok(())) => {}
        Ok(Err(error)) => findings.push(Finding::new("STEP_FAILED", error.to_string())),
        Err(_) => findings.push(Finding::new("STEP_PANIC", "the case panicked")),
    }

    let cleanup = Deadline::after(
        "cleanup",
        "no process left and the final evidence",
        Duration::from_secs(30),
    );
    let ending = application::epoch_ms();
    retain(app.end(&cleanup), "GUARDIAN_END", &mut findings);
    // The step that lost the driver has reported it.
    let lost_driver = page.lost();
    let finished = page.finish(&cleanup);
    if !lost_driver {
        retain(finished, "DRIVER_END", &mut findings);
    }
    let empty = cleanup.capped("root scan", "no remaining process", Duration::from_secs(10));
    let remaining = retain(
        processes::scan_until_empty(root_text, root_text, &required, &empty)
            .map_err(|error| cleanup.fail(error.to_string())),
        "PROCESS_SCAN",
        &mut findings,
    );
    let mut checks = Vec::new();
    let mut versions = Vec::new();
    if let Some(mut lines) = retain(app.all_logs(&cleanup), "FINAL_LOGS", &mut findings) {
        checks.extend(case.judge(&lines));
        lines.retain(|line| !case.caused(line));
        checks.push(app_judge::ordinary_audio(&lines));
        let once = started_once(C::AUDIO_COMES_BACK, C::FOR_A_USER);
        checks.push(app_judge::startup(&lines, &once));
        let (pinned, found) =
            app_judge::engine_checks(&lines, root_text, env!("CARGO_PKG_VERSION"), pins);
        checks.extend(pinned);
        versions = found;
        findings.extend(app_judge::events(&lines, ending));
    }
    if let Some((logs, streams)) = retain(
        engine::process_output(&root, &app, &cleanup),
        "LOG_AUDIT",
        &mut findings,
    ) {
        findings.extend(audit::check(&logs, &streams));
    }
    let root_empty = remaining.as_ref().is_some_and(Vec::is_empty);
    if remaining.is_some() {
        checks.push(Check::new(
            "PROCESS_END_EMPTY",
            if root_empty {
                Status::Pass
            } else {
                Status::Finding
            },
            "no process of the app root remains after the guardian ended",
        ));
    }
    findings.extend(
        checks
            .iter()
            .filter(|check| check.status == Status::Finding)
            .map(|check| Finding::new(check.code, &check.detail)),
    );
    let exit_code = if findings.is_empty() {
        stacked::round_exit(&checks)
    } else {
        1
    };
    let survivors: Vec<_> = remaining
        .iter()
        .flatten()
        .map(|process| application::process_json(process, root_text))
        .collect();
    let mut result = json!({
        "runId": run,
        "case": C::NAME,
        "exitCode": exit_code,
        "checks": checks.iter().map(application::check_json).collect::<Vec<_>>(),
        "findings": findings.iter().map(Finding::json).collect::<Vec<_>>(),
        "notAsked": ["sound: null output"],
        "pinVersions": versions,
        "survivors": survivors,
    });
    app_judge::record_shell(&mut result, description.name);
    case.record(&mut result);
    application::save(&media, "result.json", &result, &cleanup)?;
    Ok(Outcome {
        exit_code,
        result,
        media,
        root_empty,
    })
}

/// The processes that have to start exactly once. How often the others start is for the case to judge.
pub fn started_once(audio_comes_back: bool, for_a_user: bool) -> Vec<&'static str> {
    let mut once = vec!["core", "audio", "shell"];
    once.retain(|instance| match *instance {
        "audio" => !audio_comes_back,
        "shell" => !for_a_user,
        _ => true,
    });
    once
}

/// Takes over from the plan of the app root how a process connects and starts again.
pub fn as_planned(
    root: &Path,
    programs: &mut [Program],
    role: &str,
    wait: &Deadline,
) -> Result<()> {
    let folder = root.join("app").join(env!("CARGO_PKG_VERSION"));
    let text = fs::read(folder.join("plan.json"));
    let text = text.map_err(|error| wait.os("ReadFile plan.json", error))?;
    let plan = serde_json::from_slice::<Value>(&text);
    let plan = plan.map_err(|_| wait.fail("plan.json is no JSON"))?;
    let mut entries = plan["children"].as_array().into_iter().flatten();
    let entry = entries.find(|entry| entry["role"] == role);
    let taken = entry.and_then(|entry| {
        let restart = entry["restart"].as_str()?.to_owned();
        // Only the shell has a limit of its own.
        let limit = entry["readyTimeoutMs"].as_u64();
        Some((entry["connects"].as_bool()?, limit, restart))
    });
    let (connects, limit, restart) = taken
        .ok_or_else(|| wait.fail(format!("plan.json does not say how {role} starts again")))?;
    let program = programs.iter_mut().find(|program| program.role == role);
    let program =
        program.ok_or_else(|| wait.fail(format!("there is no {role} in the plan of the run")))?;
    program.connects = connects;
    program.ready_timeout_ms = limit.unwrap_or(program.ready_timeout_ms);
    program.restart = Some(restart);
    Ok(())
}

/// Runs a case on a desktop of its own that is never shown.
pub(crate) fn on_desktop<C: Case>(case: &mut C, root: &Path, layout: &Layout) -> Result<Outcome> {
    let wait = Deadline::after(C::NAME, "a desktop of its own", Duration::from_secs(10));
    let told = |error: crate::Error| wait.fail(error.to_string());
    let name = format!("{}-{}", C::NAME, std::process::id());
    let mut desktop = desktop::Desktop::create(&name).map_err(told)?;
    let outcome = run(case, root, layout, Some(&desktop.hidden_name));
    desktop.close().map_err(told)?;
    outcome
}
/// A check whose evidence can be missing, because a step before it failed.
pub(crate) fn check_seen(
    code: &'static str,
    good: Option<bool>,
    detail: impl Into<String>,
) -> Check {
    match good {
        Some(good) => check(code, good, detail),
        None => Check::new(code, Status::CouldNotJudge, detail),
    }
}
/// The process that these fields of a line of the guardian name.
pub(crate) fn identity(fields: &Value) -> Option<Identity> {
    Some(Identity {
        pid: fields["pid"].as_u64()?.try_into().ok()?,
        start: fields["processStartTime"].as_str()?.parse().ok()?,
    })
}
/// The lines of the guardian about an instance with this event, in their order.
pub(crate) fn about<'a>(lines: &'a [Line], event: &str, instance: &str) -> Vec<&'a Value> {
    let lines = lines.iter().map(|line| &line.value).filter(|line| {
        line["role"] == "guardian" && line["evt"] == event && line["f"]["instance"] == instance
    });
    lines.collect()
}

/// What the application does while one of its processes ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Playing,
    Exporting,
}
/// Three minutes, so that an export takes long enough for a process to end meanwhile, and the project plays on until the
/// next one is there.
pub(crate) const FRAMES: u64 = 180 * 48_000;
/// The longest wait before a start again is 5 s, so a start that must not come would be there by then.
pub(crate) const NO_MORE_STARTS: Duration = Duration::from_secs(8);
/// The arguments of audio, which nobody hears. A case that plays has a recording.
pub(crate) fn audio_arguments(doing: Doing, media: &Path) -> Vec<String> {
    let mut arguments = vec!["--output".into(), "null".into()];
    if doing == Doing::Playing {
        arguments.extend(["--tap".into(), tap(media).to_string_lossy().into_owned()]);
    }
    arguments
}
/// The recording of an audio process, which begins with its first Play.
pub(crate) fn tap(media: &Path) -> PathBuf {
    media.join("tap.wav")
}
pub(crate) fn export(media: &Path) -> PathBuf {
    media.join("export.wav")
}
/// The frames in a recording, by the length of its file, because the header is written at its end only.
pub(crate) fn recorded(path: &Path, wait: &Deadline) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(file) => Ok(Some(file.len().saturating_sub(56) / 8)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(wait.os("GetFileInformationByHandle tap", error)),
    }
}

fn programs(root: &Path, layout: &Layout, audio_arguments: Vec<String>) -> Vec<Program> {
    let folder = root.join("app").join(env!("CARGO_PKG_VERSION"));
    let mut core = Program::new(folder.join("utai-core.exe"), "core", "core");
    core.ready_event = Some("core.started".into());
    let mut audio = Program::new(folder.join("audio.exe"), "audio", "audio");
    audio.ready_event = Some("audio.started".into());
    audio.args = audio_arguments;
    let mut shell = Program::new(layout.exe_path(root), "shell", "shell");
    shell.args = layout.args.clone();
    shell.stdout = layout.stdout;
    shell.connects = false;
    shell.start_event = "shell.policies".into();
    shell.ready_event = Some("core.connected".into());
    shell.ready_timeout_ms = 45_000;
    vec![core, audio, shell]
}
