// SPDX-License-Identifier: GPL-3.0-or-later
//! The audio process of the whole application ends while the application plays or exports, ends again and again, or ends
//! each time it loads the project. It starts again as the plan of the product says. Nobody sees the desktop, and the
//! output is the null device, so nothing is heard.
use crate::{
    Check, Status,
    app_case::{self, Case, Running},
    application::{Outcome, Page as _},
    desktop,
    matrix::cells::STARTS,
    processes::Identity,
    readings::{self, Heard, State, Transport},
    shell_layout::Layout,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline, Result,
    client::Client,
    end,
    logs::Line,
    smoke, verdict,
    wav::{self, Part, Wav},
};
use utai_ipc::pipe::PipeSuffix;
use utai_protocol::{methods::*, types::*};

/// The code with which "End task" of the Task Manager ends a process.
const END_TASK: u32 = 1;
/// How long the page may take to say what a step waits for, also on a busy machine.
const SOON: Duration = Duration::from_secs(60);
/// The longest wait before a start again is 5 s, so a start that must not come would be there by then.
const NO_MORE_STARTS: Duration = Duration::from_secs(8);
/// How long nothing may play before the user presses Play.
const QUIET: Duration = Duration::from_secs(2);
/// Three minutes, so that an export takes long enough for audio to end meanwhile.
const FRAMES: u64 = 180 * 48_000;
/// A second of sound.
const SOME_SOUND: u64 = 48_000;
/// Audio renders and records in blocks of this many frames.
const BLOCK: u64 = 512;

/// What the application does while audio ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Playing,
    Exporting,
}

/// Runs one of the cases on a desktop of its own that is never shown.
pub fn run(name: &str, root: &Path, layout: &Layout) -> Result<Outcome> {
    match name {
        "audio-playing" => on_desktop(&mut Ended::new(Doing::Playing), root, layout),
        "audio-exporting" => on_desktop(&mut Ended::new(Doing::Exporting), root, layout),
        "audio-off" => on_desktop(&mut Off::default(), root, layout),
        _ => on_desktop(&mut Loads::default(), root, layout),
    }
}
fn on_desktop<C: Case>(case: &mut C, root: &Path, layout: &Layout) -> Result<Outcome> {
    let wait = Deadline::after(C::NAME, "a desktop of its own", Duration::from_secs(10));
    let told = |error: crate::Error| wait.fail(error.to_string());
    let name = format!("{}-{}", C::NAME, std::process::id());
    let mut desktop = desktop::Desktop::create(&name).map_err(told)?;
    let outcome = app_case::run(case, root, layout, Some(&desktop.hidden_name));
    desktop.close().map_err(told)?;
    outcome
}

