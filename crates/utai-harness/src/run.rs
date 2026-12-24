// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    Deadline, Result,
    end::ManagedProcess,
    logs::{self, Completion, Line},
    plan::{self, Program},
    process::{self, PreparedStart, Process},
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use utai_ipc::RunId;
use utai_protocol::constants::CRASH_SOCKET_MAX_BYTES;

const MARKER: &str = "harness.marker";
/// Names the parent of the run folders that tests create, see `tests_parent`.
pub const RUNS_VARIABLE: &str = "UTAI_HARNESS_RUNS";
/// The most bytes that the parent of a run folder may have in UTF-8. The contract keeps the path of the crash socket
/// within CRASH_SOCKET_MAX_BYTES, and its place is `data\temp` in the app root, which here is the run folder.
pub const RUN_PARENT_MAX_BYTES: usize = 70;
const _: () = assert!(
    RUN_PARENT_MAX_BYTES + r"\h.01234567".len() + r"\data\temp\c-01234567.sock".len()
        == CRASH_SOCKET_MAX_BYTES as usize
);
/// How long the files of the last run may still be held, and more than the header of a journal has.
const RECOVERY_LIMIT: Duration = Duration::from_secs(5);
const HEADER_LIMIT: u64 = 1 << 20;

/// The parent of the run folders of tests: the folder that UTAI_HARNESS_RUNS names, otherwise `target`, the
/// CARGO_TARGET_TMPDIR of the test. A target folder can be too deep, and a test program takes no argument of ours.
pub fn tests_parent(target: &str) -> PathBuf {
    named_or(std::env::var_os(RUNS_VARIABLE), target)
}
fn named_or(named: Option<OsString>, target: &str) -> PathBuf {
    named
        .filter(|name| !name.is_empty())
        .map_or_else(|| target.into(), PathBuf::from)
}
/// Refuses a canonical parent that leaves no room for the crash socket. The extended prefix of a drive path does not
/// count, because the same path works without it; a network path has no shorter form of that kind.
pub fn check_parent(parent: &Path, wait: &Deadline) -> Result<()> {
    let bytes = parent.as_os_str().as_encoded_bytes();
    let bytes = bytes
        .strip_prefix(br"\\?\")
        .filter(|rest| rest.get(1) == Some(&b':'))
        .unwrap_or(bytes)
        .len();
    if bytes > RUN_PARENT_MAX_BYTES {
        return Err(wait.fail(format!(
            "the parent of the run folders has {bytes} bytes and may have {RUN_PARENT_MAX_BYTES}, so that the crash \
             socket of a run stays within {CRASH_SOCKET_MAX_BYTES} bytes; name a shorter one, for tests in {RUNS_VARIABLE}"
        )));
    }
    Ok(())
}

#[derive(Debug)]
pub struct RunFolder {
    pub root: PathBuf,
    pub media: PathBuf,
    pub run: RunId,
    pub plan: PathBuf,
    owned: bool,
}
fn exclusive(path: &Path, wait: &Deadline) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| wait.os("CreateFileW exclusive run file", e))
}
impl RunFolder {
    /// Creates the new run folder `h.<run8>` in an existing parent of at most RUN_PARENT_MAX_BYTES; its marker holds
    /// the whole run id. Two runs with the same first eight digits cannot share a folder: the second one fails.
    pub fn create(parent: &Path, wait: &Deadline) -> Result<Self> {
        let parent = fs::canonicalize(parent).map_err(|e| wait.os("canonicalize run parent", e))?;
        check_parent(&parent, wait)?;
        let run = RunId::generate().map_err(|e| wait.os("BCryptGenRandom run id", e))?;
        Self::create_at(&parent.join(format!("h.{}", logs::run8(&run))), run, wait)
    }
    /// Takes the caller's name for the folder and does not check its length; `assembled` does not either.
    pub fn create_at(root: &Path, run: RunId, wait: &Deadline) -> Result<Self> {
        // Exclusive creation refuses even an empty existing folder and never takes ownership of it.
        fs::create_dir(root)
            .map_err(|e| wait.os("CreateDirectoryW run folder (must not exist)", e))?;
        let root = fs::canonicalize(root).map_err(|e| wait.os("canonicalize run folder", e))?;
        exclusive(&root.join(MARKER), wait)?
            .write_all(format!("utai-harness\n{run}\n").as_bytes())
            .map_err(|e| wait.os("write run marker", e))?;
        Self::with_root(root, run, true, wait)
    }
    pub fn assembled(root: &Path, wait: &Deadline) -> Result<Self> {
        let run = RunId::generate().map_err(|e| wait.os("BCryptGenRandom run id", e))?;
        Self::assembled_at(root, run, wait)
    }
    /// Removes what a test left in `data\recovery` first, and refuses a root whose journal no test made.
    pub fn assembled_at(root: &Path, run: RunId, wait: &Deadline) -> Result<Self> {
        let root = fs::canonicalize(root).map_err(|e| wait.os("canonicalize assembled root", e))?;
        remove_test_journal(&root.join(r"data\recovery"), wait)?;
        Self::with_root(root, run, false, wait)
    }
    fn with_root(root: PathBuf, run: RunId, owned: bool, wait: &Deadline) -> Result<Self> {
        let media = root.join(format!("media.{}", logs::run8(&run)));
        fs::create_dir(&media)
            .map_err(|e| wait.os("CreateDirectoryW exclusive media folder", e))?;
        let plan = root.join(format!("harness.{run}.plan.json"));
        Ok(Self {
            root,
            media,
            run,
            plan,
            owned,
        })
    }
    pub fn remove_passed(self, wait: &Deadline) -> Result<()> {
        if !self.owned {
            return Ok(());
        }
        let marker = fs::read(self.root.join(MARKER)).map_err(|e| wait.os("read run marker", e))?;
        if marker != format!("utai-harness\n{}\n", self.run).as_bytes() {
            return Err(wait.fail("run marker differs; refusing cleanup"));
        }
        remove_folder(&self.root, "RemoveDirectoryW passed run", wait)
    }
}
fn remove_folder(folder: &Path, call: &str, wait: &Deadline) -> Result<()> {
    loop {
        match fs::remove_dir_all(folder) {
            Ok(()) => return Ok(()),
            Err(error) => {
                if wait.check().is_err() {
                    return Err(wait.os(call, error));
                }
                wait.pause()?;
            }
        }
    }
}
/// A run has to begin without the document of the one before it. But a user can have worked in this root too, so
/// everything stays, and the run does not begin, unless a test made each journal there.
fn remove_test_journal(folder: &Path, wait: &Deadline) -> Result<()> {
    let wait = &wait.capped(
        &wait.step,
        "the recovery folder of the last run",
        RECOVERY_LIMIT,
    );
    // A core holds the lock as long as it runs. The one of the last run may still be ending.
    while let Err(error) = OpenOptions::new().write(true).open(folder.join("lock"))
        && error.kind() != ErrorKind::NotFound
    {
        if wait.check().is_err() {
            let call =
                r"data\recovery\lock in the app root is held, so UtaiEditor may still be running";
            return Err(wait.os(call, error));
        }
        let _ = wait.pause();
    }
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(wait.os("FindFirstFileW recovery folder", error)),
    };
    for entry in entries {
        let entry = entry.map_err(|e| wait.os("FindNextFileW recovery folder", e))?;
        let name = entry.file_name();
        if name == "exports" && entry.path().is_dir() {
            only_records(&entry.path(), wait)?;
            continue;
        }
        // The lock is empty, the mark only counts openings, and an unfinished new journal has nothing that the old one
        // does not have.
        if name != "lock"
            && name != "replay.mark"
            && !name.as_encoded_bytes().ends_with(b".utai-partial")
            && !made_by_test(&entry.path(), wait)?
        {
            let name = name.to_string_lossy();
            return Err(wait.fail(format!(
                r"data\recovery\{name} in the app root is not the journal of a test and may be the work of a user; move data\recovery away first"
            )));
        }
    }
    remove_folder(folder, "RemoveDirectoryW recovery folder", wait)
}
/// The records of exports say how far these were and have nothing of a document. No user has a file among them.
fn only_records(folder: &Path, wait: &Deadline) -> Result<()> {
    let entries = fs::read_dir(folder);
    for entry in entries.map_err(|e| wait.os("FindFirstFileW records of exports", e))? {
        let entry = entry.map_err(|e| wait.os("FindNextFileW records of exports", e))?;
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        if !bytes.ends_with(b".json") && !bytes.ends_with(b".json.utai-partial") {
            let name = name.to_string_lossy();
            return Err(wait.fail(format!(
                r"data\recovery\exports\{name} in the app root is no record of an export; move data\recovery away first"
            )));
        }
    }
    Ok(())
}
/// Whether the header says that `doc.newTestProject` made the document. A release does not have that method, so it never
/// writes this header (docs/dev/core.md, "The command journal").
fn made_by_test(journal: &Path, wait: &Deadline) -> Result<bool> {
    let read = |file: File| {
        let mut line = Vec::new();
        BufReader::new(file.take(HEADER_LIMIT)).read_until(b'\n', &mut line)?;
        Ok(line)
    };
    let line = File::open(journal).and_then(read);
    let line = line.map_err(|e| wait.os("ReadFile journal of the last run", e))?;
    // The text of the checksum and a space come first.
    let header: Option<Value> = line
        .get(9..)
        .and_then(|json| serde_json::from_slice(json).ok());
    Ok(header.is_some_and(|header| header["utaiJournal"].is_u64() && header["test"] == true))
}

