// SPDX-License-Identifier: GPL-3.0-or-later
//! The clock record on its way to the pages of a shell: `clock-stress` reads one place while it is written at full
//! speed, `clock` follows a playing record through lost renderers, a lost engine and new writers. Both use the clock
//! test page and a test child in the place of audio's clock pipe.
use crate::{
    Check, Status, app_judge,
    application::{self, Outcome, Page as _, RealPage, retain},
    crash,
    desktop::{self, Desktop},
    engine, held,
    processes::{self, Identity, Required},
    readings,
    shell_layout::Layout,
};
use serde_json::{Value, json};
use std::{
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline, Result, audit,
    client::{self, Client},
    end,
    finding::Finding,
    logs::Line,
    plan::Program,
    run::{App, PreparedRun, RunFolder},
};
use utai_ipc::pipe::PipeSuffix;

mod course;
pub mod judge;
pub mod page;
mod stress;
pub mod writer;

pub use course::{Options, run as run_course};
pub use stress::run as run_stress;

use judge::{Evidence, Gate, Look, NoMapping, PageId, Reading, Sight, Source};
use page::Answer;
use writer::{Kind, Writer};

/// Only the clock test page has this title.
const MARKER: &str = "<title>Clock test page</title>";
/// The time for the answer to a press that has no work of its own.
const ANSWER: Duration = Duration::from_secs(15);

/// A window as the driver knows it, and the page that it has now.
#[derive(Clone)]
struct Window {
    handle: String,
    page: PageId,
}