/// The lines of the guardian about audio with this event, in their order.
fn about_audio<'a>(lines: &'a [Line], event: &str) -> Vec<&'a Value> {
    let about = |line: &&Line| {
        let line = &line.value;
        line["role"] == "guardian" && line["evt"] == event && line["f"]["instance"] == "audio"
    };
    lines.iter().filter(about).map(|line| &line.value).collect()
}
fn count(lines: &[Line], role: &str, event: &str) -> usize {
    let of = |line: &&Line| line.value["role"] == role && line.value["evt"] == event;
    lines.iter().filter(of).count()
}
fn check(code: &'static str, good: bool, detail: impl Into<String>) -> Check {
    let status = if good { Status::Pass } else { Status::Finding };
    Check::new(code, status, detail)
}
/// A check whose evidence can be missing, because a step before it failed.
fn check_seen(code: &'static str, good: Option<bool>, detail: impl Into<String>) -> Check {
    match good {
        Some(good) => check(code, good, detail),
        None => Check::new(code, Status::CouldNotJudge, detail),
    }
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
        mut look: impl FnMut(&mut Self) -> Result<Option<T>>,
    ) -> Result<T> {
        let wait = self.running.wait.capped("audio ends", what, SOON);
        loop {
            if let Some(found) = look(self)? {
                return Ok(found);
            }
            wait.pause()?;
        }
    }
    fn rest(&self, time: Duration) -> Result<()> {
        let from = Instant::now();
        while from.elapsed() < time {
            self.running.wait.pause()?;
        }
        Ok(())
    }
    fn read(&mut self, id: &str) -> Result<String> {
        let running = &mut self.running;
        running.page.read(running.main, id, running.wait)
    }
    /// Reads until the page shows something that is right.
    fn shows(&mut self, id: &str, right: impl Fn(&str) -> bool) -> Result<String> {
        self.until(&format!("the reading {id}"), |stage| {
            Ok(Some(stage.read(id)?).filter(|text| right(text)))
        })
    }
    fn press(&mut self, id: &str) -> Result<()> {
        let running = &mut self.running;
        running.page.press_button(running.main, id, running.wait)?;
        Ok(())
    }
    /// The clock mapping of this page. Each page measures its own, so it changes with a new one.
    fn page(&mut self) -> Result<String> {
        self.shows("sync", |text| text.starts_with("offset "))
    }
    fn heard(&mut self, id: &str) -> Result<Vec<Heard>> {
        let text = self.read(id)?;
        readings::heard(&text).map_err(|error| self.running.wait.fail(error.to_string()))
    }
    /// Waits until audio is back after this many ends, and gives all that the page has heard of it.
    fn back(&mut self, ends: usize) -> Result<Vec<Heard>> {
        self.until("audio that is back", |stage| {
            let heard = stage.heard("engine-heard")?;
            let away = heard.iter().filter(|heard| heard.state == "restarting");
            let back = heard.last().is_some_and(|heard| heard.state == "running");
            Ok((back && away.count() == ends).then_some(heard))
        })
    }
    /// The audio process with this number, counted from 1, once it has been started.
    fn audio(&mut self, number: usize) -> Result<Identity> {
        self.until(&format!("start {number} of audio"), |stage| {
            let lines = stage.running.app.logs("guardian", stage.running.wait)?;
            let started = about_audio(&lines, "proc.started");
            Ok(started
                .get(number - 1)
                .and_then(|line| identity(&line["f"])))
        })
    }
    fn end_audio(&mut self, audio: Identity) -> Result<()> {
        let (run, wait) = (&self.running.app.folder.run, self.running.wait);
        let mut guardian = Client::connect(run, PipeSuffix::Guardian, "guardian", wait)?;
        let start = audio.start.to_string();
        end::by_guardian(&mut guardian, audio.pid, &start, Some(END_TASK), wait)
    }
    fn core(&self) -> Result<Client> {
        let run = &self.running.app.folder.run;
        Client::connect(run, PipeSuffix::Core, "core", self.running.wait)
    }
    /// Adds a track, and says whether core has taken it.
    fn edit(&self) -> Result<bool> {
        let fields = BTreeMap::from([
            ("name".to_owned(), json!("after the end")),
            ("kind".to_owned(), json!("vocal")),
        ]);
        let command = DocApply {
            client_seq: 0,
            command: DocCommand {
                op: "track.add".into(),
                target_id: None,
                fields,
            },
        };
        let mut core = self.core()?;
        let applied = core.call::<DocApplyMethod>(&command, self.running.wait)?;
        Ok(applied.value.committed)
    }
    /// Lets the page play or export, and waits until audio does so.
    fn begin(&mut self, doing: Doing) -> Result<()> {
        let (app, wait) = (self.running.app, self.running.wait);
        let media = &app.folder.media;
        match doing {
            Doing::Playing => {
                self.press("play")?;
                let sound = wait.capped("audio ends", "sound", SOON);
                smoke::wait_tap_growth(app, &tap(media), SOME_SOUND, &sound)?;
            }
            Doing::Exporting => {
                let main = self.running.main;
                self.running.page.set_export(main, &export(media), wait)?;
                self.press("export")?;
                let started = wait.capped("audio ends", "an export", SOON);
                app.wait_event("audio", "export.started", |_| true, &started)?;
            }
        }
        Ok(())
    }
}
fn identity(fields: &Value) -> Option<Identity> {
    Some(Identity {
        pid: fields["pid"].as_u64()?.try_into().ok()?,
        start: fields["processStartTime"].as_str()?.parse().ok()?,
    })
}
/// The recording of an audio process, which begins with its first Play.
fn tap(media: &Path) -> PathBuf {
    media.join("tap.wav")
}
fn export(media: &Path) -> PathBuf {
    media.join("export.wav")
}
/// The frames in a recording, by the length of its file, because the header is written at its end only.
fn recorded(path: &Path, wait: &Deadline) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(file) => Ok(Some(file.len().saturating_sub(56) / 8)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(wait.os("GetFileInformationByHandle tap", error)),
    }
}