pub struct PreparedRun {
    pub folder: RunFolder,
    pub programs: Vec<Program>,
    pub start: PreparedStart,
    pub diagnostics: bool,
    pub overall: Deadline,
}
impl PreparedRun {
    pub fn new(
        folder: RunFolder,
        guardian: &Path,
        programs: Vec<Program>,
        diagnostics: bool,
        overall: Deadline,
    ) -> Result<Self> {
        overall.check()?;
        let bytes = serde_json::to_vec(&plan::plan(&programs, &overall)?)
            .map_err(|_| overall.fail("cannot encode launch plan"))?;
        exclusive(&folder.plan, &overall)?
            .write_all(&bytes)
            .map_err(|e| overall.os("write launch plan", e))?;
        let program =
            std::path::absolute(guardian).map_err(|e| overall.os("resolve guardian program", e))?;
        let args: Vec<OsString> = vec![
            "--plan".into(),
            folder.plan.as_os_str().into(),
            "--app-root".into(),
            folder.root.as_os_str().into(),
            "--run-id".into(),
            folder.run.as_str().into(),
        ];
        let start = PreparedStart {
            command_line: process::command_line(program.as_os_str(), &args),
            program,
            args,
            environment: process::filtered_environment(std::env::vars_os(), diagnostics),
            current_dir: folder.root.clone(),
            stdout: exclusive(
                &folder
                    .root
                    .join(format!("guardian.{}.stdout.log", logs::run8(&folder.run))),
                &overall,
            )?,
            stderr: exclusive(
                &folder
                    .root
                    .join(format!("guardian.{}.stderr.log", logs::run8(&folder.run))),
                &overall,
            )?,
        };
        Ok(Self {
            folder,
            programs,
            start,
            diagnostics,
            overall,
        })
    }
    pub fn start(self) -> Result<App> {
        let wait = self.overall.clone();
        self.start_with(|start| start.spawn(&wait))
    }
    /// An alternate desktop launcher supplies only the exact owned process handle and pid.
    pub fn start_with(
        self,
        launcher: impl FnOnce(PreparedStart) -> Result<Process>,
    ) -> Result<App> {
        let app = self.launch_with(launcher)?;
        let wait = app.overall.capped(
            "start",
            "guardian.started and planned children ready",
            app.overall.remaining(),
        );
        app.wait_started(&wait)?;
        Ok(app)
    }
    /// Retain the launched guardian before readiness so callers can judge and clean a failed start.
    pub fn launch_with(
        self,
        launcher: impl FnOnce(PreparedStart) -> Result<Process>,
    ) -> Result<App> {
        let process = launcher(self.start)?;
        let guardian = ManagedProcess::watch(process, &self.overall)?;
        Ok(App {
            folder: self.folder,
            programs: self.programs,
            guardian,
            overall: self.overall,
            diagnostics: self.diagnostics,
            external: BTreeSet::new(),
        })
    }
}