/// The running application with its test page.
struct Session<'a> {
    app: &'a App,
    page: &'a mut RealPage,
    guardian: Client,
    shell: Identity,
    layout: &'a Layout,
    root: &'a str,
    required: &'a [Required],
    desktop: &'a str,
    media: &'a Path,
    child: &'a Path,
    sights: &'a mut Vec<Sight>,
    /// The clock of the case; the times of the evidence count from here.
    begun: Instant,
    /// How many writers with an epoch of their own were started.
    epochs: u32,
    wait: &'a Deadline,
}
impl Session<'_> {
    fn now(&self) -> i64 {
        self.begun.elapsed().as_millis() as i64
    }
    fn data<T>(&self, parsed: std::result::Result<T, crate::Error>) -> Result<T> {
        parsed.map_err(|error| self.wait.fail(error.to_string()))
    }
    fn read(&mut self, window: &Window, id: &str) -> Result<String> {
        self.page.read(&window.handle, id, self.wait)
    }
    /// Reads an output until `good`. A page that is just being loaded has none, which is no error here.
    fn read_until(
        &mut self,
        handle: &str,
        id: &str,
        wait: &Deadline,
        good: impl Fn(&str) -> bool,
    ) -> Result<String> {
        loop {
            let limit = Duration::from_secs(1);
            let value = self.page.request_read(handle, id, limit, self.wait)?;
            if let Some(text) = value["data"]["text"].as_str().filter(|text| good(text)) {
                return Ok(text.into());
            }
            wait.pause()?;
        }
    }
    /// Looks whether the page is visible. A hidden one ends the steps: there is nothing to judge any more.
    fn sight(&mut self, window: &Window) -> Result<()> {
        let state = self.read(window, "visibility")?;
        let changes = self.read(window, "visibility-changes")?;
        let changes = changes
            .parse()
            .map_err(|_| self.wait.fail("the number of visibility changes"))?;
        self.sights.push(Sight {
            page: window.page.clone(),
            state,
            changes,
        });
        let gate = judge::visible(self.sights);
        if gate.closed {
            Err(self.wait.fail(gate.check.detail))
        } else {
            Ok(())
        }
    }
    /// Waits for a page that nobody has pressed a button of and that has its clock mapping, so it is not the one before
    /// a reload if somebody had pressed `read` there.
    fn ready(&mut self, handle: &str, page: PageId) -> Result<Window> {
        let wait = self
            .wait
            .capped("clock page", "a new page", Duration::from_secs(30));
        self.read_until(handle, "read-answer", &wait, |text| text == "none")?;
        self.read_until(handle, "sync", &wait, |text| text.starts_with("offset "))?;
        let window = Window {
            handle: handle.into(),
            page,
        };
        self.sight(&window)?;
        Ok(window)
    }
    /// The windows that are open now, by the ids that they show. `without` are handles that are gone or will be.
    fn windows(&mut self, count: usize, without: &[String]) -> Result<Vec<(String, String)>> {
        let pid = self.shell.pid;
        let handles = self.page.refresh_windows(pid, count, without, self.wait)?;
        let mut windows = Vec::new();
        for handle in handles {
            let wait =
                self.wait
                    .capped("clock page", "the id of a window", Duration::from_secs(30));
            let shown = self.read_until(&handle, "window", &wait, |_| true)?;
            windows.push((self.data(readings::window(&shown))?.id, handle));
        }
        // `main` comes before the numbered ones, and there are never ten of those.
        windows.sort();
        Ok(windows)
    }
    /// Puts the windows so that none covers another one fully.
    fn spread(&self, handles: impl Iterator<Item = String>) -> Result<()> {
        let handles: Vec<isize> = handles.filter_map(|handle| handle.parse().ok()).collect();
        let placed = desktop::spread(self.desktop, &handles, Duration::from_secs(5));
        placed.map_err(|error| self.wait.fail(error.to_string()))
    }
    /// Opens the next window from the first one and waits for its page.
    fn open(&mut self, windows: &mut Vec<Window>) -> Result<()> {
        let main = windows[0].clone();
        let id = self.given(&main, "open-window")?;
        let all = self.windows(windows.len() + 1, &[])?;
        self.spread(all.iter().map(|(_, handle)| handle.clone()))?;
        let (_, handle) = all
            .iter()
            .find(|(window, _)| *window == id)
            .ok_or_else(|| self.wait.fail(format!("the handle of {id}")))?;
        let page = PageId {
            window: id,
            engine: main.page.engine,
            load: 1,
        };
        windows.push(self.ready(handle, page)?);
        Ok(())
    }

    /// Presses a button and waits for the answer to this press, which has the number after the one that is shown: a new
    /// page begins at 1 again. The counters are those before the press and after the answer.
    fn ask(
        &mut self,
        window: &Window,
        button: &str,
        limit: Duration,
    ) -> Result<(i64, i64, Answer)> {
        let id = format!("{button}-answer");
        let shown = self.read(window, &id)?;
        let press = self.data(page::answer(&shown))?.press() + 1;
        let before = client::qpc(self.wait)?;
        self.press(window, button)?;
        let wait = self
            .wait
            .capped("clock page", &format!("the answer to {button}"), limit);
        loop {
            let shown = self.read(window, &id)?;
            let after = client::qpc(self.wait)?;
            let answer = self.data(page::answer(&shown))?;
            if answer.press() == press && !matches!(answer, Answer::Waiting(_)) {
                return Ok((before, after, answer));
            }
            wait.pause()?;
        }
    }
    fn press(&mut self, window: &Window, button: &str) -> Result<()> {
        self.page
            .press(&window.handle, button, &mut self.guardian, self.wait)
            .map(|_| ())
    }
    /// The answer to a press that must not fail.
    fn given(&mut self, window: &Window, button: &str) -> Result<String> {
        match self.ask(window, button, ANSWER)?.2 {
            Answer::Given(_, answer) => Ok(answer),
            other => Err(self.wait.fail(format!("{button}: {other:?}"))),
        }
    }

    /// Starts a writer once the one before has ended, and waits until the shell has a record of it.
    fn write(&mut self, kind: Kind, notify_ms: Option<u32>) -> Result<Writer> {
        let connected = |session: &Self| -> Result<usize> {
            let lines = session.shell_lines()?;
            let lines = lines.iter();
            Ok(lines
                .filter(|line| line.value["evt"] == "clock.connected")
                .count())
        };
        // Not the number of the writer: a connection that was lost and came back has a line more.
        let before = connected(self)?;
        let run = self.app.folder.run.as_str();
        let writer = Writer::start(self.child, run, kind, notify_ms, self.media, self.wait)?;
        let wait = self.wait.capped(
            "shell log",
            "clock.connected for a new writer",
            Duration::from_secs(10),
        );
        while connected(self)? == before {
            wait.pause()?;
        }
        Ok(writer)
    }
    /// The next epoch: each writer gets its own, so that a record tells who wrote it.
    fn epoch(&mut self) -> u32 {
        self.epochs += 1;
        self.epochs
    }
    fn shell_lines(&self) -> Result<Vec<Line>> {
        self.app.logs("shell", self.wait)
    }
    /// The number of the engine that the newest window is on, once it is above `old`.
    fn engine(&self, old: u32) -> Result<u32> {
        let wait = self.wait.capped(
            "shell log",
            "the engine of the newest window",
            Duration::from_secs(10),
        );
        loop {
            let engine = judge::engine(&self.shell_lines()?);
            if let Some(engine) = engine.filter(|engine| *engine > old) {
                return Ok(engine);
            }
            wait.pause()?;
        }
    }
    /// Lets the writer map the buffer of the engine that shows the window. Gives the reason if that did not come about.
    fn map(&mut self, window: &Window, writer: &mut Writer) -> Result<Option<NoMapping>> {
        let answer = match self.ask(window, "map", ANSWER)?.2 {
            Answer::Given(_, answer) => answer,
            Answer::Failed(_, error) => return Ok(Some(NoMapping::of(error))),
            other => return Err(self.wait.fail(format!("map: {other:?}"))),
        };
        let (handle, pid) = self.data(page::mapping(&answer))?;
        if pid != writer.pid() {
            return Err(self.wait.fail("the handle is for another process"));
        }
        let refused = writer.map(&handle, self.wait)?;
        Ok(refused.map(|number| NoMapping::Refused(format!("the writer got Win32 {number}"))))
    }
    /// Looks at the pages and at what they show of the record of the shell, and of the writer's own if one is mapped.
    fn look(&mut self, windows: &[Window], mapped: bool, evidence: &mut Evidence) -> Result<()> {
        for window in windows {
            self.sight(window)?;
            let sources = [(Source::Shell, "clock"), (Source::Mapped, "mapped")];
            for (source, prefix) in &sources[..if mapped { 2 } else { 1 }] {
                let last = self.read(window, &format!("{prefix}-last"))?;
                let at = self.now();
                let back = self.read(window, &format!("{prefix}-steps-back"))?;
                evidence.looks.push(Look {
                    at,
                    page: window.page.clone(),
                    source: *source,
                    last: self.data(page::last(&last))?,
                    steps_back: back
                        .parse()
                        .map_err(|_| self.wait.fail("the number of steps back"))?,
                });
            }
        }
        Ok(())
    }
    /// Looks again and again for a time.
    fn follow(
        &mut self,
        windows: &[Window],
        mapped: bool,
        time: Duration,
        evidence: &mut Evidence,
    ) -> Result<()> {
        let end = Instant::now() + time;
        loop {
            self.look(windows, mapped, evidence)?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            self.pause(left.min(Duration::from_secs(1)))?;
        }
    }
    fn pause(&self, time: Duration) -> Result<()> {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.wait.pause()?;
        }
        Ok(())
    }
    /// Lets each page compute its playhead. An answer that took too long for a verdict is asked for again.
    fn playheads(
        &mut self,
        windows: &[Window],
        writer: &judge::Writing,
        evidence: &mut Evidence,
    ) -> Result<()> {
        for window in windows {
            let mut last = None;
            for _ in 0..5 {
                let (before, after, answer) = self.ask(window, "read", ANSWER)?;
                let read = page::read(&answer)
                    .map_err(|error| self.wait.fail(format!("read: {answer:?}, {error}")))?;
                let reading = Reading {
                    page: window.page.clone(),
                    epoch: writer.epoch,
                    before,
                    after,
                    read,
                };
                let slow = judge::playhead(&writer.course, &reading) == judge::Playhead::Slow;
                last = Some(reading);
                if !slow {
                    break;
                }
            }
            // A slow one too if there is no other, so that the page does not just go missing from the verdict.
            evidence.readings.extend(last);
        }
        Ok(())
    }

    /// The engine's processes of one type, the newest last.
    fn engine_processes(&self, kind: Option<&str>) -> Result<Vec<Identity>> {
        let engine = self.layout.description.engine.as_ref();
        let image = engine.map_or("", |engine| engine.image);
        crash::engine_processes(self.root, self.shell, self.required, image, kind)
            .map_err(|error| self.wait.fail(error.to_string()))
    }
    fn end_process(&mut self, target: Identity) -> Result<()> {
        let start = target.start.to_string();
        end::by_guardian(&mut self.guardian, target.pid, &start, Some(1), self.wait)
    }
}

