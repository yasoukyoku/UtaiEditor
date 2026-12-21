// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs one cell: starts a guardian with the children of the cell, makes them end, waits with a limit, and collects
//! what they left. A process is ended only by the guardian on request, or, if it is the guardian, through the handle of
//! its start.
use super::{
    cells::{Act, CHILD, CRASHES, Cell, DEAF, GUARDIAN, LEFT, TIMER},
    judge::{
        Evidence, Exit, Left, NewWindow, NotRun, Process, Record, Seen, forbids_reports, is_of,
    },
};
use crate::{
    application::epoch_ms,
    crash, desktop,
    processes::{self, scan_until_empty},
};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    ffi::OsStr,
    fs, io, mem,
    path::{Path, PathBuf},
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline, Error, Result,
    client::Client,
    end,
    logs::{self, Line, run8},
    plan::Program,
    run::{App, PreparedRun, RunFolder},
};
use utai_ipc::{RunId, pipe::PipeSuffix};
use utai_protocol::{methods::DiagInjectMethod, types::DiagInject};

/// The most that one start of the guardian may take with everything around it. The watchdog of the harness then ends the
/// guardian, whose job ends the children.
pub const START_LIMIT: Duration = Duration::from_secs(40);
/// How long the kit may take after that to clean up and to read what is known of the processes.
pub const CLEAN_UP: Duration = Duration::from_secs(5);
/// How long the kit waits for an end, or for the first dump, before it ends the guardian: longer than the judge allows.
const GIVE_UP: Duration = Duration::from_secs(12);
/// How long the kit waits for a `crash.capture`. It comes right after the line that tells that the process has started.
const CAPTURE_WITHIN: Duration = Duration::from_secs(5);
/// How long the kit looks for processes that are still there after the guardian. Its job ends them at once.
const GONE_WITHIN: Duration = Duration::from_secs(5);
const WINDOWS_EVERY: Duration = Duration::from_millis(50);
/// A child that waits to be ended goes by itself after this time, so that it cannot stay behind if the kit is ended. The
/// kit never waits as long.
const WAITS: Duration = Duration::from_secs(45);
const _: () = assert!(WAITS.as_secs() >= START_LIMIT.as_secs() + CLEAN_UP.as_secs());
/// Far more dumps than the guardian writes before it is ended, which are a few. A child that nobody stops is done with them
/// in less time than the others wait.
const MANY: &str = "500";
/// Makes the path of the root longer than the path of a socket may be, whatever folder it is in.
const LONG: usize = 82;

pub struct Place<'a> {
    /// The folder of this command, in which each cell has its root.
    pub folder: &'a Path,
    pub programs: &'a Path,
}

/// Runs the cell in a new root and returns the root's name and what each start of the guardian gave.
pub fn cell(place: &Place, cell: &Cell, round: u32, number: usize) -> (String, Vec<Seen>) {
    let mut name = format!("{number:03}");
    if matches!(cell.act, Act::LongRoot(_)) {
        name.push('-');
        name.extend(std::iter::repeat_n('l', LONG - name.len()));
    }
    let mut seen = Vec::new();
    if let Err(error) = starts(place, cell, round, &place.folder.join(&name), &mut seen) {
        seen.push(Err(without_processes(error)));
    }
    (name, seen)
}
fn without_processes(error: Error) -> NotRun {
    NotRun {
        error: error.to_string(),
        processes: Vec::new(),
    }
}

/// The name of the copy of `program` that this cell runs. Each one is its own program for Windows, which changes the heap
/// of a program that corrupted it several times.
fn copy_name(program: &str, cell: &Cell, round: u32) -> String {
    let short = match program {
        "utai-core.exe" => "core",
        "audio.exe" => "audio",
        _ => "tc",
    };
    format!("{short}-{}-{round}.exe", cell.name)
}