pub struct App {
    pub folder: RunFolder,
    pub programs: Vec<Program>,
    pub guardian: ManagedProcess,
    pub overall: Deadline,
    diagnostics: bool,
    external: BTreeSet<String>,
}
impl App {
    pub fn final_completion(&self, name: &str) -> Completion {
        if self.external.contains(name) {
            Completion::EndedExternally
        } else {
            Completion::Finished
        }
    }
    pub fn logs(&self, name: &str, wait: &Deadline) -> Result<Vec<Line>> {
        let completion = if self.external.contains(name) {
            Completion::EndedExternally
        } else {
            Completion::Live
        };
        logs::read(
            &self.folder.root.join("logs"),
            name,
            &self.folder.run,
            completion,
            wait,
        )
    }
    /// Wait for the same readiness rules used by start_with without relinquishing ownership.
    pub fn wait_started(&self, wait: &Deadline) -> Result<()> {
        loop {
            self.guardian.check()?;
            let guardian = self.logs("guardian", wait)?;
            let mut children = BTreeMap::new();
            for program in &self.programs {
                children.insert(
                    program.instance.clone(),
                    self.logs(&program.log_name, wait)?,
                );
            }
            if startup_status(&self.programs, &guardian, &children, self.diagnostics, wait)? {
                wait.check()?;
                return Ok(());
            }
            if let Some(code) = self.guardian.process().exit_code(wait)? {
                // Exit may race the snapshot; read final events before reporting only the exit.
                let guardian = self.logs("guardian", wait)?;
                startup_status(&self.programs, &guardian, &children, self.diagnostics, wait)?;
                return Err(wait.fail(format!("guardian ended before readiness; exitCode {code}")));
            }
            if let Err(mut error) = wait.pause() {
                let mut missing = Vec::new();
                if !guardian
                    .iter()
                    .any(|l| l.value["evt"] == "guardian.started")
                {
                    missing.push("guardian.started".to_string());
                }
                for program in &self.programs {
                    if !guardian.iter().any(|l| {
                        l.value["evt"] == "proc.ready"
                            && l.value["f"]["instance"] == program.instance
                    }) {
                        missing.push(format!("proc.ready ({})", program.instance));
                    }
                    if let Some(event) = &program.ready_event
                        && !children
                            .get(&program.instance)
                            .is_some_and(|lines| lines.iter().any(|l| l.value["evt"] == *event))
                    {
                        missing.push(format!("{}: {event}", program.log_name));
                    }
                    if self.diagnostics && matches!(program.role.as_str(), "core" | "audio") {
                        let event = format!("{}.started", program.role);
                        if !children
                            .get(&program.instance)
                            .is_some_and(|lines| lines.iter().any(|l| l.value["evt"] == event))
                        {
                            missing.push(format!("{}: {event} with diag", program.log_name));
                        }
                    }
                }
                error.waiting_for = missing.join(", ").into();
                return Err(error);
            }
        }
    }
    pub fn wait_event(
        &self,
        log_name: &str,
        event: &str,
        predicate: impl Fn(&Value) -> bool,
        wait: &Deadline,
    ) -> Result<Line> {
        let wait = wait.capped(
            &wait.step,
            &format!("{log_name}: {event}"),
            wait.remaining(),
        );
        let find = |wait: &Deadline| -> Result<Option<Line>> {
            Ok(self
                .logs(log_name, wait)?
                .into_iter()
                .find(|line| line.value["evt"] == event && predicate(&line.value)))
        };
        loop {
            self.guardian.check()?;
            wait.check()?;
            if let Some(line) = find(&wait)? {
                return Ok(line);
            }
            // The line can be written just before the end that is seen next: read once more.
            if let Some(code) = self.guardian.process().exit_code(&wait)? {
                return match find(&wait)? {
                    Some(line) => Ok(line),
                    None => Err(wait.fail(format!("guardian ended; exitCode {code}"))),
                };
            }
            if let Some(program) = self
                .programs
                .iter()
                .find(|program| program.log_name == log_name)
            {
                let guardian = self.logs("guardian", &wait)?;
                if let Some(ended) = guardian.iter().find(|line| {
                    line.value["evt"] == "proc.ended"
                        && line.value["f"]["instance"] == program.instance
                }) {
                    return match find(&wait)? {
                        Some(line) => Ok(line),
                        None => Err(event_error(&ended.value, &wait, false)),
                    };
                }
            }
            wait.pause()?;
        }
    }
    pub fn mark_external(&mut self, instance: &str) {
        if let Some(program) = self.programs.iter().find(|p| p.instance == instance) {
            self.external.insert(program.log_name.clone());
        }
    }
    pub fn end(&mut self, wait: &Deadline) -> Result<u32> {
        self.external.insert("guardian".into());
        self.external
            .extend(self.programs.iter().map(|p| p.log_name.clone()));
        self.guardian.end(wait)
    }
    /// Read every process log for this run only after the guardian and its direct children ended.
    pub fn all_logs(&self, wait: &Deadline) -> Result<Vec<Line>> {
        if self.guardian.process().exit_code(wait)?.is_none() {
            return Err(wait.fail("guardian still running; logs are not final"));
        }
        let folder = self.folder.root.join("logs");
        let entries = fs::read_dir(&folder).map_err(|e| wait.os("read_dir final logs", e))?;
        let suffix = format!(".{}.", logs::run8(&self.folder.run));
        let mut names = BTreeSet::new();
        for entry in entries {
            let entry = entry.map_err(|e| wait.os("read_dir final log entry", e))?;
            let name = entry.file_name();
            if let Some(name) = name.to_str()
                && let Some((prefix, tail)) = name.rsplit_once(&suffix)
                && tail
                    .strip_suffix(".jsonl")
                    .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            {
                names.insert(prefix.to_string());
            }
        }
        let mut lines = vec![];
        for name in names {
            let completion = if self.external.contains(&name) {
                Completion::EndedExternally
            } else {
                Completion::Finished
            };
            lines.extend(logs::read(
                &folder,
                &name,
                &self.folder.run,
                completion,
                wait,
            )?);
        }
        Ok(lines)
    }
}

