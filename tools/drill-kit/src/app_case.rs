// SPDX-License-Identifier: GPL-3.0-or-later
//! The start and the end of a case that does something with the main window of the whole application, whose sound goes
//! nowhere.
use crate::{
    Check, Status, app_judge,
    application::{self, Outcome, Page as _, RealPage, retain},
    engine, held, launch,
    processes::{self, Identity},
    shell_layout::Layout,
    stacked,
};
use serde_json::{Value, json};
use std::{
    fs,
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
    /// Ends before the watchdog of the application does its work.
    pub wait: &'a Deadline,
}

pub trait Case {
    /// Names the case in its result and in its errors.
    const NAME: &'static str;
    /// Whether audio starts again as the plan of the product says. How often it starts is then for the case to judge.
    const AUDIO_COMES_BACK: bool = false;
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
    if C::AUDIO_COMES_BACK {
        let audio = programs.iter_mut().find(|program| program.role == "audio");
        audio.expect("audio is in the plan").restart = Some(planned_restart(&root, &overall)?);
    }
    let prepared = PreparedRun::new(
        folder,
        &root.join("UtaiEditor.exe"),
        programs,
        true,
        overall.clone(),
    )?;
    let mut app =
        prepared.start_with(|start| Ok(launch::prepared(start, desktop, &overall)?.process))?;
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
        // The rule wants one start of each.
        let mut once = vec!["core", "audio", "shell"];
        once.retain(|instance| !(C::AUDIO_COMES_BACK && *instance == "audio"));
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

/// How audio starts again, as the plan of the app root says.
fn planned_restart(root: &Path, wait: &Deadline) -> Result<String> {
    let folder = root.join("app").join(env!("CARGO_PKG_VERSION"));
    let text = fs::read(folder.join("plan.json"));
    let text = text.map_err(|error| wait.os("ReadFile plan.json", error))?;
    let plan = serde_json::from_slice::<Value>(&text);
    let plan = plan.map_err(|_| wait.fail("plan.json is no JSON"))?;
    let mut entries = plan["children"].as_array().into_iter().flatten();
    let entry = entries.find(|entry| entry["role"] == "audio");
    let restart = entry.and_then(|entry| entry["restart"].as_str());
    restart
        .map(str::to_owned)
        .ok_or_else(|| wait.fail("plan.json does not say how audio starts again"))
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