/// Audio ends once.
struct Ended {
    doing: Doing,
    seen: Seen,
}
/// What the steps of `Ended` saw; what was not reached is `None`.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// What the page heard of audio until it was back, and the first frames that showed it.
    pub heard: Option<Vec<Heard>>,
    pub drawn: Vec<Heard>,
    /// Whether the page is the one from before the end.
    pub same_page: Option<bool>,
    /// The transport on the page once audio was back.
    pub transport: Option<String>,
    /// The frames that the ended process had recorded.
    pub recorded: Option<u64>,
    /// Whether nothing played until the user pressed Play.
    pub quiet: Option<bool>,
    /// How many frames of the project then came from the place on, or what else came.
    pub again: Option<std::result::Result<usize, String>>,
    /// The task of the export that ended with audio, and what the page said was its failure.
    pub task: Option<Task>,
    pub failure: Option<String>,
    /// Whether a file of that export was left.
    pub left: Option<bool>,
    /// Whether the next export gave the whole project.
    pub exported: Option<std::result::Result<(), String>>,
}
impl Ended {
    fn new(doing: Doing) -> Self {
        Self {
            doing,
            seen: Seen::default(),
        }
    }
}
impl Case for Ended {
    const NAME: &'static str = "audio-ends";
    const AUDIO_COMES_BACK: bool = true;
    fn limit(&self) -> Duration {
        Duration::from_secs(300)
    }
    fn frames(&self) -> u64 {
        FRAMES
    }
    fn audio(&self, media: &Path) -> Vec<String> {
        let mut arguments = vec!["--output".into(), "null".into()];
        if self.doing == Doing::Playing {
            arguments.extend(["--tap".into(), tap(media).to_string_lossy().into_owned()]);
        }
        arguments
    }
    fn steps(&mut self, running: &mut Running) -> Result<()> {
        let mut stage = Stage { running };
        let page = stage.page()?;
        let audio = stage.audio(1)?;
        stage.begin(self.doing)?;
        stage.end_audio(audio)?;
        self.seen.heard = Some(stage.back(1)?);
        match self.doing {
            Doing::Playing => self.seen.after_sound(&mut stage)?,
            Doing::Exporting => self.seen.after_export(&mut stage)?,
        }
        self.seen.drawn = stage.heard("engine-drawn")?;
        self.seen.same_page = Some(stage.page()? == page);
        Ok(())
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge_ended(self.doing, &self.seen, lines)
    }
    fn caused(&self, line: &Line) -> bool {
        is_caused(line)
    }
    fn record(&self, result: &mut Value) {
        result["doing"] = json!(format!("{:?}", self.doing));
        result["transport"] = json!(self.seen.transport);
        result["recordedFrames"] = json!(self.seen.recorded);
        result["task"] = json!(self.seen.task);
    }
}
impl Seen {
    fn after_sound(&mut self, stage: &mut Stage) -> Result<()> {
        let (wait, media) = (stage.running.wait, &stage.running.app.folder.media);
        let (tap, old) = (tap(media), media.join("ended.wav"));
        // The next Play makes the file anew.
        fs::rename(&tap, &old).map_err(|error| wait.os("MoveFileExW tap", error))?;
        self.recorded = recorded(&old, wait)?;
        let transport = stage.read("transport")?;
        self.transport = Some(transport.clone());
        stage.rest(QUIET)?;
        self.quiet = Some(recorded(&tap, wait)?.is_none() && stage.read("transport")? == transport);
        let Some(place) = paused_at(&transport) else {
            return Ok(());
        };
        stage.press("play")?;
        stage.until("sound after the next Play", |_| {
            Ok(recorded(&tap, wait)?.filter(|frames| *frames >= SOME_SOUND))
        })?;
        stage.press("stop")?;
        stage.shows("transport", |text| text.starts_with("stopped"))?;
        let source = Wav::read(&media.join("source.wav"), wait)?;
        let from_the_place = Part {
            source_frame: place as usize,
            minimum_frames: SOME_SOUND as usize,
        };
        let same = Wav::read(&tap, wait)
            .and_then(|tap| wav::compare_tap(&source, &tap, &[from_the_place], wait));
        let frames = same.map(|parts| parts.iter().sum());
        self.again = Some(frames.map_err(|error| error.to_string()));
        Ok(())
    }
    fn after_export(&mut self, stage: &mut Stage) -> Result<()> {
        let (wait, media) = (stage.running.wait, &stage.running.app.folder.media);
        let is = |state: &'static str| {
            move |text: &str| {
                let task = readings::task(text).ok().flatten();
                task.is_some_and(|task| task.state == state)
            }
        };
        stage.shows("task", |text| !is("running")(text))?;
        self.failure = Some(stage.read("failure")?);
        let tasks = stage.core()?.call::<TaskListMethod>(&Empty {}, wait)?;
        self.task = tasks.value.tasks.into_iter().next();
        let partial = smoke::no_partial_exports(media, wait).is_err();
        self.left = Some(partial || export(media).exists());
        stage.press("export")?;
        stage.shows("task", is("completed"))?;
        let source = Wav::read(&media.join("source.wav"), wait)?;
        let same = Wav::read(&export(media), wait)
            .and_then(|file| wav::compare_export(&source, &file, wait));
        self.exported = Some(same.map_err(|error| error.to_string()));
        Ok(())
    }
}
fn paused_at(transport: &str) -> Option<u64> {
    match readings::transport(transport) {
        Ok(Transport::Known {
            state: State::Paused,
            frame,
        }) => Some(frame),
        _ => None,
    }
}