/// Adds what each start gave to `seen`. An error is one before or between two starts.
fn starts(place: &Place, cell: &Cell, round: u32, root: &Path, seen: &mut Vec<Seen>) -> Result<()> {
    let wait = Deadline::after("prepare cell", "copied programs", START_LIMIT);
    let run = RunId::generate().map_err(|error| wait.os("BCryptGenRandom run id", error))?;
    let folder = RunFolder::create_at(root, run, &wait)?;
    let root = folder.root.clone();
    let copy = |program: &str| -> Result<PathBuf> {
        let to = root.join(copy_name(program, cell, round));
        fs::copy(place.programs.join(program), &to)
            .map_err(|error| wait.os("CopyFileExW program", error))?;
        Ok(to)
    };
    let child = |program: &Path, instance: &str, args: &[&str]| {
        let mut child = Program::new(program, "test", instance);
        child.connects = false;
        child.args = args.iter().map(|arg| (*arg).into()).collect();
        child
    };
    let connected = |program: &Path, instance: &str, option: &str| {
        let waits = WAITS.as_millis().to_string();
        let mut child = child(program, instance, &["connect", option, &waits]);
        child.connects = true;
        child
    };
    let guardian = place.programs.join("UtaiEditor.exe");
    match &cell.act {
        Act::Trigger(words) | Act::LongRoot(words) => {
            let child = child(&copy("test-child.exe")?, CHILD, &words.arguments());
            let run = Run::new(folder, &guardian, vec![child], Begin::Trigger);
            seen.push(run.act(Start::finish));
        }
        Act::Quiet(args) => {
            let child = child(&copy("test-child.exe")?, CHILD, args);
            let run = Run::new(folder, &guardian, vec![child], Begin::Start);
            seen.push(run.act(Start::finish));
        }
        Act::MissingDll => {
            let child = child(&copy("test-missing-dll.exe")?, CHILD, &[]);
            let run = Run::new(folder, &guardian, vec![child], Begin::Start);
            seen.push(run.act(Start::finish));
        }
        Act::End(code) => {
            let waits = connected(&copy("test-child.exe")?, CHILD, "--exit-after-ms");
            let run = Run::new(folder, &guardian, vec![waits], Begin::Asked);
            seen.push(run.act(|start| {
                start.ready()?;
                start.end_children(&[CHILD], *code)?;
                start.finish()
            }));
        }
        Act::Product => {
            let mut core = Program::new(copy("utai-core.exe")?, "core", "core");
            core.ready_event = Some("core.started".into());
            let mut audio = Program::new(copy("audio.exe")?, "audio", "audio");
            audio.ready_event = Some("audio.started".into());
            audio.args = vec!["--output".into(), "null".into()];
            // Neither of the two ends by itself. If the kit is gone, this one ends the guardian and with it both.
            let timer = connected(&copy("test-child.exe")?, TIMER, "--ask-inject-after-ms");
            let run = Run::new(folder, &guardian, vec![timer, core, audio], Begin::Asked);
            seen.push(run.act(|start| {
                start.ready()?;
                for log in ["core", "audio"] {
                    start.capture(log);
                }
                start.end_children(&["audio", "core", TIMER], None)?;
                start.finish()
            }));
        }
        Act::Inject(_) | Act::EndGuardian => {
            let program = copy("test-child.exe")?;
            let waits = WAITS.as_millis().to_string();
            let mut asks = vec!["requestDump", "--trigger", "crashHandler"];
            let fault = match &cell.act {
                // One dump, which is finished before the crash: while Windows writes a dump, it takes the error mode away
                // that forbids error reports (docs/dev/crash-capture.md).
                Act::Inject(fault) => {
                    asks.extend(["--exit-after-ms", &waits]);
                    let fault = fault.clone();
                    Some(DiagInject { fault })
                }
                _ => {
                    asks.extend(["--count", MANY]);
                    None
                }
            };
            let children = vec![
                child(&program, LEFT, &asks),
                child(&program, DEAF, &["idle", "--exit-after-ms", &waits]),
            ];
            let run = Run::new(folder, &guardian, children, Begin::Asked);
            let first = run.act(|start| start.interrupt(fault));
            let left = match &first {
                Ok(evidence) => evidence.children[0].pid,
                Err(_) => {
                    seen.push(first);
                    return Ok(());
                }
            };
            seen.push(first);
            let before = files(&root.join("logs").join("crash"), &wait)?;
            let folder = RunFolder::assembled(&root, &wait)?;
            let crashes = child(&program, CHILD, &CRASHES.arguments());
            let mut run = Run::new(folder, &guardian, vec![crashes], Begin::Trigger);
            run.earlier = Some((LEFT, left));
            let mut second = run.act(Start::finish);
            if let Ok(Evidence {
                left: Some(left), ..
            }) = &mut second
            {
                left.before = before;
            }
            seen.push(second);
        }
    }
    Ok(())
}

/// From when the time to the end of the children counts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Begin {
    /// From the line with which test-child says that it is about to crash.
    Trigger,
    /// From their start, because they say nothing.
    Start,
    /// From the request that ends them. Until then nothing makes them end.
    Asked,
}

