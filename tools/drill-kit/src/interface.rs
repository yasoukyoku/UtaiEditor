// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell of the whole application ends, goes on ending, or is closed, while the application plays or exports, or has to
//! say that core stays off. The plan of the shell is that of the product and the guardian has no standard streams, so
//! everything is as for a user, but on a desktop that nobody sees and without a sound.
use crate::{
    Check, Status,
    app_case::{
        Case, Doing, FRAMES, NO_MORE_STARTS, Running, about, audio_arguments, check_seen, export,
        identity, on_desktop, recorded, tap,
    },
    application::{self, Outcome, Page as _, check},
    clock::writer::{Kind, Writer},
    crash, desktop,
    matrix::cells::{END_TASK, STARTS},
    processes::Identity,
    readings,
    shell_layout::Layout,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline, Result,
    client::Client,
    end,
    logs::Line,
    smoke,
    wav::{self, Part, Wav},
};
use utai_ipc::pipe::PipeSuffix;

/// The window class of the report process (docs/dev/report-window.md), and the ids of two of its buttons.
const REPORT_CLASS: &str = "UtaiEditorReport";
const TRY_AGAIN: i32 = 102;
const EXIT: i32 = 104;
/// The shell tells the guardian of its windows at most once a second.
const PLACES_TOLD: Duration = Duration::from_secs(4);
/// How long the next shell may take until its windows are there, also on a busy machine.
const BACK_WITHIN: Duration = Duration::from_secs(90);
/// The guardian waits 15 s for the process of a shell that was closed and 15 s for its engine, and core and audio have
/// 6 s before that (docs/dev/guardian.md, "The end of the program").
const CLOSED_WITHIN: Duration = Duration::from_secs(40);
/// How far the recording may be behind the clock: both looks at its file take time, and audio writes it in parts.
const BEHIND_MS: u64 = 500;
/// A place that Electron gives can be a pixel off (docs/dev/shell-electron.md).
const PIXELS: i32 = 1;

/// Runs `shell-playing` or `shell-exporting` on a desktop of its own that is never shown. `writer` is the program of the
/// clock records.
pub fn run_ended(name: &str, root: &Path, writer: &Path, layout: &Layout) -> Result<Outcome> {
    let doing = match name {
        "shell-playing" => Doing::Playing,
        _ => Doing::Exporting,
    };
    on_desktop(&mut Ended::new(doing, writer), root, layout)
}
/// Runs one of the other cases on such a desktop.
pub fn run(name: &str, root: &Path, layout: &Layout) -> Result<Outcome> {
    match name {
        "shell-off" => on_desktop(&mut Off::default(), root, layout),
        "core-off" => on_desktop(&mut CoreOff::default(), root, layout),
        "close-playing" => on_desktop(&mut Closed::new(Doing::Playing), root, layout),
        _ => on_desktop(&mut Closed::new(Doing::Exporting), root, layout),
    }
}

fn events<'a>(lines: &'a [Line], role: &str, event: &str) -> Vec<&'a Line> {
    let of = |line: &&Line| line.value["role"] == role && line.value["evt"] == event;
    lines.iter().filter(of).collect()
}