/// Whether a case of this module made a process write this line, which the rule on unexpected events must not see.
fn is_caused(line: &Line) -> bool {
    let line = &line.value;
    let ended = ["proc.ended", "proc.notRestarted"].iter();
    ended.into_iter().any(|event| line["evt"] == *event) && line["f"]["instance"] == "audio"
}

/// There is never more than one process that can give sound: each one ends before the next one starts.
fn one_at_a_time(lines: &[Line]) -> bool {
    let mut alive = None;
    lines.iter().all(|line| {
        let line = &line.value;
        if line["role"] != "guardian" || line["f"]["instance"] != "audio" {
            return true;
        }
        let pid = line["f"]["pid"].as_u64();
        match line["evt"].as_str() {
            Some("proc.started") => alive.replace(pid).is_none(),
            Some("proc.ended") => alive.take() == Some(pid),
            _ => true,
        }
    })
}
/// What all cases of this module ask.
fn judge_all(starts: usize, same_page: Option<bool>, lines: &[Line]) -> Vec<Check> {
    let started = ["core", "audio", "shell"].map(|instance| {
        let started = |line: &&Line| {
            line.value["role"] == "guardian"
                && line.value["evt"] == "proc.started"
                && line.value["f"]["instance"] == instance
        };
        lines.iter().filter(started).count()
    });
    let replaced = count(lines, "shell", "page.replaced");
    let gone = count(lines, "shell", "shell.rendererGone");
    vec![
        check(
            "AUDIO_STARTS",
            started == [1, starts, 1],
            format!(
                "starts of core, audio and shell {started:?}, expected {:?}",
                [1, starts, 1]
            ),
        ),
        check(
            "AUDIO_ONE_AT_A_TIME",
            one_at_a_time(lines),
            "each audio process has ended before the next one starts",
        ),
        check_seen(
            "AUDIO_SAME_PAGE",
            same_page.map(|same| same && replaced == 0 && gone == 0),
            format!("same page {same_page:?}, pages replaced {replaced}, renderers gone {gone}"),
        ),
    ]
}

