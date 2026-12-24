// SPDX-License-Identifier: GPL-3.0-or-later
//! A page of a muted window plays a tone: does the engine report it (ADR-0015 item 11 gate 11)? A gate that waits for
//! such a report during other tests is worth something only if the engine gives one under the mute at all.
//!
//! Its control is a shell that does not mute its windows: only there can it be seen that a leak would be noticed.
use crate::{
    Check, Error, Status, app_judge,
    application::{self, Page as _, RealPage, retain},
    desktop::Desktop,
    engine, held,
    processes::{self, Identity},
    recorder::Recorder,
    sessions::{Seen, Watch},
    shell_layout::{Layout, UNMUTED_TITLE},
    sound::{QUIET, Recording},
    stacked,
};
use serde_json::json;
use std::{
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    time::Duration,
};
use utai_harness::{
    Deadline, audit,
    client::Client,
    finding::Finding,
    logs::Line,
    plan::Program,
    run::{App, PreparedRun, RunFolder},
    smoke, wav,
};
use utai_ipc::pipe::PipeSuffix;

/// What `check_test_fixture.py` looks for too: only the fixture page has the tone.
const MARKER: &str = "utai-test-fixture";
/// The wait for the page to say that its tone plays.
const PLAYING: Duration = Duration::from_secs(10);
/// The time that the engine has for its report, once the page says that the tone plays. The tone lasts as long.
const REPORT: Duration = Duration::from_secs(2);

/// What the case saw; a step that was not reached is `None`.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    /// The last reading of the page after the press: the state of its audio context, and the highest sample of its tone.
    pub tone: Option<String>,
    pub peak: Option<String>,
    /// The number of reports in the shell's log before the press, and when the time for the report was over.
    pub before: Option<usize>,
    pub after: Option<usize>,
    pub sessions: Option<Result<Seen, Error>>,
    /// The highest sample that the processes of the shell played. Only the control listens to them.
    pub loopback: Option<Result<f32, Error>>,
}
impl Evidence {
    /// Whether the page plays a tone. A context is `running` without any sound too.
    fn plays(&self) -> bool {
        let peak = self.peak.as_ref().and_then(|peak| peak.parse().ok());
        self.tone.as_deref() == Some("running") && peak.is_some_and(|peak: f64| peak > 0.0)
    }
}

/// Whether the engine called the window of this `window.opened` muted when the shell asked it, and not muted in the
/// control. A line without an answer is neither.
pub fn opened_as_meant(opened: &Line, unmuted: bool) -> bool {
    opened.value["f"]["muted"] == !unmuted
}

/// The lines with which the shell reports a page that plays sound.
fn is_report(line: &Line) -> bool {
    line.value["role"] == "shell" && line.value["evt"] == "shell.uiAudioEmitted"
}
pub fn reports(lines: &[Line]) -> usize {
    lines.iter().filter(|line| is_report(line)).count()
}
/// The lines without the reports of the case's own tone, which the rule on unexpected events must not see: those of
/// main after the press.
pub fn without_own_reports(lines: &[Line], before: Option<usize>) -> Vec<Line> {
    let mut seen = 0;
    lines
        .iter()
        .filter(|line| {
            if !is_report(line) {
                return true;
            }
            seen += 1;
            before.is_none_or(|before| seen <= before) || line.value["f"]["windowId"] != "main"
        })
        .cloned()
        .collect()
}