/// A start that is about to be made.
struct Run<'a> {
    folder: RunFolder,
    guardian: &'a Path,
    programs: Vec<Program>,
    begin: Begin,
    /// The child of an earlier start in the same root whose dumps this start finds.
    earlier: Option<(&'static str, u32)>,
}
impl<'a> Run<'a> {
    fn new(folder: RunFolder, guardian: &'a Path, programs: Vec<Program>, begin: Begin) -> Self {
        Self {
            folder,
            guardian,
            programs,
            begin,
            earlier: None,
        }
    }
    /// Starts the guardian, lets `act` make everything end, and collects what is left.
    fn act(self, act: impl FnOnce(&mut Start) -> Result<()>) -> Seen {
        let mut start = Start::launch(self).map_err(without_processes)?;
        let acted = start.children_started().and_then(|()| act(&mut start));
        let collected = acted.and_then(|()| start.collect());
        collected.map_err(|error| start.failed(error))
    }
}

/// A running guardian with its children.
struct Start {
    app: App,
    wait: Deadline,
    windows: Option<WindowWatch>,
    begin: Begin,
    earlier: Option<(&'static str, u32)>,
    guardian: Process,
    children: Vec<Process>,
    /// When each child was seen first, or was asked to end.
    from: Vec<Instant>,
    notes: Vec<String>,
}

impl Start {
    fn launch(run: Run) -> Result<Self> {
        let wait = Deadline::after("run cell", "end of the guardian", START_LIMIT);
        let windows = WindowWatch::start().map_err(|error| wait.fail(error.to_string()))?;
        let app = PreparedRun::new(run.folder, run.guardian, run.programs, true, wait.clone())?
            .launch_with(|start| start.spawn(&wait))?;
        let guardian = Process {
            instance: GUARDIAN.into(),
            program: file_name(run.guardian),
            pid: app.guardian.process().pid,
            ..Process::default()
        };
        Ok(Self {
            app,
            wait,
            windows: Some(windows),
            begin: run.begin,
            earlier: run.earlier,
            guardian,
            children: Vec::new(),
            from: Vec::new(),
            notes: Vec::new(),
        })
    }

    /// Waits until the guardian has started every child.
    fn children_started(&mut self) -> Result<()> {
        self.guardian.start = self.app.guardian.process().creation_time(&self.wait)?;
        let started = self
            .app
            .wait_event(GUARDIAN, "guardian.started", |_| true, &self.wait)?;
        if started.value["f"]["diagnostics"] != true {
            return Err(self.wait.fail(
                "guardian.started diagnostics is false or missing; build the guardian with --features diag",
            ));
        }
        for program in &self.app.programs {
            let of_child = |line: &Value| line["f"]["instance"] == program.instance;
            let line = self
                .app
                .wait_event(GUARDIAN, "proc.started", of_child, &self.wait)?;
            self.children
                .push(started_child(program, &line, self.begin));
            self.from.push(Instant::now());
        }
        Ok(())
    }

    /// Waits until every child is ready.
    fn ready(&self) -> Result<()> {
        let Err(error) = self.app.wait_started(&self.wait) else {
            return Ok(());
        };
        // How a child ended is for the judge to say, and the harness can only guess why.
        let lines = self.app.logs(GUARDIAN, &self.wait)?;
        let ended = lines.iter().any(|line| line.value["evt"] == "proc.ended");
        Err(if ended {
            self.wait.fail("a child ended before all were ready")
        } else {
            error
        })
    }

    /// The fields of the `crash.capture` in a log. If it does not come soon, it is for the judge to miss it.
    fn capture(&self, log: &str) -> Option<Value> {
        let wait = self
            .wait
            .capped("run cell", "crash.capture", CAPTURE_WITHIN);
        let line = self.app.wait_event(log, "crash.capture", |_| true, &wait);
        line.ok().map(|mut line| line.value["f"].take())
    }

    fn client(&self) -> Result<Client> {
        Client::connect(
            &self.app.folder.run,
            PipeSuffix::Guardian,
            GUARDIAN,
            &self.wait,
        )
    }