pub fn judge_ended(doing: Doing, seen: &Seen, lines: &[Line]) -> Vec<Check> {
    let mut checks = judge_all(2, seen.same_page, lines);
    let ended = about_audio(lines, "proc.ended").first().copied();
    let ended_ms = ended.and_then(|line| verdict::timestamp_ms(line["t"].as_str()?));
    let since = |heard: &[Heard]| -> Value {
        let after = |heard: &Heard| Some((heard.state.clone(), heard.ms - ended_ms?));
        json!(heard.iter().map(after).collect::<Vec<_>>())
    };
    let told = seen.heard.as_ref().map(|heard| {
        let states = heard.iter().map(|heard| heard.state.as_str());
        let states: Vec<_> = states.skip_while(|state| *state == "running").collect();
        states == ["restarting", "running"]
    });
    let mut told = check_seen(
        "AUDIO_TOLD",
        told,
        "the page heard that audio starts again, and then that it runs",
    );
    // Milliseconds from the end that the guardian saw, as long as the clock of Windows is not set.
    let drawn = since(&seen.drawn);
    told.numbers = json!({"heardMs": seen.heard.as_deref().map(since), "drawnMs": drawn});
    checks.push(told);
    match doing {
        Doing::Playing => {
            let place = seen.transport.as_deref().map(paused_at);
            let known = place.zip(seen.recorded);
            checks.push(check_seen(
                "AUDIO_PLACE",
                known.map(|(place, recorded)| {
                    place.is_some_and(|place| place > 0 && place <= recorded + BLOCK)
                }),
                format!(
                    "the transport is {:?}, and {:?} frames had been recorded",
                    seen.transport, seen.recorded
                ),
            ));
            checks.push(check_seen(
                "AUDIO_QUIET",
                seen.quiet,
                "nothing played until the user pressed Play",
            ));
            checks.push(check_seen(
                "AUDIO_PLAYS_ON",
                seen.again.as_ref().map(|again| again.is_ok()),
                format!("the project from that place on: {:?}", seen.again),
            ));
        }
        Doing::Exporting => {
            let pid = ended.and_then(|line| line["f"]["pid"].as_u64());
            let code = "EXPORT_INTERRUPTED";
            let named = seen.task.as_ref().map(|task| {
                let of = task.diagnostic.as_ref().map(|found| u64::from(found.pid));
                task.state == TaskState::Failed
                    && task.error.as_ref().is_some_and(|error| error.code == code)
                    && of.is_some()
                    && of == pid
            });
            checks.push(check_seen(
                "AUDIO_EXPORT_TOLD",
                named,
                "the task of the export names the process that ended",
            ));
            checks.push(check_seen(
                "AUDIO_EXPORT_SHOWN",
                seen.failure.as_ref().map(|text| text.starts_with(code)),
                format!("the failure on the page: {:?}", seen.failure),
            ));
            checks.push(check_seen(
                "AUDIO_EXPORT_LEFT",
                seen.left.map(|left| !left),
                "the export left no file",
            ));
            checks.push(check_seen(
                "AUDIO_EXPORTS_AGAIN",
                seen.exported.as_ref().map(|exported| exported.is_ok()),
                format!("the next export: {:?}", seen.exported),
            ));
        }
    }
    checks
}