/// A muted shell must report the tone and have no active session. In the control, `unmuted`, each witness must notice the
/// tone: one that does not is worth nothing in the runs of the muted shell, which is no finding on the shell.
pub fn judge(evidence: &Evidence, unmuted: bool) -> Vec<Check> {
    let playing = evidence.plays();
    let mut checks = vec![Check::new(
        "SILENCE_TONE",
        if playing {
            Status::Pass
        } else {
            // A tone that the engine never played says nothing about its reports.
            Status::CouldNotJudge
        },
        format!(
            "the page's audio context: {}; highest sample of its tone: {}",
            evidence.tone.as_deref().unwrap_or("not read"),
            evidence.peak.as_deref().unwrap_or("not read")
        ),
    )];
    if playing {
        let (status, detail) = match (evidence.before, evidence.after) {
            (Some(before), Some(after)) if after > before => {
                (Status::Pass, "the engine reported the tone")
            }
            (Some(_), Some(_)) => (
                if unmuted {
                    Status::CouldNotJudge
                } else {
                    Status::Finding
                },
                "the engine did not report the tone within two seconds",
            ),
            _ => (Status::CouldNotJudge, "the shell's log was not read"),
        };
        checks.push(Check::new("SILENCE_REPORT", status, detail));
    }
    let (status, detail) = match &evidence.sessions {
        None => (Status::CouldNotJudge, "nobody looked".into()),
        Some(Err(error)) => (Status::CouldNotJudge, error.to_string()),
        Some(Ok(seen)) => (
            match (unmuted, seen.heard()) {
                (true, true) => Status::Pass,
                (false, true) => Status::Finding,
                // The tone is longer than many looks, so a few that failed, as when a device goes away, hide nothing.
                (false, false) if seen.looks > seen.failed => Status::Pass,
                _ => Status::CouldNotJudge,
            },
            format!(
                "{} active audio session of the shell; {} looks, {} failed, {} owners unknown{}",
                if seen.heard() { "an" } else { "no" },
                seen.looks,
                seen.failed,
                seen.unknown,
                seen.error
                    .as_ref()
                    .map_or_else(String::new, |error| format!("; {error}"))
            ),
        ),
    };
    let code = if unmuted {
        "SILENCE_SESSION"
    } else {
        "SILENCE_MUTE"
    };
    checks.push(Check::new(code, status, detail));
    if unmuted {
        let (status, detail) = match &evidence.loopback {
            None => (Status::CouldNotJudge, "nobody listened".into()),
            Some(Err(error)) => (Status::CouldNotJudge, error.to_string()),
            Some(Ok(peak)) => (
                if *peak > QUIET {
                    Status::Pass
                } else {
                    Status::CouldNotJudge
                },
                format!("highest sample that the processes of the shell played: {peak:.4}"),
            ),
        };
        checks.push(Check::new("SILENCE_LOOPBACK", status, detail));
    }
    checks
}

/// The highest sample of a recording that is whole.
pub fn loudest(recording: Recording) -> Result<f32, Error> {
    if let Some(error) = recording.errors.into_iter().next() {
        return Err(error);
    }
    let samples = recording.packets.iter().flat_map(|packet| &packet.samples);
    Ok(samples.fold(0.0, |peak, sample| sample.abs().max(peak)))
}

/// Plays the tone of the fixture page in the main window. The shell has muted it, unless the layout says otherwise.
pub fn run(root: &Path, layout: &Layout) -> utai_harness::Result<application::Outcome> {
    let page = root.join("app").join(env!("CARGO_PKG_VERSION")).join("ui");
    if !fs::read_to_string(page.join("index.html")).is_ok_and(|page| page.contains(MARKER)) {
        return Err(
            Deadline::after("silence case", "the fixture page", Duration::from_secs(1))
                .fail("app root does not hold the build of pages/gates"),
        );
    }
    held::keep_evidence(
        root,
        layout,
        ("silence", "silence case"),
        json!({"case":"silence"}),
        |started, media| run_inner(root, layout, started, media),
    )
}