/// What the steps of these cases have in common.
struct Stage<'a, 'b> {
    running: &'a mut Running<'b>,
}
impl Stage<'_, '_> {
    /// Looks until there is something.
    fn until<T>(
        &mut self,
        what: &str,
        limit: Duration,
        mut look: impl FnMut(&mut Self) -> Result<Option<T>>,
    ) -> Result<T> {
        let wait = self.running.wait.capped("interface", what, limit);
        loop {
            if let Some(found) = look(self)? {
                return Ok(found);
            }
            wait.pause()?;
        }
    }
    fn guardian(&self) -> Result<Vec<Line>> {
        self.running.app.logs("guardian", self.running.wait)
    }
    /// The process of the shell with this number, counted from 1, once its window is on the screen.
    fn shell(&mut self, number: usize) -> Result<Identity> {
        let what = format!("start {number} of the shell");
        self.until(&what, BACK_WITHIN, |stage| {
            let lines = stage.guardian()?;
            let started = about(&lines, "proc.started", "shell");
            let ready = about(&lines, "proc.ready", "shell");
            let found = started.get(number - 1).filter(|_| ready.len() >= number);
            Ok(found.and_then(|line| identity(&line["f"])))
        })
    }
    fn end_process(&mut self, process: Identity) -> Result<()> {
        let running = &self.running;
        let run = &running.app.folder.run;
        let mut guardian = Client::connect(run, PipeSuffix::Guardian, "guardian", running.wait)?;
        let start = process.start.to_string();
        end::by_guardian(
            &mut guardian,
            process.pid,
            &start,
            Some(END_TASK),
            running.wait,
        )
    }
    /// What a window shows as soon as it is right, or what it shows instead when its time is over. On a busy machine a
    /// process can take many seconds to go after its end.
    fn shows(&mut self, window: &str, id: &str, right: fn(&str) -> bool) -> Result<String> {
        let wait = self.running.wait;
        let limit = wait.capped("interface", id, Duration::from_secs(60));
        loop {
            let text = self.running.page.read(window, id, wait)?;
            if right(&text) || limit.pause().is_err() {
                return Ok(text);
            }
        }
    }
    fn shown(&self) -> Result<Vec<(desktop::Shown, [i32; 4])>> {
        let shown = desktop::shown_on(self.running.desktop.unwrap_or_default());
        shown.map_err(|error| self.running.wait.fail(error.to_string()))
    }
    /// The windows of the report process that are on the desktop.
    fn reports(&self) -> Result<Vec<desktop::Shown>> {
        let shown = self.shown()?.into_iter();
        let report = |(window, _): (desktop::Shown, _)| {
            let is_report = window.class == REPORT_CLASS;
            is_report.then_some(window)
        };
        Ok(shown.filter_map(report).collect())
    }
    /// Waits until a report is on the desktop, or until none is, and says whether that came about.
    fn report_is(&mut self, there: bool) -> Result<bool> {
        let limit = Duration::from_secs(15);
        let wait = self
            .running
            .wait
            .capped("interface", "the report window", limit);
        while self.reports()?.is_empty() == there {
            if wait.pause().is_err() {
                return Ok(false);
            }
        }
        Ok(true)
    }
    /// Presses a button in the window of the report process.
    fn press_report(&mut self, button: i32) -> Result<()> {
        let window = self.until("a report window", Duration::from_secs(15), |stage| {
            Ok(stage.reports()?.pop())
        })?;
        let desktop = self.running.desktop.unwrap_or_default();
        desktop::click(desktop, window.handle, button)
            .map_err(|error| self.running.wait.fail(error.to_string()))
    }
    /// The handle of the active window among those of this one's shell, as the page driver writes handles.
    fn active(&self, window: &str) -> Result<Option<String>> {
        let wait = self.running.wait;
        let window = window.parse();
        let window = window.map_err(|_| wait.fail("a window handle that is no number"))?;
        let active = desktop::active(self.running.desktop.unwrap_or_default(), window);
        let active = active.map_err(|error| wait.fail(error.to_string()))?;
        Ok(active.map(|handle| handle.to_string()))
    }
    /// The windows of this shell by the ids that their pages show, with their places.
    fn places(&mut self, shell: Identity, count: usize) -> Result<BTreeMap<String, Place>> {
        let page = &mut self.running.page;
        page.follow(shell.pid);
        let wait = self.running.wait;
        let handles = page.refresh_windows(shell.pid, count, &[], wait)?;
        let shown = self.shown()?;
        let mut places = BTreeMap::new();
        for handle in handles {
            let text = self.running.page.read(&handle, "window", wait)?;
            let window = readings::window(&text).map_err(|error| wait.fail(error.to_string()))?;
            let of = |(window, _): &&(desktop::Shown, _)| window.handle.to_string() == handle;
            let found = shown.iter().find(of);
            let (_, rect) = *found.ok_or_else(|| wait.fail("the window of a page is not shown"))?;
            places.insert(window.id, Place { handle, rect });
        }
        Ok(places)
    }
    /// Lets the main window play or export, and waits until audio does so.
    fn begin(&mut self, doing: Doing, main: &str) -> Result<()> {
        let running = &mut self.running;
        let (wait, media) = (running.wait, &running.app.folder.media);
        let started = wait.capped("interface", "sound or an export", Duration::from_secs(30));
        match doing {
            Doing::Playing => {
                running.page.press_button(main, "play", wait)?;
                smoke::wait_tap_growth(running.app, &tap(media), 48_000, &started)?;
            }
            Doing::Exporting => {
                running.page.set_export(main, &export(media), wait)?;
                running.page.press_button(main, "export", wait)?;
                running
                    .app
                    .wait_event("audio", "export.started", |_| true, &started)?;
            }
        }
        Ok(())
    }
}
/// The frames that the recording has so far.
fn played(media: &Path, wait: &Deadline) -> Result<u64> {
    recorded(&tap(media), wait)?.ok_or_else(|| wait.fail("the recording is not there"))
}
/// Whether an exported file is there, and whether it is the whole project.
fn export_of(media: &Path, wait: &Deadline) -> Result<Exported> {
    let path = export(media);
    match fs::metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Exported::NotThere),
        Err(error) => return Err(wait.os("GetFileInformationByHandle export", error)),
        Ok(_) => {}
    }
    let source = Wav::read(&media.join("source.wav"), wait)?;
    let same = Wav::read(&path, wait).and_then(|file| wav::compare_export(&source, &file, wait));
    Ok(match same {
        Ok(()) => Exported::Whole,
        Err(error) => Exported::Wrong(error.to_string()),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exported {
    NotThere,
    Whole,
    Wrong(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub handle: String,
    /// Left, top, right, bottom.
    pub rect: [i32; 4],
}
impl Place {
    fn is_that_of(&self, other: &Self) -> bool {
        let sides = self.rect.iter().zip(other.rect);
        sides.into_iter().all(|(a, b)| (a - b).abs() <= PIXELS)
    }
}

/// The shell ends once, while its application plays or exports.
struct Ended {
    doing: Doing,
    writer: PathBuf,
    seen: Seen,
}
/// What the steps of `Ended` saw; one that was not reached is `None`.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// Whether the main window of the first shell was the active one, and whether the next shell had an active one when its
    /// windows were back.
    pub active: Option<bool>,
    pub active_after: Option<bool>,
    pub places: BTreeMap<String, Place>,
    pub places_after: Option<BTreeMap<String, Place>>,
    /// Whether a report came on the desktop when the shell had ended, and whether it went once the shell was back.
    pub report: Option<bool>,
    pub report_went: Option<bool>,
    /// The frames that were recorded between two moments, and the milliseconds between them.
    pub progress: Option<(u64, u64)>,
    /// Whether the recording is the beginning of the project without a gap.
    pub recording: Option<std::result::Result<usize, String>>,
    pub export: Option<Exported>,
    /// Whether a report came when a renderer ended, after its page was back.
    pub report_for_renderer: Option<bool>,
}
impl Ended {
    fn new(doing: Doing, writer: &Path) -> Self {
        Self {
            doing,
            writer: writer.into(),
            seen: Seen::default(),
        }
    }
}
impl Case for Ended {
    const NAME: &'static str = "shell-ends";
    const FOR_A_USER: bool = true;
    fn limit(&self) -> Duration {
        Duration::from_secs(240)
    }
    fn frames(&self) -> u64 {
        FRAMES
    }
    fn audio(&self, media: &Path) -> Vec<String> {
        audio_arguments(self.doing, media)
    }
    fn steps(&mut self, running: &mut Running) -> Result<()> {
        let (doing, seen) = (self.doing, &mut self.seen);
        let (app, wait, first) = (running.app, running.wait, running.shell);
        let main = running.main.to_owned();
        let (media, run) = (&app.folder.media, app.folder.run.as_str());
        // It stands in for the clock pipe of audio, and goes on when the shell ends.
        let clock = Kind::Paced { epoch: 1 };
        let clock = Writer::start(&self.writer, run, clock, None, media, wait)?;
        let mut stage = Stage { running };
        // The second window becomes the active one as soon as it is there.
        seen.active = Some(stage.active(&main)?.is_some_and(|active| active == main));
        stage
            .running
            .page
            .press_button(&main, "open-window", wait)?;
        let places = stage.places(first, 2)?;
        let handles: Vec<isize> = places
            .values()
            .filter_map(|place| place.handle.parse().ok())
            .collect();
        let name = stage.running.desktop.unwrap_or_default();
        desktop::spread(name, &handles, Duration::from_secs(5))
            .map_err(|error| wait.fail(error.to_string()))?;
        let told = Instant::now();
        seen.places = stage.places(first, 2)?;
        while told.elapsed() < PLACES_TOLD {
            wait.pause()?;
        }
        stage.begin(doing, &main)?;

        let from = Instant::now();
        let before = match doing {
            Doing::Playing => played(media, wait)?,
            Doing::Exporting => 0,
        };
        stage.end_process(first)?;
        // The next shell can be there before the report is, which then stays for its three seconds all the same.
        seen.report = Some(stage.report_is(true)?);
        let next = stage.shell(2)?;
        let places = stage.places(next, 2)?;
        let main = places.get("main").map(|place| place.handle.clone());
        let main = main.ok_or_else(|| wait.fail("the main window of the next shell"))?;
        seen.active_after = Some(stage.active(&main)?.is_some());
        seen.places_after = Some(places);
        seen.report_went = Some(stage.report_is(false)?);
        match doing {
            Doing::Playing => {
                let took = from.elapsed().as_millis() as u64;
                seen.progress = Some((played(media, wait)?.saturating_sub(before), took));
            }
            Doing::Exporting => {
                let ended = wait.capped("interface", "the export", BACK_WITHIN);
                app.wait_event("audio", "export.ended", |_| true, &ended)?;
                seen.export = Some(export_of(media, wait)?);
            }
        }

        seen.report_for_renderer = Some(stage.renderer_ends(next)?);
        if doing == Doing::Playing {
            // The windows are new ones, and Stop finishes the recording.
            stage.running.page.press_button(&main, "stop", wait)?;
            stage.until("the end of the sound", Duration::from_secs(10), |stage| {
                let shown = stage.running.page.read(&main, "transport", wait)?;
                Ok(shown.starts_with("stopped").then_some(()))
            })?;
            let source = Wav::read(&media.join("source.wav"), wait)?;
            let whole = Part {
                source_frame: 0,
                minimum_frames: 48_000,
            };
            let same = Wav::read(&tap(media), wait)
                .and_then(|tap| wav::compare_tap(&source, &tap, &[whole], wait));
            let length = same.map(|parts| parts.iter().sum());
            seen.recording = Some(length.map_err(|error| error.to_string()));
        }
        clock.end(wait)
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge_ended(self.doing, &self.seen, lines)
    }
    fn caused(&self, line: &Line) -> bool {
        is_caused(line)
    }
    fn record(&self, result: &mut Value) {
        let seen = &self.seen;
        let place = |places: &BTreeMap<String, Place>| -> Value {
            let places = places.iter();
            places
                .map(|(id, place)| (id.clone(), json!(place.rect)))
                .collect()
        };
        result["doing"] = json!(format!("{:?}", self.doing));
        result["places"] = place(&seen.places);
        result["placesAfter"] = seen.places_after.as_ref().map(place).into();
        result["recordedFramesAndMs"] = json!(seen.progress);
    }
}
impl Stage<'_, '_> {
    /// Ends the renderer of a window and waits until its page is back. Gives whether a report came for it.
    fn renderer_ends(&mut self, shell: Identity) -> Result<bool> {
        let wait = self.running.wait;
        let layout = self.running.layout;
        let image = layout.description.engine.as_ref();
        let image = image.map_or("", |engine| engine.image);
        let required = crate::application::required_programs(&layout.description);
        let root = self.running.app.folder.root.to_string_lossy().into_owned();
        let found = crash::engine_processes(&root, shell, &required, image, Some("renderer"));
        let renderer = found
            .map_err(|error| wait.fail(error.to_string()))?
            .pop()
            .ok_or_else(|| wait.fail("no renderer of the next shell"))?;
        let gone = |stage: &Self| -> Result<usize> {
            let lines = stage.running.app.logs("shell", wait)?;
            Ok(events(&lines, "shell", "shell.rendererGone").len())
        };
        let before = gone(self)?;
        self.end_process(renderer)?;
        let mut report = false;
        self.until("shell.rendererGone", Duration::from_secs(15), |stage| {
            report |= !stage.reports()?.is_empty();
            Ok((gone(stage)? > before).then_some(()))
        })?;
        // Both pages speak again, and a report would have come by then.
        for place in self.places(shell, 2)?.into_values() {
            self.running.page.read(&place.handle, "window", wait)?;
        }
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            report |= !self.reports()?.is_empty();
            wait.pause()?;
        }
        Ok(report)
    }
}

/// Whether a case of this module made a process write this line, which the rule on unexpected events must not see.
fn is_caused(line: &Line) -> bool {
    let event = line.value["evt"].as_str().unwrap_or("");
    let about_shell = line.value["f"]["instance"] == "shell";
    match event {
        "shell.rendererGone" => true,
        "proc.ended" | "proc.notRestarted" => about_shell,
        _ => false,
    }
}

pub fn judge_ended(doing: Doing, seen: &Seen, lines: &[Line]) -> Vec<Check> {
    let count = |event, instance| about(lines, event, instance).len();
    let starts = ["core", "audio", "shell"].map(|instance| count("proc.started", instance));
    let of_shell = count("proc.restarting", "shell");
    let mut checks = vec![
        check(
            "INTERFACE_STARTS",
            starts == [1, 1, 2] && of_shell == 1,
            format!("starts of core, audio and shell {starts:?}, expected [1, 1, 2]"),
        ),
        check_seen(
            "INTERFACE_REPORT",
            seen.report,
            "a report came on the desktop when the shell had ended",
        ),
        check_seen(
            "INTERFACE_REPORT_WENT",
            seen.report_went,
            "no report was left once the windows were back",
        ),
        check_seen(
            "INTERFACE_WINDOWS",
            seen.places_after.as_ref().map(|after| {
                let same = |(id, place): (&String, &Place)| {
                    after.get(id).is_some_and(|new| new.is_that_of(place))
                };
                !after.is_empty()
                    && after.len() == seen.places.len()
                    && seen.places.iter().all(same)
            }),
            format!(
                "the windows are where they were: before {:?}, after {:?}",
                seen.places, seen.places_after
            ),
        ),
        check_seen(
            "INTERFACE_KEYBOARD",
            seen.active
                .zip(seen.active_after)
                .map(|(active, after)| active && !after && count("shell.toTheFront", "shell") == 1),
            format!(
                "the first main window was the active one: {:?}, one that came back: {:?}; starts that may come to the \
                 front: {}",
                seen.active,
                seen.active_after,
                count("shell.toTheFront", "shell")
            ),
        ),
    ];
    // Each process of the shell reads the clock anew.
    let mut pids: Vec<_> = events(lines, "shell", "clock.connected")
        .iter()
        .filter_map(|line| line.value["pid"].as_u64())
        .collect();
    pids.dedup();
    checks.push(check(
        "INTERFACE_CLOCK",
        pids.len() == 2,
        format!("{} processes of the shell got clock records", pids.len()),
    ));
    match doing {
        Doing::Playing => {
            let opened = events(lines, "audio", "stream.open").len();
            checks.push(check(
                "INTERFACE_STREAM",
                opened == 1,
                format!("{opened} output streams were opened"),
            ));
            let went_on = seen
                .progress
                .map(|(frames, ms)| frames >= ms.saturating_sub(BEHIND_MS) * 48);
            checks.push(check_seen(
                "INTERFACE_SOUND",
                went_on,
                format!("recorded frames and milliseconds {:?}", seen.progress),
            ));
            checks.push(check_seen(
                "INTERFACE_RECORDING",
                seen.recording.as_ref().map(|recording| recording.is_ok()),
                format!("the recording is the project: {:?}", seen.recording),
            ));
        }
        Doing::Exporting => {
            let ended_ms = |line: &Value| {
                let time = line["t"].as_str();
                time.and_then(utai_harness::verdict::timestamp_ms)
            };
            let shell = about(lines, "proc.ended", "shell");
            let export = events(lines, "audio", "export.ended");
            let shell = shell.first().and_then(|line| ended_ms(line));
            let export = export.first().and_then(|line| ended_ms(&line.value));
            let during = shell.zip(export).map(|(shell, export)| shell < export);
            checks.push(match (during, &seen.export) {
                (Some(true), Some(file)) => check(
                    "INTERFACE_EXPORT",
                    *file == Exported::Whole,
                    format!("the export that went on: {file:?}"),
                ),
                _ => Check::new(
                    "INTERFACE_EXPORT",
                    Status::CouldNotJudge,
                    "the shell did not end while the export ran",
                ),
            });
        }
    }
    // The guardian has a line for the renderer, and the user hears nothing of it.
    let told = about(lines, "session.reported", "shell");
    let told = told
        .iter()
        .any(|line| line["f"]["method"] == "shell.rendererGone");
    checks.push(check_seen(
        "INTERFACE_RENDERER",
        seen.report_for_renderer.map(|report| told && !report),
        format!(
            "a renderer ended: in the log of the guardian {told}, a report {:?}",
            seen.report_for_renderer
        ),
    ));
    checks
}

/// The shell goes on ending until the guardian starts it no more; the user tries again, and exits the next time.
#[derive(Default)]
struct Off {
    seen: SeenOff,
}
#[derive(Clone, Debug, Default)]
pub struct SeenOff {
    /// How many starts there were some time after the last one, before Try again and before Exit.
    pub starts: Vec<usize>,
    /// Whether the report went once the shell was back after Try again.
    pub report_went: Option<bool>,
    /// The exit code of the guardian after Exit, and how long that took.
    pub exit: Option<(u32, Duration)>,
}
impl Case for Off {
    const NAME: &'static str = "shell-off";
    const FOR_A_USER: bool = true;
    fn limit(&self) -> Duration {
        Duration::from_secs(420)
    }
    fn steps(&mut self, running: &mut Running) -> Result<()> {
        let (app, wait) = (running.app, running.wait);
        let mut stage = Stage { running };
        for round in 0..2 {
            for number in round * STARTS + 1..=(round + 1) * STARTS {
                let shell = stage.shell(number)?;
                if number == STARTS + 1 {
                    self.seen.report_went = Some(stage.report_is(false)?);
                }
                stage.end_process(shell)?;
            }
            let last = Instant::now();
            while last.elapsed() < NO_MORE_STARTS {
                wait.pause()?;
            }
            let starts = about(&stage.guardian()?, "proc.started", "shell").len();
            self.seen.starts.push(starts);
            let pressed = Instant::now();
            stage.press_report(if round == 0 { TRY_AGAIN } else { EXIT })?;
            if round == 1 {
                let wait = wait.capped("interface", "the end after Exit", CLOSED_WITHIN);
                let code = app.guardian.process().wait(&wait)?;
                self.seen.exit = Some((code, pressed.elapsed()));
            }
        }
        Ok(())
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge_off(&self.seen, lines)
    }
    fn caused(&self, line: &Line) -> bool {
        is_caused(line)
    }
    fn record(&self, result: &mut Value) {
        result["starts"] = json!(self.seen.starts);
        let exit = self.seen.exit.map(|(_, took)| took.as_millis() as u64);
        result["exitMs"] = json!(exit);
    }
}

pub fn judge_off(seen: &SeenOff, lines: &[Line]) -> Vec<Check> {
    let states = events(lines, "report", "report.shown");
    let lasting = states
        .iter()
        .filter(|line| line.value["f"]["state"] == "keeps-closing");
    let lasting = lasting.count();
    let pressed: Vec<_> = events(lines, "report", "report.pressed")
        .iter()
        .map(|line| line.value["f"]["button"].clone())
        .collect();
    vec![
        check(
            "OFF_STARTS",
            seen.starts == [STARTS, 2 * STARTS],
            format!(
                "starts before each press {:?}, expected {:?}",
                seen.starts,
                [STARTS, 2 * STARTS]
            ),
        ),
        check(
            "OFF_SHOWN",
            lasting == 2,
            format!("the report said {lasting} times that the interface keeps closing"),
        ),
        check(
            "OFF_PRESSED",
            pressed == ["tryAgain", "exit"],
            format!("pressed {pressed:?}"),
        ),
        check_seen(
            "OFF_AGAIN",
            seen.report_went,
            "after Try again the windows are back and the report is gone",
        ),
        check_seen(
            "OFF_EXIT",
            seen.exit.map(|(code, _)| code == 0),
            format!("the guardian after Exit: {:?}", seen.exit),
        ),
    ]
}

/// Core ends, and then the shell. The guardian starts only the shell again, and each shell has to say why there is no core.
#[derive(Default)]
struct CoreOff {
    seen: SeenCoreOff,
}
#[derive(Clone, Debug, Default)]
pub struct SeenCoreOff {
    /// What the page showed of the link to core, and the failure of a Play there.
    pub link: Option<String>,
    pub play: Option<String>,
    /// What the page of the next shell showed of the link.
    pub next_link: Option<String>,
}
impl Case for CoreOff {
    const NAME: &'static str = "core-off";
    const FOR_A_USER: bool = true;
    fn limit(&self) -> Duration {
        Duration::from_secs(240)
    }
    fn steps(&mut self, running: &mut Running) -> Result<()> {
        let (seen, wait, first) = (&mut self.seen, running.wait, running.shell);
        let main = running.main.to_owned();
        let core = application::identity(running.app, "core", wait)?;
        let mut stage = Stage { running };
        stage.end_process(core)?;
        seen.link = Some(stage.shows(&main, "core", is_away_for_good)?);
        stage.running.page.press_button(&main, "play", wait)?;
        seen.play = Some(stage.shows(&main, "failure", |text| text != "none")?);
        stage.end_process(first)?;
        let next = stage.shell(2)?;
        let main = stage.places(next, 1)?.remove("main");
        let main = main.ok_or_else(|| wait.fail("the main window of the next shell"))?;
        seen.next_link = Some(stage.shows(&main.handle, "core", is_away_for_good)?);
        Ok(())
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge_core_off(&self.seen, lines)
    }
    fn caused(&self, line: &Line) -> bool {
        is_caused(line) || line.value["evt"] == "core.lost"
    }
    fn record(&self, result: &mut Value) {
        let seen = &self.seen;
        result["shown"] = json!([seen.link, seen.play, seen.next_link]);
    }
}
/// The page shows a link as its state and the error that says why it is not up.
fn is_away_for_good(text: &str) -> bool {
    text.starts_with("away: PROC_STAYS_OFF: ")
}

pub fn judge_core_off(seen: &SeenCoreOff, lines: &[Line]) -> Vec<Check> {
    let starts = |instance| about(lines, "proc.started", instance).len();
    let starts = ["core", "audio", "shell"].map(starts);
    let link = |code, shown: &Option<String>| {
        let right = shown.as_deref().map(is_away_for_good);
        check_seen(code, right, format!("the page showed the link {shown:?}"))
    };
    let refused = |text: &str| text.starts_with("PROC_STAYS_OFF: ");
    vec![
        check(
            "CORE_OFF_STARTS",
            starts == [1, 1, 2],
            format!("starts of core, audio and shell {starts:?}, expected [1, 1, 2]"),
        ),
        link("CORE_OFF_TOLD", &seen.link),
        check_seen(
            "CORE_OFF_REFUSED",
            seen.play.as_deref().map(refused),
            format!("the failure of a Play {:?}", seen.play),
        ),
        link("CORE_OFF_NEXT", &seen.next_link),
    ]
}

/// The user closes the main window while the application plays or exports.
struct Closed {
    doing: Doing,
    seen: SeenClosed,
}
#[derive(Clone, Debug, Default)]
pub struct SeenClosed {
    /// The exit code of the guardian, and how long after the press it came.
    pub exit: Option<(u32, Duration)>,
    pub export: Option<Exported>,
}
impl Closed {
    fn new(doing: Doing) -> Self {
        Self {
            doing,
            seen: SeenClosed::default(),
        }
    }
}
impl Case for Closed {
    const NAME: &'static str = "shell-closed";
    const FOR_A_USER: bool = true;
    fn limit(&self) -> Duration {
        Duration::from_secs(180)
    }
    fn frames(&self) -> u64 {
        FRAMES
    }
    fn audio(&self, media: &Path) -> Vec<String> {
        audio_arguments(self.doing, media)
    }
    fn steps(&mut self, running: &mut Running) -> Result<()> {
        let (app, wait, main) = (running.app, running.wait, running.main.to_owned());
        let mut stage = Stage { running };
        stage.begin(self.doing, &main)?;
        let closed = Instant::now();
        stage.running.page.close_window(&main, wait)?;
        let end = wait.capped("interface", "the end of the program", CLOSED_WITHIN);
        let code = app.guardian.process().wait(&end)?;
        self.seen.exit = Some((code, closed.elapsed()));
        if self.doing == Doing::Exporting {
            self.seen.export = Some(export_of(&app.folder.media, wait)?);
        }
        Ok(())
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge_closed(self.doing, &self.seen, lines)
    }
    fn record(&self, result: &mut Value) {
        let exit = self.seen.exit.map(|(_, took)| took.as_millis() as u64);
        result["doing"] = json!(format!("{:?}", self.doing));
        result["exitMs"] = json!(exit);
    }
}

pub fn judge_closed(doing: Doing, seen: &SeenClosed, lines: &[Line]) -> Vec<Check> {
    let starts = about(lines, "proc.started", "shell").len();
    let of_shell = lines.iter().filter(|line| line.value["role"] == "shell");
    let mut order = of_shell.filter_map(|line| line.value["evt"].as_str());
    let first = order.find(|event| ["core.closed", "window.closed"].contains(event));
    let mut checks = vec![
        check_seen(
            "CLOSE_ENDED",
            seen.exit.map(|(code, _)| code == 0 && starts == 1),
            format!(
                "exit code of the guardian and time since the press {:?}, starts of the shell {starts}",
                seen.exit
            ),
        ),
        // The goodbye comes right after the end of the link to core.
        check(
            "CLOSE_GOODBYE",
            first == Some("core.closed"),
            format!("the shell logged first {first:?}, expected core.closed before window.closed"),
        ),
    ];
    if doing == Doing::Exporting {
        let unknown = |why: &str| Check::new("CLOSE_FILE", Status::CouldNotJudge, why);
        checks.push(match &seen.export {
            Some(Exported::NotThere) => {
                check("CLOSE_FILE", true, "no file has the name of the export")
            }
            Some(Exported::Wrong(error)) => check(
                "CLOSE_FILE",
                false,
                format!("a file that is not whole has the name of the export: {error}"),
            ),
            Some(Exported::Whole) => unknown("the export was over before the window was closed"),
            None => unknown("nobody looked for the file"),
        });
    }
    checks
}