/// Audio goes on ending until the guardian starts it no more, and ends again after the start that the user asked for.
#[derive(Default)]
struct Off {
    seen: SeenOff,
}
/// What the page shows when there is a reason why nothing can play, and what then works.
#[derive(Clone, Debug, Default)]
pub struct SeenOff {
    /// The state of audio on the page, and the failure of a Play.
    pub engine: Option<String>,
    pub play: Option<String>,
    /// Whether core took a change of the document.
    pub edited: Option<bool>,
    /// How many projects audio had loaded before the user asked for the sound.
    pub loaded: Option<usize>,
    /// What the page showed when the sound was back.
    pub again: Option<String>,
    pub same_page: Option<bool>,
}
impl SeenOff {
    /// Waits until the page names the reason, tries to play, and changes the document.
    fn look(&mut self, stage: &mut Stage, reason: &str) -> Result<()> {
        self.engine = Some(stage.shows("engine", |text| text.contains(reason))?);
        stage.press("play")?;
        self.play = Some(stage.shows("failure", |text| text != "none")?);
        self.edited = Some(stage.edit()?);
        Ok(())
    }
    fn judge(&self, state: &str, reason: &str) -> Vec<Check> {
        let named = |text: &String, before: &str| text.starts_with(&format!("{before}{reason}: "));
        let engine = self.engine.as_ref();
        vec![
            check_seen(
                "AUDIO_REASON",
                engine.map(|text| named(text, &format!("{state}: "))),
                format!("audio on the page: {engine:?}"),
            ),
            check_seen(
                "AUDIO_REFUSED",
                self.play.as_ref().map(|text| named(text, "")),
                format!("the failure of a Play: {:?}", self.play),
            ),
            check_seen(
                "AUDIO_EDITS",
                self.edited,
                "a change of the document is recorded",
            ),
        ]
    }
}
impl Case for Off {
    const NAME: &'static str = "audio-off";
    const AUDIO_COMES_BACK: bool = true;
    fn limit(&self) -> Duration {
        Duration::from_secs(240)
    }
    fn steps(&mut self, running: &mut Running) -> Result<()> {
        let mut stage = Stage { running };
        let page = stage.page()?;
        for number in 1..=STARTS {
            let audio = stage.audio(number)?;
            if number > 1 {
                stage.back(number - 1)?;
            }
            stage.end_audio(audio)?;
        }
        self.seen.look(&mut stage, SPENT)?;
        stage.rest(NO_MORE_STARTS)?;
        stage.press(START_AGAIN)?;
        // The page said `down` until now.
        stage.shows("engine", |text| text == "running")?;
        stage.press("play")?;
        self.seen.again = Some(stage.shows("transport", |text| text.starts_with("playing"))?);
        let audio = stage.audio(STARTS + 1)?;
        stage.end_audio(audio)?;
        stage.shows("engine", |text| text.contains(SPENT))?;
        stage.rest(NO_MORE_STARTS)?;
        self.seen.same_page = Some(stage.page()? == page);
        Ok(())
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge_off(&self.seen, lines)
    }
    fn caused(&self, line: &Line) -> bool {
        is_caused(line)
    }
    fn record(&self, result: &mut Value) {
        result["engine"] = json!(self.seen.engine);
        result["again"] = json!(self.seen.again);
    }
}
/// The button with which the user asks for the sound.
const START_AGAIN: &str = "start-again";
const SPENT: &str = "PROC_RESTART_BUDGET_SPENT";

pub fn judge_off(seen: &SeenOff, lines: &[Line]) -> Vec<Check> {
    let mut checks = judge_all(STARTS + 1, seen.same_page, lines);
    checks.extend(seen.judge("down", SPENT));
    // All starts but the last came by themselves, and the last one for the press.
    let audio = |line: &&Line| {
        let line = &line.value;
        line["role"] == "guardian" && line["f"]["instance"] == "audio"
    };
    let events = lines.iter().filter(audio).map(|line| &line.value["evt"]);
    let starts = events.filter(|event| {
        ["proc.started", "proc.startAgain"].contains(&event.as_str().unwrap_or(""))
    });
    let pressed: Vec<_> = starts.map(|event| event == "proc.startAgain").collect();
    let mut expected = [false; STARTS + 2];
    expected[STARTS] = true;
    checks.push(check_seen(
        "AUDIO_STARTS_AGAIN",
        seen.again.as_ref().map(|_| pressed == expected),
        format!(
            "the page after the press: {:?}, and the guardian was asked once, after {STARTS} starts",
            seen.again
        ),
    ));
    checks
}