fn run_inner(
    root: &Path,
    layout: &Layout,
    did_start: &mut bool,
    media_out: &mut Option<PathBuf>,
) -> utai_harness::Result<application::Outcome> {
    let overall = Deadline::after(
        "silence case",
        "the report of a tone",
        Duration::from_secs(180),
    );
    let root =
        fs::canonicalize(root).map_err(|error| overall.os("GetFullPathNameW app root", error))?;
    let root_text = root
        .to_str()
        .ok_or_else(|| overall.fail("UTF-8 app root required"))?;
    let folder = RunFolder::assembled(&root, &overall)?;
    let media = folder.media.clone();
    *media_out = Some(media.clone());
    let run = folder.run.as_str().to_string();
    let programs = root.join("app").join(env!("CARGO_PKG_VERSION"));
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
        return Err(overall.fail("app root contains a process before the silence case"));
    }
    let mut desktop = Desktop::create(&run).map_err(|error| overall.fail(error.to_string()))?;
    let mut core = Program::new(programs.join("utai-core.exe"), "core", "core");
    core.ready_event = Some("core.started".into());
    let mut audio = Program::new(programs.join("audio.exe"), "audio", "audio");
    audio.ready_event = Some("audio.started".into());
    audio.args = vec!["--output".into(), "null".into()];
    let mut shell = Program::new(layout.exe_path(&root), "shell", "shell");
    shell.args = layout.args.clone();
    shell.stdout = layout.stdout;
    shell.connects = false;
    shell.start_event = "shell.policies".into();
    shell.ready_event = Some("core.connected".into());
    shell.ready_timeout_ms = 45_000;
    let prepared = PreparedRun::new(
        folder,
        &root.join("UtaiEditor.exe"),
        vec![core, audio, shell],
        true,
        overall.clone(),
    )?;
    let mut app = prepared.start_with(|start| {
        Ok(crate::launch::prepared(start, Some(&desktop.hidden_name), &overall)?.process)
    })?;
    *did_start = true;
    let mut page = RealPage::default();
    if layout.unmuted {
        page.title = UNMUTED_TITLE;
    }
    // Stays until the guardian has ended, so that no log tells of a lost client.
    let mut core = None::<Client>;
    let mut evidence = Evidence::default();
    let mut findings = Vec::new();
    let steps = catch_unwind(AssertUnwindSafe(|| -> utai_harness::Result<()> {
        let core = core.insert(Client::connect(
            &app.folder.run,
            PipeSuffix::Core,
            "core",
            &overall,
        )?);
        // The page changes the document. The next start removes the journal only if a test project is in it.
        let source = media.join("source.wav");
        wav::fixture(&source, smoke::DEFAULT_FRAMES as usize, &overall)?;
        smoke::new_project(core, &source, smoke::DEFAULT_FRAMES, &overall)?;
        let shell: Identity = application::identity(&app, "shell", &overall)?;
        // Nobody may hear the tone of a muted shell. Both shells mute a window before they load its page, ask the engine
        // whether it is muted and log the answer, so without a yes there is no press. The control without a mute needs a
        // no: with any other answer it is no control. Whether the mute holds, the watch sees.
        let opened = app.wait_event(
            "shell",
            "window.opened",
            |line| line["f"]["window"] == "main",
            &overall,
        )?;
        if !opened_as_meant(&opened, layout.unmuted) {
            let meant = if layout.unmuted { "unmuted" } else { "muted" };
            let detail = format!("the engine did not call the main window {meant}");
            return Err(overall.fail(detail));
        }
        let main = page
            .attach(&media, shell.pid, Some(&desktop.hidden_name), &overall)?
            .first()
            .ok_or_else(|| overall.fail("main handle missing"))?
            .clone();
        let watch = Watch::start(shell).map_err(|error| overall.fail(error.to_string()))?;
        let mut recorder = None;
        if layout.unmuted {
            match Recorder::of_tree(shell.pid) {
                Ok(started) => recorder = Some(started),
                // Without this witness the control has failed already, so nobody needs to hear the tone.
                Err(error) => {
                    evidence.loopback = Some(Err(error));
                    return Ok(());
                }
            }
        }
        let mut stage = Running {
            app: &app,
            page: &mut page,
            main: &main,
            core,
            watch: &watch,
            wait: &overall,
        };
        let played = play(&mut stage, &mut evidence, layout.unmuted, &overall);
        evidence.sessions = Some(watch.finish());
        evidence.loopback = recorder.map(|mut recorder| recorder.finish().and_then(loudest));
        played
    }));
    match steps {
        Ok(Ok(())) => {}
        Ok(Err(error)) => findings.push(Finding::new("STEP_FAILED", error.to_string())),
        Err(_) => findings.push(Finding::new("STEP_PANIC", "silence case panicked")),
    }

    let cleanup = Deadline::after(
        "silence cleanup",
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
    let empty = cleanup.capped(
        "silence root scan",
        "no remaining process",
        Duration::from_secs(10),
    );
    let remaining = retain(
        processes::scan_until_empty(root_text, root_text, &required, &empty)
            .map_err(|error| cleanup.fail(error.to_string())),
        "PROCESS_SCAN",
        &mut findings,
    );
    let mut checks = judge(&evidence, layout.unmuted);
    checks.extend(remaining.as_ref().map(|rows| {
        Check::new(
            "PROCESS_END_EMPTY",
            if rows.is_empty() {
                Status::Pass
            } else {
                Status::Finding
            },
            "no process of the app root remains after the guardian ended",
        )
    }));
    if let Some((logs, streams)) = retain(
        engine::process_output(&root, &app, &cleanup),
        "LOG_AUDIT",
        &mut findings,
    ) {
        findings.extend(audit::check(&logs, &streams));
    }
    let mut versions = Vec::new();
    if let Some(lines) = retain(app.all_logs(&cleanup), "FINAL_LOGS", &mut findings) {
        checks.push(app_judge::ordinary_audio(&lines));
        checks.push(app_judge::startup(&lines, &["core", "audio", "shell"]));
        let (pinned, found) =
            app_judge::engine_checks(&lines, root_text, env!("CARGO_PKG_VERSION"), pins);
        checks.extend(pinned);
        versions = found;
        findings.extend(app_judge::events(
            &without_own_reports(&lines, evidence.before),
            ending,
        ));
    }
    // Before the result is written, so that it holds a failure to close the desktop.
    retain(
        desktop
            .close()
            .map_err(|error| cleanup.fail(error.to_string())),
        "DESKTOP_CLOSE",
        &mut findings,
    );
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
    let mut not_asked = vec![
        "sound: null output".to_string(),
        "links, containment: the case is about the page's sound".to_string(),
    ];
    let mut sessions = json!(null);
    if let Some(Ok(seen)) = &evidence.sessions {
        // Nobody hears a session without a running stream, but a muted page is not expected to open one either.
        let idle = seen.owners.values().filter(|active| !**active).count();
        not_asked.push(format!(
            "processes of the shell with an audio session that was never active: {idle}, recorded only"
        ));
        let owners: Vec<_> = seen
            .owners
            .iter()
            .map(|(owner, active)| {
                json!({"pid":owner.pid,"start":owner.start.to_string(),"active":active})
            })
            .collect();
        sessions =
            json!({"looks":seen.looks,"failed":seen.failed,"unknown":seen.unknown,"owners":owners});
    }
    let survivors: Vec<_> = remaining
        .iter()
        .flatten()
        .map(|process| application::process_json(process, root_text))
        .collect();
    let mut result = json!({"runId":run,"case":"silence","exitCode":exit_code,"checks":checks.iter().map(application::check_json).collect::<Vec<_>>(),"findings":findings.iter().map(Finding::json).collect::<Vec<_>>(),"notAsked":not_asked,"tone":evidence.tone,"peak":evidence.peak,"reports":{"before":evidence.before,"after":evidence.after},"sessions":sessions,"pinVersions":versions,"survivors":survivors});
    result["unmuted"] = layout.unmuted.into();
    app_judge::record_shell(&mut result, description.name);
    application::save(&media, "result.json", &result, &cleanup)?;
    Ok(application::Outcome {
        exit_code,
        result,
        media,
        root_empty: remaining.is_some_and(|rows| rows.is_empty()),
    })
}