    /// Asks the guardian to end these children, one after the other.
    fn end_children(&mut self, instances: &[&str], code: Option<u32>) -> Result<()> {
        let mut client = self.client()?;
        for instance in instances {
            let lines = self.app.logs(GUARDIAN, &self.wait)?;
            for (child, from) in self.children.iter_mut().zip(&mut self.from) {
                if child.instance != *instance || end_of(&lines, instance).is_some() {
                    continue;
                }
                self.app.mark_external(instance);
                child.begun_ms = Some(epoch_ms());
                *from = Instant::now();
                // After its last child the guardian ends, and its answer may not leave any more.
                let asked =
                    end::by_guardian(&mut client, child.pid, &child.start, code, &self.wait);
                if let Err(error) = asked {
                    self.notes.push(format!("end of {instance}: {error}"));
                }
            }
        }
        Ok(())
    }

    /// Waits until the children and then the guardian have ended, or gives up.
    fn finish(&mut self) -> Result<()> {
        for index in 0..self.children.len() {
            self.follow(index)?;
        }
        self.guardian.begun_ms = self.last_child_ended();
        let from = Instant::now();
        let limit = self.wait.capped("run cell", "end of the guardian", GIVE_UP);
        let ends = self.guardian.begun_ms.is_some();
        while ends && self.app.guardian.process().exit_code(&self.wait)?.is_none() {
            if limit.pause().is_err() {
                break;
            }
        }
        let code = self.app.guardian.process().exit_code(&self.wait)?;
        self.guardian_ended(code, from)
    }
    /// When the last child ended, if all did. This makes the guardian end.
    fn last_child_ended(&self) -> Option<i64> {
        let ends: Option<Vec<_>> = self.children.iter().map(|child| child.ended_ms).collect();
        ends.filter(|ends| ends.len() == self.app.programs.len())?
            .into_iter()
            .max()
    }
    fn guardian_ended(&mut self, code: Option<u32>, from: Instant) -> Result<()> {
        // Not if the watchdog ended it.
        self.app.guardian.check()?;
        match code {
            Some(code) => {
                self.guardian.took = Some(from.elapsed());
                self.guardian.ended_ms = Some(epoch_ms());
                self.guardian.exit = Exit::Code(code);
            }
            // Its job ends what still runs.
            None => {
                self.app.end(&self.wait)?;
            }
        }
        Ok(())
    }

    /// Waits until the guardian says that the child has ended, or gives up.
    fn follow(&mut self, index: usize) -> Result<()> {
        let child = &mut self.children[index];
        let mut from = self.from[index];
        loop {
            // In this order: the log of a guardian that has ended is whole, and a trigger that is seen now came before an
            // end that is not.
            let gone = self.app.guardian.process().exit_code(&self.wait)?.is_some();
            let ended = end_of(&self.app.logs(GUARDIAN, &self.wait)?, &child.instance);
            if self.begin == Begin::Trigger && child.trigger.is_none() {
                child.trigger = trigger(&self.app, &child.instance, &self.wait)?;
                // If the end is already there, the time counts from the start of the child and is too long, never too
                // short.
                if child.trigger.is_some() && ended.is_none() {
                    child.begun_ms = Some(epoch_ms());
                    from = Instant::now();
                }
            }
            if let Some(fields) = ended {
                child.ended_ms = Some(epoch_ms());
                child.took = Some(from.elapsed());
                child.exit = Exit::Ended(fields);
                return Ok(());
            }
            if gone || from.elapsed() >= GIVE_UP {
                return Ok(());
            }
            self.wait.pause()?;
        }
    }

    /// Ends the guardian after the first dump: with a fault of its own, or through the handle of its start.
    fn interrupt(&mut self, fault: Option<DiagInject>) -> Result<()> {
        if fault.is_some()
            && !self
                .capture(GUARDIAN)
                .is_some_and(|fields| forbids_reports(&fields))
        {
            // What is wrong with its line is for the judge to say.
            let note = "the guardian does not say that it forbids error reports, so it was not made to crash";
            self.notes.push(note.into());
            self.app.end(&self.wait)?;
            return Ok(());
        }
        // Before the first dump, so that few of them follow if there are more.
        let mut client = self.client()?;
        let limit = self.wait.capped("run cell", "first dump", GIVE_UP);
        self.app
            .wait_event(GUARDIAN, "crash.dumpWritten", |_| true, &limit)?;
        self.guardian.begun_ms = Some(epoch_ms());
        let from = Instant::now();
        let code = match fault {
            Some(fault) => {
                // The answer can be lost with the guardian.
                let answer = client.call::<DiagInjectMethod>(&fault, &self.wait);
                if let Err(error) = answer {
                    self.notes.push(format!("diag.inject: {error}"));
                }
                let limit = self
                    .wait
                    .capped("run cell", "crash of the guardian", GIVE_UP);
                self.app.guardian.process().wait(&limit).ok()
            }
            None => Some(self.app.end(&self.wait)?),
        };
        self.guardian_ended(code, from)
    }