/// What a case is called, what it runs with, and how long it may take.
struct Case<'a> {
    name: &'static str,
    root: &'a Path,
    /// The program of the writers.
    child: &'a Path,
    layout: &'a Layout,
    limit: Duration,
}
/// What a case says at its end.
struct Verdict {
    /// Beside the one of every case, that the pages were visible.
    gate: Option<Gate>,
    checks: Vec<Check>,
    not_asked: Vec<String>,
    /// What is recorded without a verdict.
    recorded: Value,
}

/// Starts the application on the hidden desktop, does the steps of a case, ends it and writes the result. `judge` gets
/// all lines of the logs and leaves in them only what the rule on unexpected events may see.
fn run<E: Default>(
    case: &Case<'_>,
    steps: impl FnOnce(&mut Session<'_>, Vec<Window>, &mut E) -> Result<()>,
    judge: impl FnOnce(&E, &mut Vec<Line>) -> Verdict,
) -> Result<Outcome> {
    let wait = Deadline::after(
        "clock case",
        "its programs and page",
        Duration::from_secs(1),
    );
    let page = case.root.join("app").join(env!("CARGO_PKG_VERSION"));
    let html = fs::read_to_string(page.join("ui/index.html")).unwrap_or_default();
    if !html.contains(MARKER) {
        return Err(wait.fail("app root does not hold the build of test-pages/clock"));
    }
    if !case.child.is_file() {
        return Err(wait.fail("test-child.exe is not beside this program"));
    }
    held::keep_evidence(
        case.root,
        case.layout,
        ("clock", "clock case"),
        json!({"case":case.name}),
        |started, media| run_inner(case, steps, judge, started, media),
    )
}

fn run_inner<E: Default>(
    case: &Case<'_>,
    steps: impl FnOnce(&mut Session<'_>, Vec<Window>, &mut E) -> Result<()>,
    judge: impl FnOnce(&E, &mut Vec<Line>) -> Verdict,
    did_start: &mut bool,
    media_out: &mut Option<PathBuf>,
) -> Result<Outcome> {
    let (child, layout) = (case.child, case.layout);
    let overall = Deadline::after("clock case", "its last step", case.limit);
    let root = fs::canonicalize(case.root)
        .map_err(|error| overall.os("GetFullPathNameW app root", error))?;
    let root_text = root
        .to_str()
        .ok_or_else(|| overall.fail("UTF-8 app root required"))?;
    let folder = RunFolder::assembled(&root, &overall)?;
    let media = folder.media.clone();
    *media_out = Some(media.clone());
    let run = folder.run.as_str().to_string();
    let programs = root.join("app").join(env!("CARGO_PKG_VERSION"));
    let description = &layout.description;
    let engine = description
        .engine
        .as_ref()
        .ok_or_else(|| overall.fail("shell engine missing"))?;
    let required = application::required_programs(description);
    let told = |error: crate::Error| overall.fail(error.to_string());
    let listed = processes::snapshot().map_err(told)?;
    if !processes::prestart(&listed, root_text, root_text, &required)
        .map_err(told)?
        .below_root
        .is_empty()
    {
        return Err(overall.fail("app root contains a process before the clock case"));
    }
    let mut desktop = Desktop::create(&run).map_err(told)?;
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
    let begun = Instant::now();
    let mut page = RealPage::default();
    let mut sights = Vec::new();
    let mut evidence = E::default();
    let mut findings = Vec::new();
    let done = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
        let guardian =
            Client::connect(&app.folder.run, PipeSuffix::Guardian, "guardian", &overall)?;
        let shell = application::identity(&app, "shell", &overall)?;
        let main = page
            .attach(&media, shell.pid, Some(&desktop.hidden_name), &overall)?
            .first()
            .ok_or_else(|| overall.fail("main handle missing"))?
            .clone();
        let mut session = Session {
            app: &app,
            page: &mut page,
            guardian,
            shell,
            layout,
            root: root_text,
            required: &required,
            desktop: &desktop.hidden_name,
            media: &media,
            child,
            sights: &mut sights,
            begun,
            epochs: 0,
            wait: &overall,
        };
        let page = PageId {
            window: "main".into(),
            engine: session.engine(0)?,
            load: 1,
        };
        let main = session.ready(&main, page)?;
        steps(&mut session, vec![main], &mut evidence)
    }));
    match done {
        Ok(Ok(())) => {}
        Ok(Err(error)) => findings.push(Finding::new("STEP_FAILED", error.to_string())),
        Err(_) => findings.push(Finding::new("STEP_PANIC", "clock case panicked")),
    }

    let cleanup = Deadline::after(
        "clock cleanup",
        "no process left and the final evidence",
        Duration::from_secs(30),
    );
    let seconds = begun.elapsed().as_secs_f64();
    let ending = application::epoch_ms();
    retain(app.end(&cleanup), "GUARDIAN_END", &mut findings);
    // The step that lost the driver has reported it.
    let lost_driver = page.lost();
    let finished = page.finish(&cleanup);
    if !lost_driver {
        retain(finished, "DRIVER_END", &mut findings);
    }
    let empty = cleanup.capped(
        "clock root scan",
        "no remaining process",
        Duration::from_secs(10),
    );
    let remaining = retain(
        processes::scan_until_empty(root_text, root_text, &required, &empty)
            .map_err(|error| cleanup.fail(error.to_string())),
        "PROCESS_SCAN",
        &mut findings,
    );
    if let Some((logs, streams)) = retain(
        engine::process_output(&root, &app, &cleanup),
        "LOG_AUDIT",
        &mut findings,
    ) {
        findings.extend(audit::check(&logs, &streams));
    }
    let mut checks = Vec::new();
    let mut versions = Vec::new();
    let mut lines = retain(app.all_logs(&cleanup), "FINAL_LOGS", &mut findings).unwrap_or_default();
    if !lines.is_empty() {
        checks.push(app_judge::ordinary_audio(&lines));
        checks.push(app_judge::startup(&lines, &["core", "audio", "shell"]));
        let version = env!("CARGO_PKG_VERSION");
        let (pinned, found) = app_judge::engine_checks(&lines, root_text, version, &engine.pins);
        checks.extend(pinned);
        versions = found;
    }
    let verdict = judge(&evidence, &mut lines);
    findings.extend(app_judge::events(&lines, ending));
    checks.extend(verdict.checks);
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
    // Before the result is written, so that it holds a failure to close the desktop.
    let closed = desktop.close();
    retain(
        closed.map_err(|error| cleanup.fail(error.to_string())),
        "DESKTOP_CLOSE",
        &mut findings,
    );
    let mut gates = vec![judge::visible(&sights)];
    gates.extend(verdict.gate);
    let said = judge::say(gates, checks, findings);
    let checks_json =
        |checks: &[Check]| -> Value { checks.iter().map(application::check_json).collect() };
    let findings_json =
        |findings: &[Finding]| -> Value { findings.iter().map(Finding::json).collect() };
    let survivors: Vec<_> = remaining
        .iter()
        .flatten()
        .map(|process| application::process_json(process, root_text))
        .collect();
    let mut not_asked = vec![
        "sound: null output".to_string(),
        "links, containment: the case is about the clock record".to_string(),
    ];
    not_asked.extend(verdict.not_asked);
    let mut result = json!({"runId":run,"case":case.name,"exitCode":said.exit_code,"checks":checks_json(&said.checks),"findings":findings_json(&said.findings),"notAsked":not_asked,"recorded":verdict.recorded,"seconds":seconds,"pinVersions":versions,"survivors":survivors});
    if let Some((checks, findings)) = &said.withheld {
        // Nothing else of such a run is a verdict, so it stands apart.
        result["withheld"] =
            json!({"checks":checks_json(checks),"findings":findings_json(findings)});
    }
    app_judge::record_shell(&mut result, description.name);
    application::save(&media, "result.json", &result, &cleanup)?;
    Ok(Outcome {
        exit_code: said.exit_code,
        result,
        media,
        root_empty: remaining.is_some_and(|rows| rows.is_empty()),
    })
}
