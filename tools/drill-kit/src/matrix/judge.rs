// SPDX-License-Identifier: GPL-3.0-or-later
//! What was seen of one start of the guardian, and the checks that compare it with what the cell expects. Nothing here
//! touches a process or a file.
use super::cells::{CHILD, CORE, End, GUARDIAN, Leaves};
use crate::{
    Check, Status,
    crash::{Content, NewDump},
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

/// How long the end of a process may take after it was made to end.
pub const ENDS_WITHIN: Duration = Duration::from_secs(10);
/// SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX: no error report and no dialog of Windows.
const ERROR_MODE: u64 = 0x8003;
/// The programs with which Windows shows an error of another program.
const REPORTERS: [&str; 3] = ["WerFault.exe", "WerFaultSecure.exe", "csrss.exe"];
/// The events about a child that tell what became of it. The guardian writes them, and core logs those that it hears.
pub const TOLD: [&str; 5] = [
    "proc.started",
    "proc.hang",
    "proc.ended",
    "proc.restarting",
    "proc.notRestarted",
];
/// The trigger in the record of a dump of a process that hangs.
const HANG_TRIGGER: &str = "hangWatchdog";

/// What one start of the guardian has to give.
#[derive(Clone, Debug)]
pub struct Expected {
    /// Each process ends in less time than this.
    pub within: Duration,
    /// The windows of these processes or of the programs that report an error.
    pub windows: usize,
    /// The exit code of the guardian.
    pub guardian: u32,
    /// The children that end before the guardian, by instance. Without one, only that no child ended is judged.
    pub ends: Vec<(&'static str, End)>,
    /// What the child says that it is about to do. Judged only in a cell in which it says something.
    pub says: Option<&'static str>,
    /// The logs with a `crash.capture`, and whether it says that a crash would leave a dump.
    pub captures: Vec<(&'static str, bool)>,
    /// The event with which this start tells of each dump that an earlier one left. Judged only if there is one.
    pub finished: Option<&'static str>,
    /// What becomes of the instance that the cell ends. Judged only in a cell about one.
    pub news: Option<News>,
}

/// What the guardian says about one instance and what core hears of it, as events of `TOLD` in their order.
#[derive(Clone, Debug)]
pub struct News {
    pub about: &'static str,
    pub guardian: Vec<&'static str>,
    /// Without core in the cell, nothing.
    pub core: Option<Vec<&'static str>>,
    /// The code with which core hears that the instance stays off. Without one, core hears no code.
    pub off: Option<&'static str>,
    /// How many processes of audio load the project that the cell makes.
    pub loads: usize,
}

/// An event of `TOLD` in a log, the instance that it is about, and the code of its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Told {
    pub log: String,
    pub event: String,
    pub about: String,
    pub code: Option<String>,
}

/// A process of the start. Times are those of the kit's clock in milliseconds since 1970, in UTC.
#[derive(Clone, Debug, Default)]
pub struct Process {
    pub instance: String,
    /// The file name of the program.
    pub program: String,
    pub pid: u32,
    /// The creation time that Windows gives, in units of 100 ns since 1601.
    pub start: String,
    /// The thread and the words of the line with which test-child says what it is about to do.
    pub trigger: Option<(u32, String)>,
    /// When the process was made to end: by its own command line, by a request, or by the end of what it waited for.
    pub begun_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    /// The time between the two, from the clock that never goes back.
    pub took: Option<Duration>,
    pub exit: Exit,
}
#[derive(Clone, Debug, Default)]
pub enum Exit {
    /// The process did not end by itself in time, or nothing says how it ended.
    #[default]
    Unknown,
    /// The code that the kit read through its own handle.
    Code(u32),
    /// The fields of `proc.ended`.
    Ended(Value),
}
impl Process {
    pub fn text(&self, field: &str) -> Option<&str> {
        match &self.exit {
            Exit::Ended(fields) => fields[field].as_str(),
            _ => None,
        }
    }
    /// How the process ended, if it did so before anything made it end.
    pub fn ended_early(&self) -> Option<String> {
        let exit = match &self.exit {
            _ if self.begun_ms.is_some() => return None,
            Exit::Unknown => return None,
            Exit::Code(exit) => code(*exit),
            Exit::Ended(fields) => fields["exitCode"].as_str().unwrap_or("no code").into(),
        };
        Some(format!(
            "{} ended with {exit} before anything made it end",
            self.instance
        ))
    }
}

/// Why a start could not be judged, and the processes that it had: the guardian first, if it was started.
#[derive(Clone, Debug)]
pub struct NotRun {
    pub error: String,
    pub processes: Vec<Process>,
}
/// What one start gave.
pub type Seen = Result<Evidence, NotRun>;

/// A window that was not there before the start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewWindow {
    pub pid: u32,
    pub class: String,
    /// The program of the window, unless it had ended before it could be asked.
    pub owner: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Record {
    pub file: String,
    /// What is in it, or why it cannot be read.
    pub fields: Result<Value, String>,
}

/// What an ended guardian left in the crash folder and what the next start made of it.
#[derive(Clone, Debug, Default)]
pub struct Left {
    /// The files between the two starts.
    pub before: Vec<String>,
    /// Those of them, or named after them, that are there in the end.
    pub after: Vec<String>,
    /// The events `crash.*` of the next start, with their fields.
    pub said: Vec<(String, Value)>,
}

#[derive(Clone, Debug)]
pub struct Evidence {
    /// The first eight digits of the run id, which are in the names of its logs.
    pub run: String,
    pub guardian: Process,
    pub children: Vec<Process>,
    /// The programs below the root of the app that the kit still found when it stopped waiting for their end.
    pub survivors: Vec<String>,
    /// How long after the end of the guardian the kit looked for them until it found none or stopped.
    pub gone: Duration,
    pub windows: Result<Vec<NewWindow>, String>,
    /// Without those that an earlier start left.
    pub dumps: Vec<NewDump>,
    pub records: Vec<Record>,
    /// Files in the crash folder that are neither a dump nor a record.
    pub other_files: Vec<String>,
    /// The fields of each `crash.capture`, by log.
    pub captures: Vec<(String, Value)>,
    pub left: Option<Left>,
    /// The events of `TOLD` in the logs of the guardian and of core, in their order.
    pub told: Vec<Told>,
    /// The log files of audio with an `audio.loaded` of the project that the cell made, one for each process.
    pub loads: Vec<String>,
    /// Calls that failed without a consequence of their own.
    pub notes: Vec<String>,
}
impl Evidence {
    fn child(&self, instance: &str) -> Option<&Process> {
        self.children
            .iter()
            .find(|child| child.instance == instance)
    }
    /// Whether the window belongs to a process of the start or to a program that shows an error.
    pub fn is_judged(&self, window: &NewWindow) -> bool {
        window.pid == self.guardian.pid
            || self.children.iter().any(|child| child.pid == window.pid)
            || window.owner.as_ref().is_some_and(|owner| {
                REPORTERS
                    .iter()
                    .any(|reporter| owner.eq_ignore_ascii_case(reporter))
            })
    }
}

pub fn code(code: u32) -> String {
    format!("0x{code:08X}")
}
fn name(dump: &NewDump) -> String {
    let name = dump.path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
/// Whether the guardian named a file of the crash folder after this process.
pub fn is_of(file: &str, instance: &str, pid: u32) -> bool {
    let stem = file.split('.').next().unwrap_or_default();
    stem.strip_prefix(instance)
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|rest| rest.strip_suffix(&pid.to_string()))
        .is_some_and(|rest| rest.ends_with('-'))
}

/// Why a check does not pass.
enum Problem {
    Finding(String),
    /// The evidence is missing.
    Missing(String),
}
use Problem::{Finding, Missing};
type Outcome = Result<String, Problem>;

pub fn judge(expected: &Expected, evidence: &Evidence) -> Vec<Check> {
    let mut checks = vec![
        check("CELL_ENDED", ended(expected, evidence)),
        check("CELL_WINDOW", windows(expected, evidence)),
        check("CELL_EXIT", exits(expected, evidence)),
    ];
    if let Some(words) = expected.says {
        checks.push(check("CELL_TRIGGER", trigger(words, evidence)));
    }
    if !expected.ends.is_empty() {
        checks.push(check("CELL_CLASS", classes(expected, evidence)));
        checks.push(check("CELL_DUMP", dumps(expected, evidence)));
        checks.push(check("CELL_RECORD", records(expected, evidence)));
    }
    checks.push(check("CELL_CAPTURE", captures(expected, evidence)));
    if let Some(event) = expected.finished {
        checks.push(check("CELL_LEFT", left(event, evidence)));
    }
    if let Some(news) = &expected.news {
        checks.push(check("CELL_NEWS", told(news, evidence)));
    }
    checks
}
/// The checks of a start without evidence. It is never a pass, and a process that ended on its own is a finding.
pub fn judge_not_run(seen: &NotRun) -> Vec<Check> {
    let mut checks = vec![not_run(seen.error.clone())];
    if let Some(early) = seen.processes.iter().find_map(Process::ended_early) {
        checks.push(check("CELL_ENDED", Err(Finding(early))));
    }
    checks
}
pub fn not_run(error: String) -> Check {
    check("CELL_RUN", Err(Missing(error)))
}
fn check(code: &'static str, outcome: Outcome) -> Check {
    match outcome {
        Ok(detail) => Check::new(code, Status::Pass, detail),
        Err(Finding(detail)) => Check::new(code, Status::Finding, detail),
        Err(Missing(detail)) => Check::new(code, Status::CouldNotJudge, detail),
    }
}

fn ended(expected: &Expected, evidence: &Evidence) -> Outcome {
    let limit = expected.within.as_millis();
    let mut all = evidence.children.iter().chain([&evidence.guardian]);
    if let Some(early) = all.find_map(Process::ended_early) {
        return Err(Finding(early));
    }
    let children = expected.ends.iter().map(|(instance, _)| {
        let missing = || Missing(format!("{instance} did not start"));
        evidence.child(instance).ok_or_else(missing)
    });
    let mut longest = Duration::ZERO;
    for process in children.chain([Ok(&evidence.guardian)]) {
        let process = process?;
        let instance = &process.instance;
        if process.begun_ms.is_none() {
            return Err(Missing(format!("{instance} was not made to end")));
        }
        let Some(took) = process.took else {
            return Err(Finding(format!("{instance} did not end by itself")));
        };
        if took >= expected.within {
            let took = took.as_millis();
            return Err(Finding(format!(
                "{instance} ended after {took} ms, limit {limit} ms"
            )));
        }
        longest = longest.max(took);
    }
    let gone = evidence.gone.as_millis();
    if !evidence.survivors.is_empty() {
        let survivors = evidence.survivors.join(", ");
        return Err(Finding(format!(
            "still running {gone} ms after the guardian: {survivors}"
        )));
    }
    Ok(format!(
        "every end took at most {} ms, limit {limit} ms; nothing ran {gone} ms after the guardian",
        longest.as_millis()
    ))
}

/// That the child did what the cell is about, and not another crash that ends with the same code.
fn trigger(words: &str, evidence: &Evidence) -> Outcome {
    let Some(child) = evidence.child(CHILD) else {
        return Err(Missing(format!("{CHILD} did not start")));
    };
    match &child.trigger {
        None => Err(Missing(format!("{CHILD} did not say what it would do"))),
        Some((thread, said)) if said == words => {
            Ok(format!("{CHILD} said {words} on its thread {thread}"))
        }
        Some((_, said)) => Err(Finding(format!("{CHILD} said {said}, expected {words}"))),
    }
}

fn windows(expected: &Expected, evidence: &Evidence) -> Outcome {
    let windows = match &evidence.windows {
        Ok(windows) => windows,
        Err(error) => return Err(Missing(error.clone())),
    };
    let (judged, others): (Vec<_>, Vec<_>) = windows
        .iter()
        .partition(|window| evidence.is_judged(window));
    let detail = format!(
        "{} windows of these processes or of an error report, expected {}; {} of other programs",
        judged.len(),
        expected.windows,
        others.len()
    );
    if judged.len() == expected.windows {
        Ok(detail)
    } else {
        Err(Finding(detail))
    }
}

fn exits(expected: &Expected, evidence: &Evidence) -> Outcome {
    let mut seen = Vec::new();
    for (instance, end) in &expected.ends {
        let exit = evidence
            .child(instance)
            .and_then(|child| child.text("exitCode"));
        let Some(exit) = exit else {
            return Err(Missing(format!("nothing says how {instance} ended")));
        };
        seen.push((*instance, exit.to_owned(), code(end.exit)));
    }
    let Exit::Code(exit) = evidence.guardian.exit else {
        return Err(Missing("the guardian did not end by itself".into()));
    };
    seen.push(("guardian", code(exit), code(expected.guardian)));
    for (instance, exit, wanted) in &seen {
        if exit != wanted {
            return Err(Finding(format!(
                "{instance} ended with {exit}, expected {wanted}"
            )));
        }
    }
    let seen: Vec<_> = seen
        .iter()
        .map(|(who, exit, _)| format!("{who} {exit}"))
        .collect();
    Ok(seen.join(", "))
}

fn classes(expected: &Expected, evidence: &Evidence) -> Outcome {
    let mut seen = Vec::new();
    for (instance, end) in &expected.ends {
        let child = evidence.child(instance);
        let Some(name) = child.and_then(|child| child.text("exitCodeName")) else {
            return Err(Missing(format!("nothing says how {instance} ended")));
        };
        let class = child.and_then(|child| child.text("endClass"));
        let say = |name: &str, class: Option<&str>| {
            format!("{name} of class {}", class.unwrap_or("none"))
        };
        let is = say(name, class);
        if (name, class) != (end.name, Some(end.class)) {
            let wanted = say(end.name, Some(end.class));
            return Err(Finding(format!("{instance} is {is}, expected {wanted}")));
        }
        seen.push(format!("{instance} is {is}"));
    }
    Ok(seen.join(", "))
}

fn dumps(expected: &Expected, evidence: &Evidence) -> Outcome {
    let mut foreign: BTreeSet<_> = evidence.dumps.iter().map(name).collect();
    let mut seen = Vec::new();
    for (instance, end) in &expected.ends {
        let Some(child) = evidence.child(instance) else {
            return Err(Missing(format!("{instance} did not start")));
        };
        let own: Vec<_> = evidence
            .dumps
            .iter()
            .filter(|dump| is_of(&name(dump), instance, child.pid))
            .collect();
        for dump in &own {
            foreign.remove(&name(dump));
        }
        let (count, wanted, names_thread) = match end.leaves {
            Leaves::Dumps {
                count,
                code,
                names_thread,
                ..
            } => (count, Some(code), names_thread),
            // A dump from outside has no exception, so it names neither a thread nor a code.
            Leaves::HangDump => (1, None, false),
            _ => (0, None, false),
        };
        if own.len() != count {
            return Err(Finding(format!(
                "{instance} left {} dumps, expected {count}",
                own.len()
            )));
        }
        for dump in own {
            let file = name(dump);
            let facts = match &dump.content {
                Content::Complete(facts) => facts,
                Content::Unfinished => return Err(Finding(format!("{file} is not whole"))),
                Content::Unreadable(error) => {
                    return Err(Finding(format!("{file} cannot be read: {error}")));
                }
            };
            // If the child did not name its thread, the check of the trigger says so.
            let thread = child.trigger.as_ref().map(|(thread, _)| *thread);
            let thread = thread.or(facts.thread);
            let number = |fact: Option<u32>| fact.map_or("none".into(), |fact| fact.to_string());
            let hex = |fact: Option<u32>| fact.map_or("none".into(), code);
            let named = |fact: Option<u32>| fact.filter(|_| names_thread);
            for (what, is, wanted) in [
                ("pid", number(facts.pid), number(Some(child.pid))),
                ("thread", number(facts.thread), number(named(thread))),
                ("code", hex(facts.code), hex(named(wanted))),
            ] {
                if is != wanted {
                    return Err(Finding(format!(
                        "{file} has the {what} {is}, expected {wanted}"
                    )));
                }
            }
            if !thread.is_none_or(|thread| facts.stacks.contains(&thread)) {
                let thread = number(thread);
                return Err(Finding(format!(
                    "{file} does not have the stack of the thread {thread}"
                )));
            }
        }
        seen.push(match end.leaves {
            Leaves::Dumps { .. } | Leaves::HangDump => format!("{count} dumps of {instance}"),
            _ => format!("no dump of {instance}"),
        });
    }
    if let Some(file) = foreign.iter().chain(&evidence.other_files).next() {
        return Err(Finding(format!("{file} belongs to no crash of this start")));
    }
    Ok(seen.join(", "))
}

/// What a record and `proc.ended` both say of the process and its end.
const SAID_TWICE: [&str; 7] = [
    "role",
    "instance",
    "pid",
    "processStartTime",
    "exitCode",
    "exitCodeName",
    "endClass",
];

fn records(expected: &Expected, evidence: &Evidence) -> Outcome {
    let mut all = Vec::new();
    for record in &evidence.records {
        match &record.fields {
            Ok(fields) => all.push((&record.file, fields)),
            Err(error) => return Err(Finding(format!("{} cannot be read: {error}", record.file))),
        }
    }
    let mut of_children = 0;
    let mut seen = Vec::new();
    for (instance, end) in &expected.ends {
        let Some(child) = evidence.child(instance) else {
            return Err(Missing(format!("{instance} did not start")));
        };
        let Exit::Ended(ended) = &child.exit else {
            return Err(Missing(format!("nothing says how {instance} ended")));
        };
        let own: Vec<_> = all
            .iter()
            .filter(|(file, _)| is_of(file, instance, child.pid))
            .collect();
        of_children += own.len();
        for (file, fields) in &own {
            for field in SAID_TWICE {
                if fields[field] != ended[field] {
                    let (record, line) = (&fields[field], &ended[field]);
                    return Err(Finding(format!(
                        "{field} is {record} in {file} and {line} in proc.ended"
                    )));
                }
            }
        }
        let path = child.text("dumpPath");
        let path = path.and_then(|path| path.rsplit(['/', '\\']).next());
        let (reason, wanted) = match end.leaves {
            Leaves::Dumps {
                trigger,
                code: wanted,
                ..
            } => {
                check_dump_records(evidence, child, &own, path, trigger, Some(wanted))?;
                (None, own.len())
            }
            Leaves::HangDump => {
                check_dump_records(evidence, child, &own, path, HANG_TRIGGER, None)?;
                (None, own.len())
            }
            Leaves::Reason(reason) => (Some(reason), 1),
            Leaves::Nothing => (None, 0),
        };
        if own.len() != wanted {
            return Err(Finding(format!(
                "{instance} has {} records, expected {wanted}",
                own.len()
            )));
        }
        let named: Vec<_> = own
            .iter()
            .map(|(_, fields)| fields["noDumpReason"].as_str())
            .collect();
        let line = child.text("noDumpReason");
        if line != reason || named.iter().any(|named| *named != reason) {
            return Err(Finding(format!(
                "the reason for no dump is {named:?} in the records and {line:?} in proc.ended, expected {reason:?}"
            )));
        }
        if let (Some(path), Leaves::Reason(_) | Leaves::Nothing) = (path, end.leaves) {
            return Err(Finding(format!(
                "proc.ended of {instance} names the dump {path}"
            )));
        }
        seen.push(match reason {
            Some(reason) => format!("{} record of {instance} with {reason}", own.len()),
            None => format!("{} records of {instance}", own.len()),
        });
    }
    if of_children != all.len() {
        return Err(Finding(format!(
            "{} records belong to no child",
            all.len() - of_children
        )));
    }
    Ok(seen.join(", "))
}
/// Each dump has one record that describes it, and `proc.ended` names the last dump. `exception` is the code with which the
/// process asked for its dumps; one that the guardian wrote from outside has none, and `proc.ended` names none of those.
fn check_dump_records(
    evidence: &Evidence,
    child: &Process,
    records: &[&(&String, &Value)],
    path: Option<&str>,
    trigger: &str,
    exception: Option<u32>,
) -> Result<(), Problem> {
    let mut last = None;
    let mut count = 0;
    for dump in &evidence.dumps {
        let file = name(dump);
        if !is_of(&file, &child.instance, child.pid) {
            continue;
        }
        count += 1;
        let record: Vec<_> = records
            .iter()
            .filter(|(_, fields)| fields["dumpFile"] == file)
            .collect();
        let [(_, fields)] = record[..] else {
            return Err(Finding(format!("{file} has {} records", record.len())));
        };
        // Whether a code that the dump itself names is the right one is for the check of the dump to say.
        let named = match &dump.content {
            Content::Complete(facts) => facts.code,
            _ => None,
        };
        let asked = exception.map_or(Value::Null, |wanted| json!(code(named.unwrap_or(wanted))));
        for (field, wanted) in [
            ("dumpBytes", json!(dump.bytes)),
            ("trigger", json!(trigger)),
            ("exceptionCode", asked),
        ] {
            if fields[field] != wanted {
                let is = &fields[field];
                return Err(Finding(format!(
                    "{field} is {is} in the record of {file}, expected {wanted}"
                )));
            }
        }
        last = last.max(Some(file));
    }
    if records.len() != count {
        return Err(Finding(format!(
            "{} records for {count} dumps",
            records.len()
        )));
    }
    let last = exception.and(last);
    if path != last.as_deref() {
        return Err(Finding(format!(
            "proc.ended names the dump {path:?}, expected {last:?}"
        )));
    }
    Ok(())
}

/// Whether a process with these fields of `crash.capture` crashes without an error report or a dialog of Windows.
pub fn forbids_reports(capture: &Value) -> bool {
    capture["errorMode"]
        .as_str()
        .and_then(|mode| u64::from_str_radix(mode.strip_prefix("0x")?, 16).ok())
        .is_some_and(|mode| mode & ERROR_MODE == ERROR_MODE)
}

/// Each process of a log writes one line; a log that is named twice has two processes.
fn captures(expected: &Expected, evidence: &Evidence) -> Outcome {
    for (log, leaves) in &expected.captures {
        let lines: Vec<_> = evidence
            .captures
            .iter()
            .filter(|(name, _)| name == log)
            .collect();
        let wanted = expected.captures.iter().filter(|(name, _)| name == log);
        let wanted = wanted.count();
        if lines.len() != wanted {
            return Err(Finding(format!(
                "the log {log} has {} lines crash.capture, expected {wanted}",
                lines.len()
            )));
        }
        for (_, fields) in lines {
            if !forbids_reports(fields) {
                return Err(Finding(format!(
                    "{log} runs with the error mode {}",
                    fields["errorMode"]
                )));
            }
            if fields["leavesDumps"] != *leaves {
                return Err(Finding(format!(
                    "{log} says {} to whether a crash leaves a dump, expected {leaves}",
                    fields["leavesDumps"]
                )));
            }
        }
    }
    let logs: Vec<_> = expected.captures.iter().map(|(log, _)| *log).collect();
    Ok(format!(
        "one crash.capture for each process in the logs {}",
        logs.join(", ")
    ))
}

/// What the guardian said about the instance of the cell and what core heard, in their order, and the loads of the project.
fn told(news: &News, evidence: &Evidence) -> Outcome {
    let about = news.about;
    let of = |log: &str| -> Vec<&str> {
        let told = evidence.told.iter();
        let told = told.filter(|told| told.log == log && told.about == about);
        told.map(|told| told.event.as_str()).collect()
    };
    let said = of(GUARDIAN);
    if said != news.guardian {
        return Err(Finding(format!(
            "the guardian says {said:?} about {about}, expected {:?}",
            news.guardian
        )));
    }
    let mut seen = format!("the guardian says {} about {about}", said.join(", "));
    if let Some(wanted) = &news.core {
        let heard = of(CORE);
        if heard != *wanted {
            return Err(Finding(format!(
                "core heard {heard:?} about {about}, expected {wanted:?}"
            )));
        }
        let told = evidence.told.iter();
        let told = told.filter(|told| told.log == CORE && told.about == about);
        let codes: Vec<_> = told.filter_map(|told| told.code.as_deref()).collect();
        if codes != Vec::from_iter(news.off) {
            return Err(Finding(format!(
                "core heard the codes {codes:?} about {about}, expected {:?}",
                news.off
            )));
        }
        let mut heard = if heard.is_empty() {
            "nothing".into()
        } else {
            heard.join(", ")
        };
        if let Some(code) = news.off {
            heard.push_str(&format!(" with {code}"));
        }
        seen.push_str(&format!("; core heard {heard}"));
    }
    let loads = evidence.loads.len();
    if loads != news.loads {
        return Err(Finding(format!(
            "{loads} processes of audio loaded the project of the cell, expected {}",
            news.loads
        )));
    }
    if loads > 0 {
        seen.push_str(&format!("; {loads} processes of audio loaded the project"));
    }
    Ok(seen)
}

fn left(event: &str, evidence: &Evidence) -> Outcome {
    let Some(left) = &evidence.left else {
        return Err(Missing("nobody looked at what the first start left".into()));
    };
    let stems = |files: &[String], suffix: &str| -> BTreeSet<String> {
        files
            .iter()
            .filter_map(|file| file.strip_suffix(suffix).map(Into::into))
            .collect()
    };
    let whole = stems(&left.before, ".dmp");
    let parts = stems(&left.before, ".dmp.part");
    if whole.is_empty() {
        return Err(Missing(
            "the guardian ended before it had written a dump".into(),
        ));
    }
    if let Some(part) = left.after.iter().find(|file| file.ends_with(".part")) {
        return Err(Finding(format!("{part} is still there")));
    }
    let now = stems(&left.after, ".dmp");
    let recorded = stems(&left.after, ".json");
    if let Some(lost) = whole.difference(&now).next() {
        return Err(Finding(format!("the dump {lost} is gone")));
    }
    if let Some(bare) = now.difference(&recorded).next() {
        return Err(Finding(format!("the dump {bare} has no record")));
    }
    let said: BTreeSet<String> = left
        .said
        .iter()
        .filter(|(name, _)| name == event)
        .filter_map(|(_, fields)| {
            fields["file"]
                .as_str()?
                .strip_suffix(".dmp")
                .map(Into::into)
        })
        .collect();
    // A dump that already had its record is an old one, which is not told again.
    let told: BTreeSet<String> = now
        .difference(&stems(&left.before, ".json"))
        .cloned()
        .collect();
    if said != told {
        return Err(Finding(format!(
            "{event} names {} dumps, and {} got their record in this start",
            said.len(),
            told.len()
        )));
    }
    let removed = parts.difference(&now).count();
    let trimmed = left
        .said
        .iter()
        .find(|(name, _)| name == "crash.folderTrimmed");
    let counted = trimmed.map_or(json!(0), |(_, fields)| fields["files"].clone());
    let failed = trimmed.map_or(json!(0), |(_, fields)| fields["failed"].clone());
    if counted != removed || failed != 0 {
        return Err(Finding(format!(
            "{removed} unfinished dumps are gone, and crash.folderTrimmed says {counted} removed and {failed} failed"
        )));
    }
    Ok(format!(
        "{} whole and {} unfinished dumps were left; {} finished, {removed} removed",
        whole.len(),
        parts.len(),
        said.len()
    ))
}