/// Audio ends twice in a row while it loads the project, whose sound another program holds: audio waits a second for it.
/// Then the user can have the sound of the file.
#[derive(Default)]
struct Loads {
    seen: SeenOff,
}
impl Case for Loads {
    const NAME: &'static str = "audio-loads";
    const AUDIO_COMES_BACK: bool = true;
    fn limit(&self) -> Duration {
        Duration::from_secs(240)
    }
    fn steps(&mut self, running: &mut Running) -> Result<()> {
        let mut stage = Stage { running };
        let (app, wait) = (stage.running.app, stage.running.wait);
        let page = stage.page()?;
        let source = app.folder.media.join("held.wav");
        wav::fixture(&source, SOME_SOUND as usize, wait)?;
        let hold = fs::File::options().read(true).share_mode(0).open(&source);
        let held = hold.map_err(|error| wait.os("CreateFileW held source", error))?;
        smoke::new_project(&mut stage.core()?, &source, SOME_SOUND, wait)?;
        for number in 1..=2 {
            let audio = stage.audio(number)?;
            stage.until("a link of core to audio", |stage| {
                let lines = stage.running.app.logs("audio", wait)?;
                let linked = |line: &Line| {
                    line.value["pid"] == audio.pid && line.value["evt"] == "audio.sessionAccepted"
                };
                Ok(lines.iter().any(linked).then_some(()))
            })?;
            // Core sends the project a few messages later, and audio waits for the file much longer.
            stage.rest(Duration::from_millis(200))?;
            stage.end_audio(audio)?;
        }
        self.seen.look(&mut stage, LOAD_ENDED)?;
        stage.rest(QUIET)?;
        self.seen.loaded = Some(loads(&stage.running.app.logs("audio", wait)?));
        drop(held);
        stage.press(START_AGAIN)?;
        self.seen.again = Some(stage.shows("engine", |text| text == "running")?);
        self.seen.same_page = Some(stage.page()? == page);
        Ok(())
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge_loads(&self.seen, lines)
    }
    fn caused(&self, line: &Line) -> bool {
        is_caused(line)
    }
    fn record(&self, result: &mut Value) {
        result["engine"] = json!(self.seen.engine);
    }
}
const LOAD_ENDED: &str = "AUDIO_LOAD_ENDED";

pub fn judge_loads(seen: &SeenOff, lines: &[Line]) -> Vec<Check> {
    // An answer to the load before audio ended is no fault: the steps were too slow for the second that audio waits.
    let answered = count(lines, "audio", "audio.loadRefused");
    if answered > 0 {
        return vec![Check::new(
            "AUDIO_REASON",
            Status::CouldNotJudge,
            format!("audio answered to {answered} loads before it ended"),
        )];
    }
    let mut checks = judge_all(3, seen.same_page, lines);
    checks.extend(seen.judge("running", LOAD_ENDED));
    checks.push(check_seen(
        "AUDIO_KEPT_BACK",
        seen.loaded.map(|loaded| loaded == 1),
        format!(
            "{:?} projects were loaded before the press, expected only the one before",
            seen.loaded
        ),
    ));
    // Audio was there, so the guardian was not asked for another one.
    let (loaded, asked) = (loads(lines), about_audio(lines, "proc.startAgain").len());
    checks.push(check_seen(
        "AUDIO_STARTS_AGAIN",
        seen.again.as_ref().map(|_| (loaded, asked) == (2, 0)),
        format!(
            "the page after the press: {:?}, with {loaded} loads and {asked} requests to the guardian",
            seen.again
        ),
    ));
    checks
}
/// How many projects audio has loaded.
fn loads(lines: &[Line]) -> usize {
    count(lines, "audio", "audio.loaded")
}
