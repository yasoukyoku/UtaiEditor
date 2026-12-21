// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    Options,
    crash::{Channel, Crashes, End, Ending, Requests, Say, Uptime, Who, clear_sockets},
    plan::{Entry, Plan, REMOVED_NAMES, REMOVED_PREFIXES, Stdout},
    runtime_access,
    server::Server,
};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use utai_crash::{AfterPanic, PanicEvent, SOCKET_VARIABLE, StartReport};
use utai_errors::ErrorCode;
use utai_log::{Level, Logger};
use utai_protocol::{constants::*, types::ErrorObject};
use utai_supervise::{
    Child, DRAIN_GRACE, Job, Process, Spawn, environment::Environment, exit_code_name,
    exit_code_text,
};

/// How often a waiter looks for a panic that its child outlived.
const PANICS_EVERY: Duration = Duration::from_secs(1);

pub fn error(code: ErrorCode, params: Value, detail: impl Into<String>) -> ErrorObject {
    let params = params
        .as_object()
        .expect("error fields")
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    ErrorObject {
        code: code.as_str().into(),
        params,
        english_detail: detail.into(),
    }
}
pub fn call_error(e: utai_supervise::Error) -> ErrorObject {
    error(
        ErrorCode::ProcCallFailed,
        json!({"call":e.call,"os_error":e.os_error}),
        e.to_string(),
    )
}
pub fn io_error(call: &'static str, e: io::Error) -> ErrorObject {
    call_error(utai_supervise::Error {
        call,
        os_error: e.raw_os_error().unwrap_or(0) as u32,
        cleanup: vec![],
    })
}
#[derive(Default)]
pub struct State {
    pub ready: bool,
    pub ended: bool,
    pub active_sessions: usize,
    pub done: bool,
}
pub struct Record {
    pub entry: Entry,
    pub process: Arc<Process>,
    pub state: Mutex<State>,
    pub changed: Condvar,
    /// The dump server of which the child was told when it started.
    server: Option<Arc<Uptime>>,
    /// What the child asked the dump server for.
    pub requests: Arc<Requests>,
}
impl Record {
    pub fn new(entry: Entry, process: Arc<Process>, server: Option<Arc<Uptime>>) -> Self {
        Self {
            entry,
            process,
            state: Mutex::default(),
            changed: Condvar::new(),
            server,
            requests: Arc::default(),
        }
    }
    pub fn fields(&self) -> Value {
        json!({"role":self.entry.role,"instance":self.entry.instance,"pid":self.process.pid(),"processStartTime":self.process.process_start_time()})
    }
    pub fn ready(&self, shared: &Shared) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.ready && !state.ended {
            shared.log(
                Level::Info,
                "proc.ready",
                "The child completed readiness.",
                self.fields(),
                None,
            );
            state.ready = true;
            self.changed.notify_all();
        }
    }
    fn session_done(&self, deadline: Instant) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while state.active_sessions > 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            state = self
                .changed
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state.done
    }
}
pub struct Shared {
    pub log: Logger,
    pub records: Mutex<Vec<Arc<Record>>>,
    pub failed: AtomicBool,
    log_failed: AtomicBool,
    pub diag: bool,
}
impl Shared {
    pub fn new(log: Logger, diag: bool) -> Self {
        Self {
            log,
            records: Mutex::default(),
            failed: AtomicBool::new(false),
            log_failed: AtomicBool::new(false),
            diag,
        }
    }
    pub fn log(&self, level: Level, evt: &str, msg: &str, fields: Value, code: Option<&str>) {
        if let Err(error) = self.log.log(
            level,
            evt,
            msg,
            fields.as_object().expect("log fields").clone(),
            code,
        ) && !self.log_failed.swap(true, Ordering::AcqRel)
        {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "The guardian log write failed (os error {}).",
                error.raw_os_error().unwrap_or(0)
            );
        }
    }
    pub fn failed_call(&self, e: ErrorObject) {
        self.log(
            Level::Error,
            "guardian.failed",
            "A guardian operation failed.",
            json!({"error":e}),
            Some(&e.code),
        );
    }
}
fn child_environment(
    options: &Options,
    entry: &Entry,
    exe_parent: &std::path::Path,
    diag: bool,
    crash_socket: Option<&str>,
) -> Environment {
    let data = options.app_root.join("data");
    let mut env = Environment {
        remove_names: REMOVED_NAMES.map(Into::into).into(),
        remove_prefixes: REMOVED_PREFIXES.map(Into::into).into(),
        ..Environment::default()
    };
    for (name, value) in [
        ("UTAI_RUN_ID", options.run.to_string()),
        ("UTAI_ROLE", entry.role.0.clone()),
        ("UTAI_INSTANCE", entry.instance.clone()),
        ("UTAI_PARENT_PID", std::process::id().to_string()),
    ] {
        env.set.push((name.into(), value.into()));
    }
    for (name, suffix) in [
        ("UTAI_PIPE_GUARDIAN", PIPE_GUARDIAN_SUFFIX),
        ("UTAI_PIPE_CORE", PIPE_CORE_SUFFIX),
        ("UTAI_PIPE_AUDIO", PIPE_AUDIO_SUFFIX),
    ] {
        env.set.push((
            name.into(),
            format!("{PIPE_PREFIX}{}-{suffix}", options.run).into(),
        ));
    }
    for (name, path) in [
        ("UTAI_APP_ROOT", options.app_root.clone()),
        ("UTAI_DATA_ROOT", data.clone()),
        ("UTAI_LOG_DIR", options.app_root.join("logs")),
        ("TEMP", data.join("temp")),
        ("TMP", data.join("temp")),
    ] {
        env.set.push((name.into(), path.into_os_string()));
    }
    if diag {
        env.set.push(("UTAI_DIAG".into(), "1".into()));
    }
    if let Some(path) = crash_socket {
        env.set.push((SOCKET_VARIABLE.into(), path.into()));
    }
    if entry.role.0 == "shell" {
        env.set.push((
            "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER".into(),
            exe_parent.join("webview2").into_os_string(),
        ));
    }
    env.set
        .extend(entry.env.iter().map(|(n, v)| (n.into(), v.into())));
    env
}
/// Windows lets the sandboxed processes of the web engine read its folder only with a grant (ADR-0015 item 10). Without one
/// the engine may still run, depending on its version and on Windows, so the shell is started in any case.
fn check_runtime_access(shared: &Shared, folder: &std::path::Path) {
    let begun = Instant::now();
    let access = runtime_access::ensure(folder);
    shared.log(
        Level::Info,
        "shell.runtimeAccess",
        "The access to the folder of the web engine was checked.",
        json!({"folder":folder,"entries":access.entries,"granted":access.granted,"failed":access.failures.len(),"elapsedMs":begun.elapsed().as_millis() as u64}),
        None,
    );
    if let Some(first) = access.failures.first() {
        let os_error = first.error.raw_os_error().unwrap_or(0);
        shared.failed_call(error(
            ErrorCode::ShellRuntimeAclFailed,
            json!({"path":first.path,"os_error":os_error}),
            format!("{} failed with OS error {os_error}.", first.call),
        ));
    }
}
/// Logs a panic of any thread before the usual report of it goes to stderr. What happens next does not change.
fn report_panics(shared: &Arc<Shared>) {
    let shared = shared.clone();
    utai_crash::report_panics(
        move |event| {
            // The guardian has no dump server, so its hook never asks for a dump and has nothing else to say.
            if let PanicEvent::Panicked { .. } = event {
                shared.log(
                    Level::Error,
                    "guardian.panic",
                    "A thread of the guardian panicked.",
                    event.fields(),
                    None,
                );
            }
        },
        AfterPanic::PreviousHook,
    );
}
fn log_capture(shared: &Shared, capture: &StartReport) {
    let level = if capture.complete() {
        Level::Info
    } else {
        Level::Warn
    };
    shared.log(
        level,
        "crash.capture",
        "The guardian prepared itself for a crash.",
        capture.fields(),
        None,
    );
}
pub fn run(options: Options, capture: &StartReport) -> Result<(), ()> {
    let logs = options.app_root.join("logs");
    let data = options.app_root.join("data");
    fs::create_dir_all(&logs).map_err(|_| ())?;
    fs::create_dir_all(data.join("temp")).map_err(|_| ())?;
    let log = Logger::new(&logs, "guardian", "guardian", options.run.as_str()).map_err(|_| ())?;
    let diag = cfg!(feature = "diag") && std::env::var_os("UTAI_DIAG").is_some_and(|v| v == "1");
    let shared = Arc::new(Shared::new(log, diag));
    report_panics(&shared);
    shared.log(Level::Info,"guardian.started","The guardian started.",json!({"runId":options.run.as_str(),"appRoot":options.app_root,"dataRoot":data,"planPath":options.plan,"diagnostics":shared.diag}),None);
    log_capture(&shared, capture);
    let plan = match fs::read(&options.plan) {
        Ok(bytes) => match Plan::parse(&bytes) {
            Ok(plan) => plan,
            Err(e) => {
                shared.failed_call(error(
                    ErrorCode::StorageCorrupt,
                    json!({"path":options.plan}),
                    e,
                ));
                return Err(());
            }
        },
        Err(e) => {
            shared.failed_call(error(
                ErrorCode::StorageCannotRead,
                json!({"path":options.plan,"os_error":e.raw_os_error().unwrap_or(0)}),
                "The launch plan could not be read.",
            ));
            return Err(());
        }
    };
    // Validate every resolved executable before starting any child.
    let mut resolved = Vec::new();
    for entry in plan.children {
        let exe = options.app_root.join(&entry.exe);
        if !exe.is_absolute() || exe.parent().is_none() {
            shared.failed_call(error(
                ErrorCode::StorageCorrupt,
                json!({"path":options.plan}),
                "A resolved executable must be absolute and have a parent folder.",
            ));
            return Err(());
        }
        resolved.push((entry, exe));
    }
    supervise(&options, &shared, resolved)?;
    // The child waiters and the threads of the pipe server have ended, so no line can follow this one.
    shared.log(
        Level::Info,
        "guardian.exiting",
        "Every planned child ended.",
        json!({}),
        None,
    );
    if shared.failed.load(Ordering::Acquire) {
        Err(())
    } else {
        Ok(())
    }
}
/// Starts the planned children and waits until each has ended. The pipe server and the job live only in here. When this
/// returns, every link is closed and counted, and the job is closed, which ends what the children left running.
fn supervise(
    options: &Options,
    shared: &Arc<Shared>,
    resolved: Vec<(Entry, PathBuf)>,
) -> Result<(), ()> {
    let logs = options.app_root.join("logs");
    let job = Arc::new(Job::new().map_err(|e| shared.failed_call(call_error(e)))?);
    let _server = Server::start(&options.run, shared.clone(), job.clone())
        .map_err(|e| shared.failed_call(e))?;
    let temp = options.app_root.join("data").join("temp");
    let live = clear_sockets(&temp, shared);
    let crashes = Arc::new(Crashes::new(logs.join("crash"), live.is_empty()));
    crashes.tidy(&|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code));
    // The last one to come and so the first one to go, on every way out: before the pipe server and the job.
    let channel = Channel::start(&temp, &live, &crashes, &options.run, shared, &job);
    let mut waiters = Vec::new();
    for (entry, exe) in resolved {
        let parent = exe.parent().expect("checked before the first start");
        let folder = parent.join("webview2");
        if entry.role.0 == "shell" && folder.is_dir() {
            check_runtime_access(shared, &folder);
        }
        let channel = channel
            .as_ref()
            .and_then(|channel| Some((channel.socket()?, channel.uptime())));
        let (socket, uptime) = channel.unzip();
        let environment = child_environment(options, &entry, parent, shared.diag, socket);
        let mut registered = None;
        let mut started = Instant::now();
        let child = match job.spawn_registered(
            &Spawn {
                exe,
                args: entry.args.iter().map(Into::into).collect(),
                current_dir: options.app_root.clone(),
                environment,
                log_dir: logs.clone(),
                events_on_stdout: entry.stdout == Stdout::JsonLines,
                role: entry.role.0.clone(),
                instance: entry.instance.clone(),
                run: options.run.to_string(),
            },
            |process| {
                let record = Arc::new(Record::new(entry.clone(), process.clone(), uptime));
                let mut fields = record.fields();
                fields["crashChannel"] = record.server.is_some().into();
                let mut records = shared
                    .records
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                records.push(record.clone());
                shared.log(
                    Level::Info,
                    "proc.started",
                    "The child process started.",
                    fields,
                    None,
                );
                started = Instant::now();
                registered = Some(record);
            },
        ) {
            Ok(child) => child,
            Err(e) => {
                if let Some(record) = registered.take() {
                    shared
                        .records
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .retain(|r| !Arc::ptr_eq(r, &record));
                }
                shared.log(Level::Error,"proc.startFailed","The child could not be started.",json!({"role":entry.role,"instance":entry.instance,"call":e.call,"os_error":e.os_error,"detail":e.to_string()}),Some(ErrorCode::ProcStartFailed.as_str()));
                continue;
            }
        };
        let record = registered.expect("successful start registered its identity");
        if !record.entry.connects {
            record.ready(shared);
        }
        let waiter_record = record.clone();
        let waiter_shared = shared.clone();
        let waiter_crashes = crashes.clone();
        let waiter = thread::Builder::new()
            .name("child waiter".into())
            .spawn(move || wait_for_end(child, &waiter_record, &waiter_shared, &waiter_crashes))
            .map_err(|e| shared.failed_call(io_error("start waiter thread", e)))?;
        waiters.push(waiter);
        let deadline = started + Duration::from_millis(record.entry.ready_timeout_ms);
        let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
        while !state.ready
            && !state.ended
            && record
                .process
                .is_running()
                .map_err(|e| shared.failed_call(call_error(e)))?
        {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                shared.log(
                    Level::Warn,
                    "proc.readyTimeout",
                    "The child readiness deadline passed.",
                    record.fields(),
                    None,
                );
                break;
            }
            // Also observe a process that ended while a grandchild keeps a pipe open.
            state = record
                .changed
                .wait_timeout(state, remaining.min(Duration::from_millis(20)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
    for waiter in waiters {
        if waiter.join().is_err() {
            shared.failed_call(io_error(
                "join waiter thread",
                io::Error::other("waiter panicked"),
            ));
            return Err(());
        }
    }
    Ok(())
}
/// Waits for the end of one child, and writes and logs what is known about it.
fn wait_for_end(child: Child, record: &Record, shared: &Shared, crashes: &Crashes) {
    let who = Who {
        role: record.entry.role.0.clone(),
        instance: record.entry.instance.clone(),
        pid: record.process.pid(),
        process_start_time: Some(record.process.process_start_time()),
    };
    let say: Say<'_> = &|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code);
    // An error comes up again below, where it is reported.
    while matches!(
        record.process.wait_until(Instant::now() + PANICS_EVERY),
        Ok(false)
    ) {
        for request in record.requests.outlived(Instant::now()) {
            crashes.record(&who, Some(&request), None, &child.last_log_lines(), say);
        }
    }
    let served = record
        .server
        .as_ref()
        .is_some_and(|server| server.served(Instant::now()));
    let report = child.wait_report(|deadline| record.session_done(deadline));
    let (exit_code, class, log_tail) = match &report {
        Ok(report) => (
            Some(report.exit_code),
            &report.end_class,
            &report.last_log_lines,
        ),
        Err(failure) => (
            failure.exit_code,
            &failure.end_class,
            &failure.last_log_lines,
        ),
    };
    let end = End {
        exit_code,
        class: class.clone(),
        served,
    };
    // The server finishes a dump before the process ends, unless something else ended the process meanwhile.
    let requests = record.requests.take(Instant::now() + DRAIN_GRACE);
    let Ending {
        class,
        dump_path,
        no_dump_reason,
    } = crashes.ended(&who, end, &requests, log_tail, say);
    let mut fields = record.fields();
    if let Some(code) = exit_code {
        fields["exitCode"] = exit_code_text(code).into();
        fields["exitCodeName"] = exit_code_name(code).into();
    }
    if let Some(class) = class {
        fields["endClass"] = json!(class);
    }
    if let Some(path) = dump_path {
        fields["dumpPath"] = json!(path);
    }
    if let Some(reason) = no_dump_reason {
        fields["noDumpReason"] = reason.name().into();
    }
    fields["lastLogLines"] = json!(log_tail);
    match report {
        Ok(report) => {
            fields["stdioLogPath"] = json!(report.stdio_log_path);
            shared.log(
                Level::Info,
                "proc.ended",
                "The child process ended.",
                fields,
                None,
            );
            if let Some(error) = report.output_error {
                shared.failed_call(call_error(error));
            }
        }
        Err(failure) => {
            shared.failed.store(true, Ordering::Release);
            let error = call_error(failure.error);
            if let Some(path) = failure.stdio_log_path {
                fields["stdioLogPath"] = json!(path);
            }
            fields["error"] = json!(error);
            shared.log(
                Level::Error,
                "proc.ended",
                "The child waiter failed.",
                fields,
                Some(&error.code),
            );
        }
    }
    let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.ended = true;
    record.changed.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A log in a new folder of its own, with this limit for one file.
    fn shared(limit: u64) -> (PathBuf, utai_ipc::RunId, Arc<Shared>) {
        let run = utai_ipc::RunId::generate().unwrap();
        let folder = std::env::temp_dir().join(format!("guardian-log-test-{run}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test-owned"), b"utai-guardian").unwrap();
        let log = Logger::with_limit(&folder, "guardian", "guardian", run.as_str(), limit).unwrap();
        (folder, run, Arc::new(Shared::new(log, false)))
    }
    #[test]
    fn a_panic_of_any_thread_is_in_the_log() {
        let (folder, _, shared) = shared(LOG_ROTATION_BYTES);
        report_panics(&shared);
        let ended = thread::Builder::new()
            .name("test thread".into())
            .spawn(|| panic!("the test panicked"))
            .unwrap()
            .join();
        drop(std::panic::take_hook());
        assert!(ended.is_err());
        let text = fs::read_to_string(shared.log.current_path().unwrap()).unwrap();
        // Another test that fails meanwhile may add a line.
        let line = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|line| line["f"]["thread"] == "test thread")
            .unwrap();
        assert_eq!(line["evt"], "guardian.panic");
        assert_eq!(line["lvl"], "error");
        assert_eq!(line["f"]["message"], "the test panicked");
        assert_eq!(line["f"]["dump"], "noChannel");
        let location = line["f"]["location"].as_str().unwrap();
        assert!(location.contains("runtime.rs:"), "{location}");
        drop(shared);
        let _ = fs::remove_dir_all(folder);
    }
    #[test]
    fn a_crash_capture_that_lacks_something_is_a_warning() {
        let (folder, _, shared) = shared(LOG_ROTATION_BYTES);
        let mut capture = StartReport {
            inherited_error_mode: 0,
            error_mode: 0x8003,
            handler: Ok(()),
            channel: utai_crash::Channel::NotConfigured,
        };
        log_capture(&shared, &capture);
        capture.handler = Err("the test has none".into());
        log_capture(&shared, &capture);
        let text = fs::read_to_string(shared.log.current_path().unwrap()).unwrap();
        let levels: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["evt"] == "crash.capture")
            .map(|line| line["lvl"].clone())
            .collect();
        assert_eq!(levels, ["info", "warn"]);
        drop(shared);
        let _ = fs::remove_dir_all(folder);
    }
    #[test]
    fn a_log_write_failure_does_not_fail_the_plan() {
        let (folder, run, shared) = shared(1);
        shared.log(
            Level::Info,
            "test.first",
            "The first line was written.",
            json!({}),
            None,
        );
        // Exclusive rotation must fail when every name that it tries already exists.
        for index in 1..=utai_log::NAMES_TRIED {
            let name = format!("guardian.{}.{index}.jsonl", &run.as_str()[..8]);
            fs::write(folder.join(name), b"occupied").unwrap();
        }
        for _ in 0..2 {
            shared.log(
                Level::Info,
                "test.failed",
                "The log write was attempted.",
                json!({}),
                None,
            );
        }
        assert!(shared.log_failed.load(Ordering::Acquire));
        assert!(!shared.failed.load(Ordering::Acquire));
        drop(shared);
        assert_eq!(
            fs::read(folder.join("test-owned")).unwrap(),
            b"utai-guardian"
        );
        let _ = fs::remove_dir_all(folder);
    }
}