fn event_error(value: &Value, wait: &Deadline, early_child: bool) -> crate::Error {
    let event = value["evt"].as_str().unwrap_or("invalid event");
    let code = value["code"].as_str().unwrap_or("not reported");
    let exit = value["f"]
        .get("exitCode")
        .map(Value::to_string)
        .unwrap_or_else(|| "not reported".into());
    let mut error = wait.fail(format!("{event}: code {code}, exitCode {exit}"));
    if let Some(instance) = value["f"]["instance"].as_str() {
        error.detail.push_str(&format!("; instance {instance}"));
    }
    error.code = value["code"].as_str().map(str::to_string);
    if let (Some(call), Some(number)) =
        (value["f"]["call"].as_str(), value["f"]["os_error"].as_u64())
    {
        error.detail.push_str(&format!("; {call}: Win32 {number}"));
    }
    if let Ok(nested) =
        serde_json::from_value::<utai_protocol::types::ErrorObject>(value["f"]["error"].clone())
    {
        let coded = wait.coded(&nested);
        error.detail.push_str(&format!("; {}", coded.detail));
        if error.code.is_none() {
            error.code = coded.code;
        }
    }
    if early_child {
        let file = value["f"]["stdioLogPath"]
            .as_str()
            .and_then(|s| s.rsplit(['/', '\\']).next())
            .unwrap_or("not reported");
        error.detail.push_str(&format!("; stdioLogPath {file}; a plain build of the child program is a likely cause; build it with --features diag"));
    }
    error
}
/// Pure evaluation makes delayed child readiness and early exit independently testable.
pub fn startup_status(
    programs: &[Program],
    guardian: &[Line],
    children: &BTreeMap<String, Vec<Line>>,
    diagnostics: bool,
    wait: &Deadline,
) -> Result<bool> {
    let mut started = false;
    let mut ready = BTreeSet::new();
    for line in guardian {
        let v = &line.value;
        match v["evt"].as_str() {
            Some("guardian.started") => {
                started = true;
                if diagnostics && v["f"]["diagnostics"] != true {
                    return Err(wait.fail("guardian.started diagnostics is false or missing; run cargo build --locked --offline -p utai-guardian --features diag"));
                }
            }
            Some("guardian.failed") => return Err(event_error(v, wait, false)),
            Some("proc.startFailed" | "proc.readyTimeout")
                if programs.iter().any(|p| v["f"]["instance"] == p.instance) =>
            {
                return Err(event_error(v, wait, false));
            }
            Some("proc.ready") => {
                if let Some(instance) = v["f"]["instance"].as_str() {
                    ready.insert(instance.to_string());
                }
            }
            Some("proc.ended") => {
                if let Some(program) = programs.iter().find(|p| v["f"]["instance"] == p.instance) {
                    let own_ready = program.ready_event.as_ref().is_none_or(|event| {
                        children
                            .get(&program.instance)
                            .is_some_and(|lines| lines.iter().any(|l| l.value["evt"] == *event))
                    });
                    let own_start = !diagnostics
                        || !matches!(program.role.as_str(), "core" | "audio")
                        || children.get(&program.instance).is_some_and(|lines| {
                            lines
                                .iter()
                                .any(|l| l.value["evt"] == format!("{}.started", program.role))
                        });
                    if !ready.contains(&program.instance) || !own_ready || !own_start {
                        return Err(event_error(v, wait, true));
                    }
                }
            }
            _ => {}
        }
    }
    for program in programs {
        let lines = children
            .get(&program.instance)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if diagnostics && matches!(program.role.as_str(), "core" | "audio") {
            let event = format!("{}.started", program.role);
            let Some(line) = lines.iter().find(|line| line.value["evt"] == event) else {
                return Ok(false);
            };
            if line.value["f"]["diag"] != true {
                let package = if program.role == "audio" {
                    "utai-audio-engine"
                } else {
                    "utai-core"
                };
                return Err(wait.fail(format!("{event} diag is false or missing; run cargo build --locked --offline -p {package} --features diag")));
            }
        }
        if !ready.contains(&program.instance) {
            return Ok(false);
        }
        if let Some(event) = &program.ready_event
            && !lines.iter().any(|line| line.value["evt"] == *event)
        {
            return Ok(false);
        }
    }
    Ok(started)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;
    fn line(value: Value) -> Line {
        Line {
            file: "made-up.jsonl".into(),
            number: 1,
            value,
        }
    }
    fn wait() -> Deadline {
        Deadline::after("start", "window.shown", Duration::from_secs(1))
    }
    #[test]
    fn the_parent_of_a_run_folder_may_have_seventy_bytes() {
        let drive = format!("{}{}", 'C', ':');
        let filled =
            |start: &str, bytes: usize| format!(r"{start}\{}", "x".repeat(bytes - start.len() - 1));
        for (parent, bytes) in [
            (filled(&drive, 70), None),
            (filled(&drive, 71), Some(71)),
            // Windows' canonical form of a drive path has four more bytes, which do not count.
            (filled(&format!(r"\\?\{drive}"), 74), None),
            (filled(&format!(r"\\?\{drive}"), 75), Some(71)),
            (filled(r"\\?\UNC\server", 70), None),
            (filled(r"\\?\UNC\server", 71), Some(71)),
            // Bytes count, not characters: these two have 25 and 26 characters.
            (format!(r"{drive}\{}", "\u{30a6}".repeat(22)), None),
            (format!(r"{drive}\{}", "\u{30a6}".repeat(23)), Some(72)),
        ] {
            let result = check_parent(Path::new(&parent), &wait());
            match bytes {
                None => assert!(result.is_ok(), "{result:?}"),
                Some(bytes) => {
                    let detail = result.unwrap_err().detail;
                    assert!(detail.contains(&format!("has {bytes} bytes")), "{detail}");
                    assert!(detail.contains("may have 70"), "{detail}");
                }
            }
        }
    }
    #[test]
    fn a_named_parent_goes_before_the_target_folder() {
        for (named, expected) in [
            (None, "target"),
            (Some(""), "target"),
            (Some("short"), "short"),
        ] {
            assert_eq!(
                named_or(named.map(OsString::from), "target"),
                Path::new(expected)
            );
        }
    }
    #[test]
    fn start_waits_for_childs_own_ready_event() {
        let mut shell = Program::new("shell.exe", "shell", "shell");
        shell.connects = false;
        shell.ready_event = Some("window.shown".into());
        let guardian = [
            line(json!({"evt":"guardian.started"})),
            line(json!({"evt":"proc.ready","f":{"instance":"shell"}})),
        ];
        assert!(
            !startup_status(
                &[shell.clone()],
                &guardian,
                &BTreeMap::new(),
                false,
                &wait()
            )
            .unwrap()
        );
        let logs = BTreeMap::from([("shell".into(), vec![line(json!({"evt":"window.shown"}))])]);
        assert!(startup_status(&[shell], &guardian, &logs, false, &wait()).unwrap());
    }
    #[test]
    fn child_ending_before_own_ready_event_is_an_early_error() {
        let mut shell = Program::new("shell.exe", "shell", "shell");
        shell.ready_event = Some("window.shown".into());
        let guardian = [
            line(json!({"evt":"guardian.started"})),
            line(json!({"evt":"proc.ready","f":{"instance":"shell"}})),
            line(
                json!({"evt":"proc.ended","f":{"instance":"shell","exitCode":"0x00000001","stdioLogPath":"logs/shell.stdio.0.log"}}),
            ),
        ];
        let error =
            startup_status(&[shell], &guardian, &BTreeMap::new(), false, &wait()).unwrap_err();
        assert!(error.detail.contains("proc.ended"));
        assert!(error.detail.contains("0x00000001"));
        assert!(error.detail.contains("stdioLogPath shell.stdio.0.log"));
        assert!(error.detail.contains("plain build"));
    }
    #[test]
    fn diagnostic_checks_name_each_build_command() {
        for (role, package) in [("core", "utai-core"), ("audio", "utai-audio-engine")] {
            let program = Program::new("program.exe", role, role);
            let guardian = [line(
                json!({"evt":"guardian.started","f":{"diagnostics":true}}),
            )];
            let children = BTreeMap::from([(
                role.into(),
                vec![line(
                    json!({"evt":format!("{role}.started"),"f":{"diag":false}}),
                )],
            )]);
            let error =
                startup_status(&[program], &guardian, &children, true, &wait()).unwrap_err();
            assert!(
                error
                    .detail
                    .contains(&format!("-p {package} --features diag"))
            );
        }
    }

    #[test]
    fn guardian_native_failure_keeps_the_call_and_number_without_os_text() {
        let guardian = [line(
            json!({"evt":"guardian.failed","code":"PROC_CALL_FAILED","f":{"error":{"code":"PROC_CALL_FAILED","params":{"call":"CreateProcessW","os_error":5},"englishDetail":"Text that must not be copied."}}}),
        )];
        let error = startup_status(&[], &guardian, &BTreeMap::new(), false, &wait()).unwrap_err();
        assert!(error.detail.contains("guardian.failed"));
        assert!(error.detail.contains("CreateProcessW: Win32 5"));
        assert!(!error.detail.contains("copied"));
    }

    #[test]
    fn diagnostic_child_exit_without_a_start_log_is_an_early_error() {
        let core = Program::new("utai-core.exe", "core", "core");
        let guardian = [
            line(json!({"evt":"guardian.started","f":{"diagnostics":true}})),
            line(json!({"evt":"proc.ready","f":{"instance":"core"}})),
            line(
                json!({"evt":"proc.ended","f":{"instance":"core","exitCode":"0x00000001","stdioLogPath":"logs/core.stdio.0.log"}}),
            ),
        ];
        let error =
            startup_status(&[core], &guardian, &BTreeMap::new(), true, &wait()).unwrap_err();
        assert!(error.detail.contains("proc.ended"));
    }
}