/// What the case asks of the running application, and the tests of a made-up one.
pub trait Stage {
    /// Presses Tone on.
    fn press(&mut self) -> utai_harness::Result<()>;
    /// Reads an output of the fixture page.
    fn read(&mut self, output: &str) -> utai_harness::Result<String>;
    /// The number of reports in the shell's log now.
    fn reports(&mut self) -> utai_harness::Result<usize>;
    /// Whether the shell has had an active audio session.
    fn heard(&mut self) -> bool;
}
struct Running<'a> {
    app: &'a App,
    page: &'a mut RealPage,
    main: &'a str,
    core: &'a mut Client,
    watch: &'a Watch,
    wait: &'a Deadline,
}
impl Stage for Running<'_> {
    fn press(&mut self) -> utai_harness::Result<()> {
        self.page
            .press(self.main, "tone-on", self.core, self.wait)
            .map(|_| ())
    }
    fn read(&mut self, output: &str) -> utai_harness::Result<String> {
        self.page.read(self.main, output, self.wait)
    }
    fn reports(&mut self) -> utai_harness::Result<usize> {
        Ok(reports(&self.app.logs("shell", self.wait)?))
    }
    fn heard(&mut self) -> bool {
        self.watch.heard()
    }
}

/// Presses Tone on, waits until the page says that it plays, and gives the engine the time of the tone to report it. An
/// active session of a muted shell means that the mute does not hold and that a person may hear the tone, so it returns
/// at once and the case ends the application. Tone off would need a page that still answers.
pub fn play(
    stage: &mut impl Stage,
    evidence: &mut Evidence,
    unmuted: bool,
    overall: &Deadline,
) -> utai_harness::Result<()> {
    evidence.before = Some(stage.reports()?);
    stage.press()?;
    let playing = overall.capped("tone", "a page that plays", PLAYING);
    loop {
        if stage.heard() && !unmuted {
            return Ok(());
        }
        evidence.tone = Some(stage.read("tone-state")?);
        evidence.peak = Some(stage.read("tone-peak")?);
        if evidence.plays() {
            break;
        }
        if playing.pause().is_err() {
            return Ok(());
        }
    }
    let report = overall.capped("tone report", "the end of the tone", REPORT);
    while report.pause().is_ok() {
        if stage.heard() && !unmuted {
            return Ok(());
        }
    }
    evidence.after = Some(stage.reports()?);
    Ok(())
}