    /// Everything of the start that is there after the guardian has ended.
    fn collect(&mut self) -> Result<Evidence> {
        let wait = &self.wait;
        let root = &self.app.folder.root;
        let text = root.to_string_lossy();
        let scan = wait.capped("run cell", "end of the job", GONE_WITHIN);
        let from = Instant::now();
        let survivors = scan_until_empty(&text, &text, &[], &scan)
            .map_err(|error| wait.fail(error.to_string()))?;
        let gone = from.elapsed();
        let guardian = self.app.logs(GUARDIAN, wait)?;
        let mut captures = Vec::new();
        for log in [GUARDIAN]
            .into_iter()
            .chain(self.app.programs.iter().map(|p| p.log_name.as_str()))
        {
            for line in self.app.logs(log, wait)? {
                if line.value["evt"] == "crash.capture" {
                    captures.push((log.to_owned(), line.value["f"].clone()));
                }
            }
        }
        let folder = root.join("logs").join("crash");
        let is_earlier = |file: &str| {
            self.earlier
                .is_some_and(|(instance, pid)| is_of(file, instance, pid))
        };
        let (mut records, mut other_files, mut after) = (Vec::new(), Vec::new(), Vec::new());
        for file in files(&folder, wait)? {
            if is_earlier(&file) {
                after.push(file);
            } else if file.ends_with(".json") {
                let bytes =
                    fs::read(folder.join(&file)).map_err(|error| wait.os("read record", error))?;
                let fields = serde_json::from_slice(&bytes).map_err(|_| "no JSON".to_owned());
                records.push(Record { file, fields });
            } else if !file.ends_with(".dmp") {
                other_files.push(file);
            }
        }
        let mut dumps = crash::new_dumps(&folder, &[]);
        dumps.retain(|dump| {
            !dump
                .path
                .file_name()
                .is_some_and(|name| is_earlier(&name.to_string_lossy()))
        });
        let left = self.earlier.map(|_| Left {
            before: Vec::new(),
            after,
            said: guardian
                .iter()
                .filter_map(|line| {
                    let event = line.value["evt"].as_str()?;
                    let is_crash = event.starts_with("crash.") && event != "crash.capture";
                    is_crash.then(|| (event.to_owned(), line.value["f"].clone()))
                })
                .collect(),
        });
        self.note_ends(&guardian);
        Ok(Evidence {
            run: run8(&self.app.folder.run).into(),
            guardian: mem::take(&mut self.guardian),
            children: mem::take(&mut self.children),
            survivors: survivors.into_iter().map(|process| process.name).collect(),
            gone,
            windows: self
                .windows
                .take()
                .map_or(Ok(Vec::new()), WindowWatch::finish),
            dumps,
            records,
            other_files,
            captures,
            left,
            notes: mem::take(&mut self.notes),
        })
    }

    /// Adds the ends in the guardian's log of children that nobody waited for.
    fn note_ends(&mut self, guardian: &[Line]) {
        for child in &mut self.children {
            if matches!(child.exit, Exit::Unknown)
                && let Some(fields) = end_of(guardian, &child.instance)
            {
                child.exit = Exit::Ended(fields);
                child.ended_ms = Some(epoch_ms());
            }
        }
    }

    /// What is known of the processes after a step that failed. It ends those that still run.
    fn failed(&mut self, error: Error) -> NotRun {
        let mut errors = vec![error.to_string()];
        let wait = Deadline::after("clean up cell", "end of the guardian", CLEAN_UP);
        // Later than this it can have been the watchdog that ended the guardian.
        let in_time = self.wait.check().is_ok();
        if let Ok(Some(code)) = self.app.guardian.process().exit_code(&wait)
            && in_time
        {
            self.guardian.exit = Exit::Code(code);
        }
        if let Err(error) = self.app.end(&wait) {
            errors.push(error.to_string());
        }
        self.guardian.ended_ms.get_or_insert_with(epoch_ms);
        match self.app.logs(GUARDIAN, &wait) {
            Ok(lines) => {
                for program in &self.app.programs {
                    let is_known = |child: &Process| child.instance == program.instance;
                    if !self.children.iter().any(is_known)
                        && let Some(line) = lines.iter().find(|line| {
                            line.value["evt"] == "proc.started"
                                && line.value["f"]["instance"] == program.instance
                        })
                    {
                        self.children.push(started_child(program, line, self.begin));
                    }
                }
                self.note_ends(&lines);
            }
            Err(error) => errors.push(error.to_string()),
        }
        self.guardian.begun_ms = self.guardian.begun_ms.or(self.last_child_ended());
        let mut processes = vec![mem::take(&mut self.guardian)];
        processes.append(&mut self.children);
        NotRun {
            error: errors.join("; "),
            processes,
        }
    }
}

/// The child of a `proc.started` of the guardian.
fn started_child(program: &Program, line: &Line, begin: Begin) -> Process {
    let fields = &line.value["f"];
    Process {
        instance: program.instance.clone(),
        program: file_name(&program.program),
        pid: fields["pid"].as_u64().unwrap_or(0) as u32,
        start: fields["processStartTime"].as_str().unwrap_or("").into(),
        begun_ms: (begin != Begin::Asked).then(epoch_ms),
        ..Process::default()
    }
}
/// The fields of the `proc.ended` of this child.
fn end_of(guardian: &[Line], instance: &str) -> Option<Value> {
    let mut ends = guardian
        .iter()
        .filter(|line| line.value["evt"] == "proc.ended");
    let line = ends.find(|line| line.value["f"]["instance"] == instance)?;
    Some(line.value["f"].clone())
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(OsStr::new(""));
    name.to_string_lossy().into_owned()
}

/// The names in a folder that need not be there, in their order.
fn files(folder: &Path, wait: &Deadline) -> Result<Vec<String>> {
    let entries = match fs::read_dir(folder).and_then(Iterator::collect::<io::Result<Vec<_>>>) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(wait.os("read_dir crash folder", error)),
    };
    let mut names: Vec<_> = entries
        .into_iter()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

/// The thread and the words of `trigger <thread> <words>` in what the child wrote.
fn trigger(app: &App, instance: &str, wait: &Deadline) -> Result<Option<(u32, String)>> {
    let prefix = format!("{instance}.{}.stdio.", run8(&app.folder.run));
    for path in logs::numbered(&app.folder.root.join("logs"), &prefix, ".log", wait)? {
        let bytes = fs::read(&path).map_err(|error| wait.os("read output", error))?;
        let text = String::from_utf8_lossy(&bytes);
        let whole = text
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'));
        for line in whole {
            if let Some((thread, words)) = line
                .strip_prefix("out trigger ")
                .and_then(|rest| rest.trim_end().split_once(' '))
                && let Ok(thread) = thread.parse()
            {
                return Ok(Some((thread, words.into())));
            }
        }
    }
    Ok(None)
}

/// Looks for new windows on this desktop until it is told to stop, and once more then.
struct WindowWatch {
    stop: mpsc::Sender<()>,
    thread: JoinHandle<std::result::Result<Vec<NewWindow>, String>>,
}
impl WindowWatch {
    fn start() -> std::result::Result<Self, crate::Error> {
        let mut known: BTreeSet<_> = desktop::shown()?
            .iter()
            .map(|window| window.handle)
            .collect();
        let (stop, stopped) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("cell-windows".into())
            .spawn(move || {
                let mut found = Vec::new();
                loop {
                    let last = !matches!(
                        stopped.recv_timeout(WINDOWS_EVERY),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    );
                    let mut new = desktop::shown().map_err(|error| error.to_string())?;
                    new.retain(|window| known.insert(window.handle));
                    if !new.is_empty() {
                        let running = processes::snapshot().map_err(|error| error.to_string())?;
                        found.extend(new.into_iter().map(|window| {
                            NewWindow {
                                pid: window.pid,
                                class: window.class,
                                owner: running
                                    .iter()
                                    .find(|process| process.pid == window.pid)
                                    .map(|process| process.name.clone()),
                            }
                        }));
                    }
                    if last {
                        return Ok(found);
                    }
                }
            })
            .map_err(|error| {
                crate::Error::os(
                    "window watch",
                    "CreateThread",
                    error.raw_os_error().unwrap_or(0) as u32,
                )
            })?;
        Ok(Self { stop, thread })
    }
    fn finish(self) -> std::result::Result<Vec<NewWindow>, String> {
        let _ = self.stop.send(());
        self.thread
            .join()
            .unwrap_or_else(|_| Err("the window watch panicked".into()))
    }
}
