// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    Options,
    crash::{
        Channel, Crashes, End, Ending, Hang, Outside, Request, Requests, Say, Uptime, Who,
        WriteDump, clear_sockets,
    },
    current,
    error_mode::Keeper,
    hang::Watched,
    interface::Interface,
    news::{Message, News, Next},
    plan::{Entry, Plan, REMOVED_NAMES, REMOVED_PREFIXES, Stdout},
    report::{self, NotStarted, View},
    restart::{self, Decision, Instances, Why},
    runtime_access,
    server::Server,
    stop::{self, Asked, LastStop},
    tree::Tree,
};
use serde_json::{Value, json};
use std::{
    fs, io, mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use utai_crash::{
    AfterPanic, DUMP_WAIT_MS, PanicEvent, SOCKET_VARIABLE, StartReport, shutdown::ShutdownLevel,
};
use utai_errors::ErrorCode;
use utai_ipc::SendWait;
use utai_log::{Level, Logger};
use utai_protocol::{
    constants::*,
    methods::{
        REPORT_HIDE, REPORT_SHOW, ReportHideMethod, ReportShowMethod, SESSION_SHUTDOWN,
        SessionShutdownMethod, TRANSPORT_STOP_ALL,
    },
    types::{
        Empty, EndClass, ErrorObject, ProcEnded, ProcRestarting, ProcStarted, ReportButton,
        ReportPressed, Role, ShellWindows, Shutdown,
    },
};
use utai_supervise::{
    Beat, Child, DRAIN_GRACE, EndFailure, EndReport, Job, LATE, Process, Spawn, Stopped, Suspended,
    environment::Environment, exit_code_name, exit_code_text,
};
use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;

/// How often the supervision loop looks after its children while nothing happens.
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// How long a process that the guardian has ended may take to go, counted in looks. Then the guardian gives it up.
const NOT_ENDING: Duration = Duration::from_secs(10);
/// How long the creation of a process lasts before the log names it.
const SLOW_CREATION: Duration = Duration::from_secs(10);
/// How long the next start of a shell waits for the processes that the last one left running to go.
const LEFT_WAIT: Duration = Duration::from_secs(5);
/// How often the loop looks whether they have gone.
const LEFT_LOOK: Duration = Duration::from_millis(20);
/// How long core and audio may take to end in order once the program ends. They get to know it.
const END_DEADLINE_MS: u32 = 4000;
/// How long the guardian waits for them. Audio can take most of two seconds longer than it is told (docs/dev/audio.md).
const END_WAIT: Duration = Duration::from_secs(6);
/// How long the guardian waits for a shell that has said goodbye. Its main process can be its web engine, which then still
/// writes what the pages stored.
const SHELL_WAIT: Duration = Duration::from_secs(15);
/// The same for a web engine in processes below the shell, counted from the exit of the shell.
const ENGINE_WAIT: Duration = Duration::from_secs(15);
/// How long the interface may be silent, or a start of it last, before the user hears of it.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long a report that stays may have nobody who shows it, counted in looks. Then the program ends.
const REPORT_WAIT: Duration = Duration::from_secs(30);
/// So many times that long while the interface was given up and has not gone, because it can still come back by itself.
const WAITS_FOR_INTERFACE: u32 = 4;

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
fn os_error(call: &'static str, e: &io::Error) -> utai_supervise::Error {
    utai_supervise::Error {
        call,
        os_error: e.raw_os_error().unwrap_or(0) as u32,
        cleanup: vec![],
    }
}
pub fn io_error(call: &'static str, e: io::Error) -> ErrorObject {
    call_error(os_error(call, &e))
}
/// What the other threads tell the supervision loop. An event of a process carries its record, so a late one cannot be
/// taken for one of another process.
pub enum Event {
    /// Before the start of a shell.
    AccessChecked(CheckedAccess),
    /// The process of the instance at this place in the plan has been created, or could not be.
    Created(usize, utai_supervise::Result<Box<Created>>),
    /// The child is ready.
    Ready(Arc<Record>),
    /// This shell has a link to the guardian. Its window comes later.
    Linked(Arc<Record>),
    /// The main window of this shell is on the screen.
    Shown(Arc<Record>),
    /// This shell has told which windows are open now.
    Windows(Arc<Record>, ShellWindows),
    /// The user has pressed a button of the report window.
    Pressed(ReportPressed),
    /// Audio has answered the request with this id, which told it how many Stops there were. Whether it has stopped for it.
    StopAnswered(Arc<Record>, utai_ipc::Id, bool),
    /// Core asks for one more start of the audio instance with this name. The function takes the answer.
    StartAgain(String, Box<dyn FnOnce(Result<(), ErrorObject>) + Send>),
    /// The process has ended. What it left can still be on its way.
    Exited(Arc<Record>),
    /// Everything that belongs to its end is here.
    Ended(Arc<Record>, Box<Ended>),
    /// The dump of the process, which hung, is over.
    Dumped(Arc<Record>),
    /// The program is to end. The log names who asked for it.
    Quit(&'static str),
}
#[derive(Default)]
pub struct State {
    pub ready: bool,
    /// A shell has said `shell.ready`. One whose plan entry says that it does not connect is ready before that.
    pub shown: bool,
    pub ended: bool,
    pub active_sessions: usize,
    pub done: bool,
    /// The newest heartbeat since the last look.
    pub beat: Option<Beat>,
    /// The same for what the user hears of the interface: that has a limit of its own, also for a shell that is not watched.
    pub report_beat: Option<Beat>,
    /// Why a shell has refused its start.
    pub refusal: Option<ErrorObject>,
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
    /// The link of its newest session that became ready.
    link: Mutex<Option<utai_ipc::Sender>>,
    /// What this shell opens again. It is set before the process runs.
    pub windows_before: OnceLock<ShellWindows>,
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
            link: Mutex::default(),
            windows_before: OnceLock::new(),
        }
    }
    pub fn fields(&self) -> Value {
        json!({"role":self.entry.role,"instance":self.entry.instance,"pid":self.process.pid(),"processStartTime":self.process.process_start_time()})
    }
    fn started(&self) -> ProcStarted {
        ProcStarted {
            role: self.entry.role.clone(),
            instance: self.entry.instance.clone(),
            pid: self.process.pid(),
            process_start_time: self.process.process_start_time(),
        }
    }
    /// Before its readiness, which the loop then takes.
    pub fn linked(&self, sender: utai_ipc::Sender) {
        *self.link.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
    }
    /// The child has said goodbye. That of a shell ends the program, whatever the shell does afterwards. The loop is told
    /// under the lock, so it hears of this before the end of the process, whose waiter asks whether it said goodbye.
    pub fn said_goodbye(&self, shared: &Shared) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.done = true;
        if self.entry.role.0 == Role::SHELL {
            shared.tell(Event::Quit("shell"));
        }
    }
    /// Whether the end of the program waits for it: for core and audio, which are told to end, and for a shell that ends by
    /// itself.
    fn is_awaited_at_the_end(&self) -> bool {
        match self.entry.role.0.as_str() {
            Role::CORE | Role::AUDIO => true,
            Role::SHELL => {
                let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.done
            }
            _ => false,
        }
    }
    fn link(&self) -> Option<utai_ipc::Sender> {
        self.link
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    fn who(&self) -> Who {
        Who {
            role: self.entry.role.0.clone(),
            instance: self.entry.instance.clone(),
            pid: self.process.pid(),
            process_start_time: Some(self.process.process_start_time()),
        }
    }
    pub fn ready(self: &Arc<Self>, shared: &Shared) {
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
            // After the line, which so comes before that of the next start.
            shared.tell(Event::Ready(self.clone()));
        }
    }
    /// Its end is being finished, or its start failed: neither `proc.ready` nor `proc.readyTimeout` of this process may
    /// follow. The lines of a session of it that is still read can. Returns whether it was ready before.
    fn set_ended(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.ended = true;
        state.ready
    }
    /// Says that its time to become ready is over. Under the same lock as [`Self::ready`], so no such line follows that
    /// of its readiness or of its end.
    fn not_ready_in_time(&self, shared: &Shared) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.ready && !state.ended {
            shared.log(
                Level::Warn,
                "proc.readyTimeout",
                "The child readiness deadline passed.",
                self.fields(),
                None,
            );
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
    /// The children whose ends are not finished yet.
    pub records: Mutex<Vec<Arc<Record>>>,
    /// Leads to the supervision loop, once there is one.
    events: OnceLock<Sender<Event>>,
    /// How often the user has asked for a Stop in the report window.
    stops: Mutex<u32>,
    pub failed: AtomicBool,
    pub diag: bool,
}
impl Shared {
    pub fn new(log: Logger, diag: bool) -> Self {
        Self {
            log,
            records: Mutex::default(),
            events: OnceLock::new(),
            stops: Mutex::default(),
            failed: AtomicBool::new(false),
            diag,
        }
    }
    /// An audio process is linked. Its first request says how many Stops there were, also if there was none, because it lets
    /// core in only after that. The count cannot rise meanwhile, so audio hears of every Stop: in this request or after it.
    pub fn audio_linked(&self, audio: &Record, link: utai_ipc::Sender) {
        let stops = self.stops.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(error) = stop::send(&link, *stops) {
            not_sent(self, audio, TRANSPORT_STOP_ALL, None, error);
        }
        audio.linked(link);
    }
    /// One more Stop, for this audio process if it is linked, and else for core (ADR-0038).
    fn stop_playback(&self, audio: Option<&Record>, core: Option<&Record>) -> Asked {
        let mut stops = self.stops.lock().unwrap_or_else(PoisonError::into_inner);
        *stops += 1;
        let asked = self.send_stops(audio, *stops);
        let told = match asked {
            Asked::Sent(_) => Role::AUDIO,
            Asked::Nobody | Asked::InVain => self.tell_core_of_stops(core, *stops),
        };
        let msg = "The user has asked for a Stop in the report window.";
        let fields = json!({"stops": *stops, "told": told});
        self.log(Level::Info, "stop.asked", msg, fields, None);
        asked
    }
    /// Audio has ended and has not answered the last Stop. So core may have heard nothing of it.
    fn stop_was_not_answered(&self, core: Option<&Record>) {
        let stops = *self.stops.lock().unwrap_or_else(PoisonError::into_inner);
        let told = self.tell_core_of_stops(core, stops);
        let msg = "Audio has ended before it answered a Stop.";
        let fields = json!({"stops": stops, "told": told});
        self.log(Level::Info, "stop.passedOn", msg, fields, None);
    }
    /// Core may know this count already, from audio, and then does nothing. Returns who was told.
    fn tell_core_of_stops(&self, core: Option<&Record>, stops: u32) -> &'static str {
        match self.send_stops(core, stops) {
            Asked::Sent(_) => Role::CORE,
            Asked::Nobody | Asked::InVain => "nobody",
        }
    }
    fn send_stops(&self, child: Option<&Record>, stops: u32) -> Asked {
        let Some((child, link)) = child.and_then(|child| Some((child, child.link()?))) else {
            return Asked::Nobody;
        };
        match stop::send(&link, stops) {
            Ok(id) => Asked::Sent(id),
            Err(error) => {
                not_sent(self, child, TRANSPORT_STOP_ALL, None, error);
                Asked::InVain
            }
        }
    }
    pub fn tell(&self, event: Event) {
        if let Some(events) = self.events.get() {
            // Without the loop nobody needs it any more.
            let _ = events.send(event);
        }
    }
    fn forget(&self, record: &Arc<Record>) {
        self.records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|known| !Arc::ptr_eq(known, record));
    }
    pub fn log(&self, level: Level, evt: &str, msg: &str, fields: Value, code: Option<&str>) {
        write_log(&self.log, level, evt, msg, fields, code);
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
pub fn write_log(
    log: &Logger,
    level: Level,
    evt: &str,
    msg: &str,
    fields: Value,
    code: Option<&str>,
) {
    let fields = fields.as_object().expect("log fields").clone();
    log.log_or_report(level, evt, msg, fields, code);
}
/// Whether this process may do what only tests and diagnosis need: it is built for that and started for that.
pub fn diagnostics() -> bool {
    cfg!(feature = "diag") && std::env::var_os("UTAI_DIAG").is_some_and(|v| v == "1")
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
/// The access to the folder of the web engine, which a shell needs. Windows lets the sandboxed processes of the engine read
/// it only with a grant (ADR-0015 item 10). Without one the engine may still run, depending on its version and on Windows,
/// so the shell is started in any case.
pub struct CheckedAccess {
    folder: PathBuf,
    access: runtime_access::Access,
    elapsed: Duration,
}
/// Reads every entry of the folder beside this shell and grants what is missing. `None`: there is no such folder.
fn check_runtime_access(shell: &Path) -> Option<CheckedAccess> {
    let folder = shell.parent()?.join("webview2");
    if !folder.is_dir() {
        return None;
    }
    let begun = Instant::now();
    Some(CheckedAccess {
        access: runtime_access::ensure(&folder),
        elapsed: begun.elapsed(),
        folder,
    })
}
fn log_runtime_access(shared: &Shared, checked: &CheckedAccess) {
    let CheckedAccess {
        folder,
        access,
        elapsed,
    } = checked;
    shared.log(
        Level::Info,
        "shell.runtimeAccess",
        "The access to the folder of the web engine was checked.",
        json!({"folder":folder,"entries":access.entries,"granted":access.granted,"failed":access.failures.len(),"elapsedMs":elapsed.as_millis() as u64}),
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
/// Logs a panic of any thread before the usual report of it goes to stderr, without the text of Windows. What happens
/// next does not change.
fn report_panics(shared: &Arc<Shared>) {
    let shared = shared.clone();
    utai_crash::report_cleaned_panics(
        utai_log::without_system_text,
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
/// For the guardian and for its report process.
pub fn log_shutdown_level(log: &Logger, shutdown: ShutdownLevel) {
    let level = shutdown.os_error.map_or(Level::Info, |_| Level::Warn);
    let msg = "When Windows ends this process at a sign-out.";
    write_log(log, level, "shutdown.level", msg, shutdown.fields(), None);
}
/// Deletes the logs of old runs, once, before any child starts (docs/dev/logs.md). The start goes on in every case.
fn sweep_logs(shared: &Shared, folder: &std::path::Path) {
    let begun = Instant::now();
    let swept = utai_log::files::sweep(folder, &utai_log::files::Limits::RUNS, SystemTime::now());
    log_swept(shared, swept, begun.elapsed().as_millis() as u64);
}
/// Logs `logs.swept`: at warn if a file was skipped, or the folder is a link or could not be listed.
fn log_swept(shared: &Shared, swept: io::Result<utai_log::files::Swept>, elapsed: u64) {
    match swept {
        Ok(swept) if swept.folder_is_link => shared.log(
            Level::Warn,
            "logs.swept",
            "The log folder is a link, so no old log was deleted.",
            json!({"folderIsLink": true, "elapsedMs": elapsed}),
            None,
        ),
        Ok(swept) => {
            let first = swept
                .skipped
                .first()
                .map(|(name, os_error)| json!({"name": name, "osError": os_error}));
            let level = if first.is_some() {
                Level::Warn
            } else {
                Level::Info
            };
            shared.log(
                level,
                "logs.swept",
                "The logs of ended runs were held to their limits.",
                json!({"deletedRuns": swept.deleted_runs, "deletedFiles": swept.deleted_files,
                    "deletedBytes": swept.deleted_bytes, "keptRuns": swept.kept_runs, "keptBytes": swept.kept_bytes,
                    "inUse": swept.in_use, "skipped": swept.skipped.len(), "firstSkipped": first,
                    "elapsedMs": elapsed}),
                None,
            );
        }
        Err(error) => shared.log(
            Level::Warn,
            "logs.swept",
            "The log folder could not be listed, so no old log was deleted.",
            json!({"osError": error.raw_os_error().unwrap_or(0), "elapsedMs": elapsed}),
            None,
        ),
    }
}
/// Makes the folders of a run and opens the log of the guardian.
fn open_log(options: &Options) -> Result<Logger, ErrorObject> {
    let cannot_write = |path: &Path, e: io::Error| {
        error(
            ErrorCode::StorageCannotWrite,
            json!({"path":path,"os_error":e.raw_os_error().unwrap_or(0)}),
            "A folder of the run or the log of the guardian could not be made.",
        )
    };
    let logs = options.app_root.join("logs");
    for folder in [logs.clone(), options.app_root.join("data").join("temp")] {
        fs::create_dir_all(&folder).map_err(|e| cannot_write(&folder, e))?;
    }
    Logger::new(&logs, "guardian", "guardian", options.run.as_str())
        .map_err(|e| cannot_write(&logs, e))
}
/// Reads the plan and finds every executable before any child starts. An error comes with whether the plan, a file of the
/// program itself, is missing or damaged.
fn read_plan(file: &Path, app_root: &Path) -> Result<Vec<(Entry, PathBuf)>, (ErrorObject, bool)> {
    let bytes = fs::read(file).map_err(|e| {
        let error = error(
            ErrorCode::StorageCannotRead,
            json!({"path":file,"os_error":e.raw_os_error().unwrap_or(0)}),
            "The launch plan could not be read.",
        );
        (error, e.kind() == io::ErrorKind::NotFound)
    })?;
    let corrupt = |detail| {
        let error = error(ErrorCode::StorageCorrupt, json!({"path":file}), detail);
        (error, true)
    };
    let resolve = |entry: Entry| {
        let exe = app_root.join(&entry.exe);
        if !exe.is_absolute() || exe.parent().is_none() {
            let detail = "A resolved executable must be absolute and have a parent folder.";
            return Err(corrupt(detail.into()));
        }
        Ok((entry, exe))
    };
    let plan = Plan::parse(&bytes).map_err(corrupt)?;
    plan.children.into_iter().map(resolve).collect()
}
/// Why a run of the guardian was no success.
pub enum Failure {
    /// Nothing has run.
    NotStarted(NotStarted),
    /// A child has failed.
    Child,
}
pub fn run(
    options: Options,
    capture: &StartReport,
    shutdown: ShutdownLevel,
) -> Result<(), Failure> {
    // First: the user waits from here on.
    let hooks = Hooks::default();
    let not_started = |error, incomplete, shared| {
        Failure::NotStarted(NotStarted {
            error: Some(error),
            incomplete,
            root: Some(options.app_root.clone()),
            shared,
        })
    };
    // Before anything is made on the disk: this may be no app root at all.
    let plan = options.plan.clone();
    let plan = plan.map_or_else(|| current::plan(&options.app_root), Ok);
    let plan = plan.map_err(|(error, incomplete)| not_started(error, incomplete, None))?;
    let log = open_log(&options).map_err(|error| not_started(error, false, None))?;
    let shared = Arc::new(Shared::new(log, diagnostics()));
    let failed = |error: ErrorObject, incomplete| {
        shared.failed_call(error.clone());
        not_started(error, incomplete, Some(shared.clone()))
    };
    let logs = options.app_root.join("logs");
    let data = options.app_root.join("data");
    report_panics(&shared);
    shared.log(Level::Info,"guardian.started","The guardian started.",json!({"runId":options.run.as_str(),"appRoot":options.app_root,"dataRoot":data,"planPath":plan,"diagnostics":shared.diag}),None);
    log_capture(&shared, capture);
    log_shutdown_level(&shared.log, shutdown);
    sweep_logs(&shared, &logs);
    let plan = read_plan(&plan, &options.app_root)
        .map_err(|(error, incomplete)| failed(error, incomplete))?;
    supervise(&options, &shared, plan, hooks).map_err(|error| failed(error, false))?;
    // The threads of the pipe server have ended, and the child waiters write nothing into the log, so no line can follow
    // this one. Nor does a dump thread that was left to itself.
    shared.log(
        Level::Info,
        "guardian.exiting",
        "The guardian ends.",
        json!({}),
        None,
    );
    if shared.failed.load(Ordering::Acquire) {
        Err(Failure::Child)
    } else {
        Ok(())
    }
}
/// Ends a process that hangs, or one that does not end with the program. A test can take another one.
type EndProcess = fn(&Process) -> utai_supervise::Result<()>;
/// Whether a debugger or a suspension holds a process now.
type IsStopped = fn(&Process) -> Option<Stopped>;
/// Ends what the processes of a shell left running. A test can take another one.
type EndLeft = fn(&Job) -> utai_supervise::Result<()>;
/// Whether Windows signs the user out or shuts down.
type SignsOut = fn() -> bool;

/// What a test can replace.
struct Hooks {
    start_thread: StartThread,
    create: Create,
    slow_creation: Duration,
    let_run: LetRun,
    wait: Wait,
    write_dump: WriteDump,
    /// How long the dump of a process that hangs may take.
    dump_limit: Duration,
    /// How long it may take to end after that.
    dump_grace: Duration,
    end_hung: EndProcess,
    end_overdue: EndProcess,
    is_stopped: IsStopped,
    /// How long a process that was ended may take to go.
    not_ending: Duration,
    /// How long a restart counts against the budget of its instance.
    restart_window: Duration,
    end_left: EndLeft,
    /// How long the next start of a shell waits for what the last one left running.
    left_wait: Duration,
    signs_out: SignsOut,
    end_wait: Duration,
    shell_wait: Duration,
    engine_wait: Duration,
    /// How many looks the loop has begun, so that a test can wait for some.
    looks: Arc<AtomicUsize>,
    /// When the guardian started. Every time of the loop counts from here.
    begun: Instant,
    patience: Duration,
    /// How long audio may take to answer a Stop.
    stop_wait: Duration,
    /// The report process, or why there is none.
    report: Result<(Entry, PathBuf), &'static str>,
    report_wait: Duration,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            start_thread: Start::on_a_thread,
            create: Arc::new(Job::create),
            slow_creation: SLOW_CREATION,
            let_run: Suspended::run,
            wait: wait_for_end,
            #[cfg(not(test))]
            write_dump: Arc::new(Process::write_dump),
            // In a test it waits for the turn of DbgHelp in the test program.
            #[cfg(test)]
            write_dump: Arc::new(
                |process: &Process, file: &fs::File, kind, is_stopped: &dyn Fn() -> bool| {
                    let turn = crate::crash::tests::dbghelp();
                    crate::crash::tests::real_dump(&turn, process, file, kind, is_stopped)
                },
            ),
            dump_limit: Duration::from_millis(DUMP_WAIT_MS.into()),
            dump_grace: crate::crash::GRACE,
            end_hung: |process| process.terminate(HANG_TERMINATED_EXIT as u32),
            end_overdue: |process| process.terminate(1),
            is_stopped: |process| process.stopped().ok().flatten(),
            not_ending: NOT_ENDING,
            restart_window: restart::WINDOW,
            end_left: |job| job.terminate(1),
            left_wait: LEFT_WAIT,
            signs_out: report::signs_out,
            end_wait: END_WAIT,
            shell_wait: SHELL_WAIT,
            engine_wait: ENGINE_WAIT,
            looks: Arc::default(),
            begun: Instant::now(),
            patience: PATIENCE,
            stop_wait: stop::ANSWER_WAIT,
            // A test names a program that opens no window.
            report: match cfg!(test) {
                true => Err("test"),
                false => report::child(),
            },
            report_wait: REPORT_WAIT,
        }
    }
}

/// Starts the planned children and waits until each has ended, or until the program ends. The pipe server lives only in
/// here. When this returns, every link is closed and counted, and everything in the job has been ended. An error means that
/// no child was started.
fn supervise(
    options: &Options,
    shared: &Arc<Shared>,
    mut plan: Vec<(Entry, PathBuf)>,
    hooks: Hooks,
) -> Result<(), ErrorObject> {
    // Before the pipe server, whose threads already tell the loop something.
    let (sender, events) = mpsc::channel();
    // A second loop would get none of the events, which would all go to the first one.
    shared
        .events
        .set(sender)
        .expect("a guardian has one supervision loop");
    let job = Arc::new(Job::new().map_err(call_error)?);
    let server = Server::start(&options.run, shared.clone(), job.clone())?;
    let temp = options.app_root.join("data").join("temp");
    let live = clear_sockets(&temp, shared);
    let folder = options.app_root.join("logs").join("crash");
    let crashes = Arc::new(Crashes::new(folder, live.is_empty()));
    crashes.tidy(&|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code));
    // The last one to come and so the first one to go, on every way out: before the pipe server and the job.
    let channel = Channel::start(&temp, &live, &crashes, &options.run, shared, &job);
    let mut outside = Outside::new(crashes.clone(), hooks.write_dump, hooks.dump_limit);
    outside.grace = hooks.dump_grace;
    let mut instances = Instances::new(plan.len());
    instances.window = hooks.restart_window;
    let names = plan
        .iter()
        .map(|(entry, _)| (entry.role.clone(), entry.instance.clone()));
    let news = News::new(names);
    let interface = plan
        .iter()
        .position(|(entry, _)| entry.role.0 == Role::SHELL);
    // Behind those of the plan, whose places stay.
    let reporting = interface.map(|place| Reporting {
        interface: Interface::new(place, hooks.patience),
        unseen: hooks.report.as_ref().err().copied(),
        place: hooks.report.ok().map(|report| {
            plan.push(report);
            instances.add()
        }),
        view: None,
        number: 0,
        told: Told::No,
        untold: Duration::ZERO,
    });
    let supervision = Supervision {
        options,
        shared,
        job: &job,
        channel: channel.as_ref(),
        crashes: &crashes,
        outside,
        instances,
        news,
        plan,
        creations: Vec::new(),
        children: Vec::new(),
        unseen: Vec::new(),
        left: Vec::new(),
        let_go: Vec::new(),
        error_modes: Keeper::default(),
        start_thread: hooks.start_thread,
        create: hooks.create,
        slow_creation: hooks.slow_creation,
        let_run: hooks.let_run,
        wait: hooks.wait,
        end_hung: hooks.end_hung,
        end_overdue: hooks.end_overdue,
        is_stopped: hooks.is_stopped,
        not_ending: hooks.not_ending,
        end_left: hooks.end_left,
        left_wait: hooks.left_wait,
        signs_out: hooks.signs_out,
        end_wait: hooks.end_wait,
        shell_wait: hooks.shell_wait,
        engine_wait: hooks.engine_wait,
        looks: hooks.looks,
        ending: None,
        reporting,
        last_stop: LastStop::none(),
        stop_wait: hooks.stop_wait,
        report_wait: hooks.report_wait,
        begun: hooks.begun,
        looked: Duration::ZERO,
    };
    supervision.run(&events);
    drop(channel);
    drop(server);
    // Not only closed: a thread that still creates a process holds the job open, as long as Windows takes for that.
    if let Err(error) = job.terminate(1) {
        shared.failed_call(call_error(error));
    }
    Ok(())
}

/// The process of an instance that is being created.
struct Creation {
    place: usize,
    since: Duration,
    /// The log has named it.
    named: bool,
}

/// A child whose end is not finished yet.
struct Running {
    /// Its place in the plan.
    place: usize,
    record: Arc<Record>,
    child: Arc<Child>,
    /// The processes below it. Only a shell has it, until its end.
    tree: Option<Tree>,
    /// Its process has ended.
    exited: bool,
    /// Missing for a child without a link to the guardian, which sends no heartbeats.
    watched: Option<Watched>,
    /// The dumps of its hangs that get their records with its end.
    hangs: Vec<Hang>,
    /// Its end, which waits for its dump.
    ended: Option<Ended>,
    /// The loop has ended its process because it hung or was stuck in its own crash, with `hangTerminatedExit`.
    ended_by_watch: bool,
    /// Since the loop ended its process: the time of the looks since then.
    ending: Option<Duration>,
    /// It did not go in time, and its waiter no longer waits for it.
    given_up: bool,
    /// It has heard the state of the other instances, and so hears what becomes of them, as far as that is for its role.
    told: bool,
    /// When it was told to end with the program.
    told_to_end: Option<Duration>,
    /// It did not end in time with the program, so the guardian has ended it and waits for it no longer.
    overdue: bool,
}

/// What a shell that has ended left running, until all of it has ended.
struct Left {
    /// The place of the shell in the plan.
    place: usize,
    tree: Tree,
    /// The next start of the shell, or the end of the program, waits until then at most.
    until: Duration,
}

/// The end of the program (docs/dev/guardian.md, "The end of the program").
struct TheEnd {
    /// The processes that it waits for are ended then.
    until: Duration,
    /// The same for a shell.
    shell_until: Duration,
}

/// What the user hears of the interface (docs/dev/report-window.md).
struct Reporting {
    interface: Interface,
    /// The place of the report process, behind those of the plan. Missing if nobody would see its window.
    place: Option<usize>,
    /// Why there is no report process, until the log has it.
    unseen: Option<&'static str>,
    /// What there is to say.
    view: Option<View>,
    /// That of the state in it. It rises with every new one, so that a press for a state that is gone can be told.
    number: u32,
    told: Told,
    /// How long there has been a report that stays and nobody who shows it.
    untold: Duration,
}
/// Whether the report process that runs has heard of the view.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Told {
    No,
    /// It could not be sent, which the log has. Each turn tries again.
    NotSent,
    Yes,
}
impl Reporting {
    /// A report is on the screen.
    fn is_shown(&self) -> bool {
        self.told == Told::Yes && self.view.is_some()
    }

    /// A report stays until the user answers.
    fn waits(&self) -> bool {
        self.view.as_ref().is_some_and(|view| view.state.lasts())
    }

    /// One look, `elapsed` after the one before. As for every silence, only time in which the loop itself ran counts.
    /// `loads`: the loader of Windows still has the report process, which has a limit of its own for that.
    fn look(&mut self, elapsed: Duration, loads: bool) {
        if !self.waits() || self.told == Told::Yes {
            self.untold = Duration::ZERO;
        } else if elapsed <= LATE && !loads {
            self.untold += elapsed;
        }
    }
}

/// The one loop that starts the children, looks after them and finishes their ends. It runs on the main thread. Each start
/// has a thread of its own, the waiter, which creates the process, waits for it and for its output, and tells the loop what
/// it found. What the loop does itself holds up everything else meanwhile: it names the dumps of hangs, and writes the crash
/// records and trims their folder. An end also waits while the dump server trims the folder after the dump of a process that
/// the guardian did not start.
struct Supervision<'a> {
    options: &'a Options,
    shared: &'a Arc<Shared>,
    job: &'a Arc<Job>,
    channel: Option<&'a Channel>,
    crashes: &'a Crashes,
    outside: Outside,
    plan: Vec<(Entry, PathBuf)>,
    instances: Instances,
    /// What core hears.
    news: News,
    creations: Vec<Creation>,
    children: Vec<Running>,
    /// The processes whose end nobody has seen, each with its place in the plan: one that was given up, or whose waiter failed.
    /// Each one is here until it has gone.
    unseen: Vec<(usize, Arc<Record>)>,
    left: Vec<Left>,
    /// The same of a shell that was closed. The end of the program waits for its web engine, which is not ended before.
    let_go: Vec<Left>,
    error_modes: Keeper,
    start_thread: StartThread,
    create: Create,
    slow_creation: Duration,
    let_run: LetRun,
    wait: Wait,
    end_hung: EndProcess,
    end_overdue: EndProcess,
    is_stopped: IsStopped,
    not_ending: Duration,
    end_left: EndLeft,
    left_wait: Duration,
    signs_out: SignsOut,
    end_wait: Duration,
    shell_wait: Duration,
    engine_wait: Duration,
    looks: Arc<AtomicUsize>,
    /// The program ends, so nothing is started and no process may begin to run any more.
    ending: Option<TheEnd>,
    /// Missing if the plan has no shell.
    reporting: Option<Reporting>,
    last_stop: LastStop,
    stop_wait: Duration,
    report_wait: Duration,
    /// The times of the loop count from here.
    begun: Instant,
    /// When the last look began.
    looked: Duration,
}

impl Supervision<'_> {
    /// No failure of one child ends this: it returns when nothing runs and nothing is left to start, or when the program ends.
    fn run(mut self, events: &Receiver<Event>) {
        let mut next_look = LOOK_EVERY;
        loop {
            // One turn: everything that happened, then a look, then one start at most, then what the user hears of it.
            while let Ok(event) = events.try_recv() {
                self.take(event);
            }
            if self.begun.elapsed() >= next_look {
                self.look();
                next_look = self.begun.elapsed() + LOOK_EVERY;
            }
            if self.ending.is_none() {
                self.start_what_is_due();
            }
            self.report();
            // Also right after the last end or a failed last start of this turn.
            let left = match self.ending {
                Some(_) => self.wait_to_end(self.begun.elapsed(), next_look),
                None => self.instances.wait(self.begun.elapsed(), next_look),
            };
            let Some(left) = left else {
                return;
            };
            if let Ok(event) = events.recv_timeout(left) {
                self.take(event);
            }
        }
    }

    fn start_what_is_due(&mut self) {
        if let Some(place) = self.instances.overdue(self.begun.elapsed()) {
            self.not_ready_in_time(place);
        }
        // One time for both: what the first one moves is not due before the next turn, however long this one takes.
        let now = self.begun.elapsed();
        self.wait_for_what_is_left(now);
        if let Some(place) = self.instances.due(now) {
            self.start(place);
        }
    }

    /// Finds out what there is to say about the interface, and lets the report process say it. That is asked for with each
    /// new state, in case it does not run. Once the program ends, nothing that is asked for starts any more.
    fn report(&mut self) {
        let runs = |role: &str| {
            let mut children = self.children.iter();
            children.any(|child| child.record.entry.role.0 == role && !child.exited)
        };
        let audio_runs = runs(Role::AUDIO);
        let can_play = audio_runs && runs(Role::CORE);
        let now = self.begun.elapsed();
        // What came before this turn has been taken, so an answer that is there now is not late.
        if self.last_stop.look(now) {
            let msg = "Audio has not answered a Stop in time.";
            self.shared
                .log(Level::Warn, "stop.unanswered", msg, json!({}), None);
        }
        let Some(reporting) = &mut self.reporting else {
            return;
        };
        let view = report::state(&report::Facts {
            can_play,
            audio_runs,
            ending: self.ending.is_some(),
            shown: reporting.is_shown(),
            stop: self.last_stop.stage,
            ..reporting.interface.facts(now)
        });
        if view.is_none() {
            self.last_stop.interface_is_back();
        }
        if view != reporting.view {
            let state = |view: &Option<View>| view.as_ref().map(|view| view.state);
            let is_new = state(&view) != state(&reporting.view);
            reporting.number += u32::from(is_new);
            reporting.view = view;
            reporting.told = Told::No;
            if is_new && reporting.view.is_some() {
                if let Some(place) = reporting.place {
                    self.instances.start_again(place, false, now);
                } else if let Some(reason) = reporting.unseen.take() {
                    let msg = "Nobody would see a report window, so there is none.";
                    let fields = json!({"reason": reason});
                    self.shared
                        .log(Level::Info, "report.notShown", msg, fields, None);
                }
            }
        }
        let Some(place) = reporting.place else {
            return;
        };
        let waits = reporting.waits();
        self.instances.held = waits;
        if let Some(child) = self.children.iter().find(|child| child.place == place)
            && reporting.told != Told::Yes
            && child.told_to_end.is_none()
            && let Some(link) = child.record.link()
        {
            let message = (reporting.view.as_ref()).and_then(|view| view.message(reporting.number));
            let (method, sent) = match message {
                Some(show) => (
                    REPORT_SHOW,
                    link.send_notification::<ReportShowMethod>(&show, SendWait::NoWait),
                ),
                None => (
                    REPORT_HIDE,
                    link.send_notification::<ReportHideMethod>(&Empty {}, SendWait::NoWait),
                ),
            };
            let before = reporting.told;
            reporting.told = match sent {
                Ok(()) => Told::Yes,
                Err(error) => {
                    if before == Told::No {
                        not_sent(self.shared, &child.record, method, None, error);
                    }
                    Told::NotSent
                }
            };
        }
        // The interface does not come back, and nothing can say so: what still runs would be there without any window. The
        // limit is for a report process that is never created, never answers or was given up. That one may still go, and then
        // the next one can come. An interface that was given up may go too, and then it comes back by itself.
        let interface = self.instances.off(reporting.interface.place);
        let may_come = interface.is_some_and(|off| !off.can_start);
        let limit = self.report_wait * if may_come { WAITS_FOR_INTERFACE } else { 1 };
        let stays_off = waits && (self.instances.off(place)).is_some_and(|off| off.can_start);
        if stays_off && !may_come || reporting.untold >= limit {
            self.begin_to_end("noWindow");
        }
    }

    /// The user has pressed a button of the report window. *Stop* and *Exit* count always, the others only for what is on the
    /// screen now.
    fn pressed(&mut self, pressed: ReportPressed) {
        let Some(reporting) = &mut self.reporting else {
            return;
        };
        let view = (reporting.view.as_ref()).filter(|_| pressed.number == reporting.number);
        let begins_the_end = match pressed.button {
            ReportButton::Stop => return self.stop_playback(),
            ReportButton::Exit => true,
            ReportButton::Close => view.is_some_and(|view| view.state.lasts()),
            ReportButton::TryAgain => false,
        };
        if begins_the_end {
            return self.begin_to_end("report");
        }
        let place = reporting.interface.place;
        let is_offered =
            pressed.button == ReportButton::TryAgain && view.is_some() && self.ending.is_none();
        if is_offered && (self.instances).start_again(place, true, self.begun.elapsed()) {
            reporting.interface.start_again();
            return self.log_start_again(place);
        }
        let msg = "A press in the report window was for something that is no longer there.";
        let fields = json!({"button": pressed.button, "number": pressed.number});
        self.shared
            .log(Level::Info, "report.pressIgnored", msg, fields, None);
    }

    fn log_start_again(&self, place: usize) {
        let entry = &self.plan[place].0;
        let msg = "The user has asked for another start of a process that stays off.";
        let fields = json!({"role": entry.role, "instance": entry.instance});
        self.shared
            .log(Level::Info, "proc.startAgain", msg, fields, None);
    }

    /// Starts an audio instance that stays off once more. What happened before still counts, so each request gives one
    /// start as long as its restarts are used up. One that runs, or is about to start, needs nothing.
    fn start_audio_again(&mut self, instance: &str) -> Result<(), ErrorObject> {
        if self.ending.is_some() {
            let detail = "The start was not taken: the program is ending.";
            return Err(utai_ipc::timeout("guardian", 0, detail));
        }
        let is_it = |entry: &Entry| entry.role.0 == Role::AUDIO && entry.instance == instance;
        let Some(place) = self.plan.iter().position(|(entry, _)| is_it(entry)) else {
            let detail = "The launch plan has no such instance of audio.";
            return Err(utai_ipc::malformed("core", detail));
        };
        if (self.instances).start_again(place, false, self.begun.elapsed()) {
            self.log_start_again(place);
        } else if self.instances.off(place).is_some() {
            let params = json!({"component": Role::AUDIO});
            let detail = "Nobody knows whether the last process has ended, so there could be two.";
            return Err(error(ErrorCode::ProcNotEnding, params, detail));
        }
        Ok(())
    }

    /// The process in this role that runs, if there is one.
    fn child_in(&self, role: &str) -> Option<&Record> {
        let mut children = self.children.iter();
        let child = children.find(|child| child.record.entry.role.0 == role && !child.exited);
        child.map(|child| &*child.record)
    }

    /// Tells audio to be silent, or core if audio cannot hear it, and goes on without the answer.
    fn stop_playback(&mut self) {
        let (audio, core) = (self.child_in(Role::AUDIO), self.child_in(Role::CORE));
        let mut asked = self.shared.stop_playback(audio, core);
        let is_audio = |(_, record): &(usize, Arc<Record>)| record.entry.role.0 == Role::AUDIO;
        if matches!(asked, Asked::Nobody) && self.unseen.iter().any(is_audio) {
            asked = Asked::InVain;
        }
        let until = self.begun.elapsed() + self.stop_wait;
        self.last_stop.pressed(asked, until);
    }

    /// This process has gone. If it is audio, that also ends a Stop that it has not answered.
    fn sound_ends_with(&mut self, record: &Record) {
        if record.entry.role.0 == Role::AUDIO
            && self.last_stop.audio_ended()
            && self.ending.is_none()
        {
            self.shared.stop_was_not_answered(self.child_in(Role::CORE));
        }
    }

    /// Keeps what an end or a failed start is to the user, if it is one of the interface. `shown`: its window was open before.
    /// `error`: why its start failed. A report process that has ended shows nothing.
    fn report_end(
        &mut self,
        place: usize,
        end: &restart::End,
        shown: bool,
        error: Option<ErrorObject>,
    ) {
        let Some(reporting) = &mut self.reporting else {
            return;
        };
        if reporting.interface.place == place {
            let off = self.instances.off(place);
            reporting.interface.ended(end, shown, off, error);
            // Whatever there is to say from now on is news.
            reporting.untold = Duration::ZERO;
        } else if reporting.place == Some(place) {
            reporting.told = Told::No;
        }
    }

    /// The program begins to end. Core and audio are told so at the same time: a core that ended first would leave a
    /// playback on for some seconds.
    fn begin_to_end(&mut self, source: &str) {
        if self.ending.is_some() {
            return;
        }
        let now = self.begun.elapsed();
        self.ending = Some(TheEnd {
            until: now + self.end_wait,
            shell_until: now + self.shell_wait,
        });
        let msg = "The program begins to end.";
        let fields = json!({"source": source});
        self.shared
            .log(Level::Info, "quit.begun", msg, fields, None);
        // They never run now, and no other line would say what Windows was still busy with.
        self.name_creations(Duration::ZERO);
        for at in 0..self.children.len() {
            self.tell_to_end(at);
        }
    }

    /// Tells a core, an audio process or the report process that is linked to the guardian to end, once. The report process
    /// says why nothing else happens, so it hears of it when there is nothing to say any more or nobody else is awaited.
    fn tell_to_end(&mut self, at: usize) {
        let is_shown = self.reporting.as_ref().is_some_and(Reporting::is_shown);
        let mut others = self.children.iter().map(|child| &child.record);
        let is_needed = is_shown && others.any(|record| record.is_awaited_at_the_end());
        let Running {
            record,
            told_to_end,
            ..
        } = &mut self.children[at];
        let is_told = match record.entry.role.0.as_str() {
            Role::CORE | Role::AUDIO => true,
            Role::REPORT => !is_needed,
            _ => false,
        };
        if told_to_end.is_some() || !is_told {
            return;
        }
        let Some(link) = record.link() else {
            return;
        };
        *told_to_end = Some(self.begun.elapsed());
        let shutdown = Shutdown {
            reason: "userQuit".into(),
            deadline_ms: END_DEADLINE_MS,
        };
        if let Err(error) =
            link.send_notification::<SessionShutdownMethod>(&shutdown, SendWait::NoWait)
        {
            not_sent(self.shared, record, SESSION_SHUTDOWN, None, error);
        }
    }

    /// Ends what did not end in time. How long the loop may wait then, or `None` if the end of the program waits for nothing
    /// any more: core, audio and a shell that has said goodbye have ended, then the report process, and so has the web engine
    /// of a shell that was closed. What still runs then ends with the job.
    fn wait_to_end(&mut self, now: Duration, next_look: Duration) -> Option<Duration> {
        let shared = self.shared;
        let is_report = |child: &Running| child.record.entry.role.0 == Role::REPORT;
        if let Some(at) = self.children.iter().position(is_report) {
            self.tell_to_end(at);
        }
        let end = self.ending.as_ref()?;
        let mut until: Option<Duration> = None;
        for Running {
            record,
            exited,
            told_to_end,
            overdue,
            ..
        } in &mut self.children
        {
            if *overdue || !(told_to_end.is_some() || record.is_awaited_at_the_end()) {
                continue;
            }
            let limit = match (record.entry.role.0.as_str(), *told_to_end) {
                (Role::SHELL, _) => end.shell_until,
                // It goes after the others, however long they take.
                (Role::REPORT, Some(told)) => told + self.end_wait,
                _ => end.until,
            };
            if now < limit {
                until = Some(until.map_or(limit, |until| until.min(limit)));
                continue;
            }
            // Only the last step of its end is missing.
            if *exited {
                continue;
            }
            *overdue = true;
            shared.log(
                Level::Warn,
                "proc.overdue",
                "The child has not ended in time with the program, so the guardian ends it.",
                record.fields(),
                None,
            );
            // A process that Windows takes down already cannot be ended once more: the call then fails with this number,
            // although the handle has every right. On a busy machine that lasts for seconds.
            if let Err(error) = (self.end_overdue)(&record.process)
                && error.os_error != ERROR_ACCESS_DENIED
            {
                shared.failed_call(call_error(error));
            }
        }
        self.let_go.retain_mut(|Left { place, tree, until }| {
            if tree.is_gone() {
                return false;
            }
            if now < *until {
                return true;
            }
            // Its job ends them now.
            log_left_running(shared, &self.plan[*place].0, tree.running());
            false
        });
        if !self.let_go.is_empty() {
            until = Some(now + LEFT_LOOK);
        }
        until.map(|until| until.min(next_look).saturating_sub(self.begun.elapsed()))
    }

    fn take(&mut self, event: Event) {
        match event {
            Event::AccessChecked(checked) => log_runtime_access(self.shared, &checked),
            Event::Created(place, created) => self.created(place, created),
            Event::Quit(source) => self.begin_to_end(source),
            Event::Ready(record) => {
                let Some(at) = self.child_of(&record) else {
                    return;
                };
                self.instances.released(self.children[at].place);
                self.tell_state(at);
                if self.ending.is_some() {
                    self.tell_to_end(at);
                }
            }
            Event::Linked(record) => {
                if let Some(at) = self.child_of(&record) {
                    self.tell_state(at);
                }
            }
            Event::Shown(record) => {
                if let Some(at) = self.child_of(&record)
                    && let Some(interface) = self.interface(self.children[at].place)
                {
                    interface.shown();
                }
            }
            Event::Windows(record, windows) => {
                if let Some(at) = self.child_of(&record)
                    && let Some(interface) = self.interface(self.children[at].place)
                {
                    interface.told(windows);
                }
            }
            Event::Pressed(pressed) => self.pressed(pressed),
            Event::StartAgain(instance, answer) => answer(self.start_audio_again(&instance)),
            Event::StopAnswered(record, id, stopped) => {
                // The next process counts its ids anew, so one whose end is finished answers nothing any more.
                if self.child_of(&record).is_some() && self.last_stop.answered(&id, stopped) {
                    let msg = "Audio has answered a Stop.";
                    let fields = json!({"stopped": stopped});
                    self.shared
                        .log(Level::Info, "stop.answered", msg, fields, None);
                }
            }
            Event::Exited(record) => {
                let Some(at) = self.child_of(&record) else {
                    return;
                };
                self.sound_ends_with(&record);
                let child = &mut self.children[at];
                child.exited = true;
                self.instances.released(child.place);
                // A dump that is written now needs a clone of the process in the same job, so then the last step of the end
                // does this.
                if !child.watched.as_ref().is_some_and(Watched::is_being_dumped)
                    && let Some(tree) = child.tree.take()
                {
                    let (place, record) = (child.place, child.record.clone());
                    let state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
                    let was_closed =
                        state.done && matches!(record.process.exit_code(), Ok(Some(0)));
                    drop(state);
                    self.take_what_is_left(place, &record, tree, !was_closed);
                }
            }
            Event::Ended(record, end) => {
                let Some(at) = self.child_of(&record) else {
                    return;
                };
                let child = &mut self.children[at];
                if child.watched.as_ref().is_some_and(Watched::is_being_dumped) {
                    child.ended = Some(*end);
                    return;
                }
                let child = self.children.remove(at);
                self.end(child, *end);
            }
            Event::Dumped(record) => {
                if let Some(at) = self.child_of(&record) {
                    self.dumped(at, Duration::ZERO);
                }
            }
        }
    }

    /// The interface, if this is its place in the plan.
    fn interface(&mut self, place: usize) -> Option<&mut Interface> {
        let interface = &mut self.reporting.as_mut()?.interface;
        (interface.place == place).then_some(interface)
    }

    /// `None` if the end of this process is finished, or its start failed. Its threads can still tell something then: a
    /// session can become ready while the end of its process is being finished.
    fn child_of(&self, record: &Arc<Record>) -> Option<usize> {
        self.children
            .iter()
            .position(|child| Arc::ptr_eq(&child.record, record))
    }

    /// Looks after the heartbeats of the children, their dumps and the error modes of all processes in the job, and writes
    /// down the panics that a child has outlived.
    fn look(&mut self) {
        let shared = self.shared;
        let say: Say<'_> =
            &|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code);
        let now = self.begun.elapsed();
        // `Instant` only grows, but a panic here would end the supervision.
        let elapsed = now.saturating_sub(mem::replace(&mut self.looked, now));
        let is_stopped = self.is_stopped;
        // Nothing is learned from a silence any more, and nothing is started for one that ends.
        let is_judged = self.ending.is_none();
        self.looks.fetch_add(1, Ordering::Relaxed);
        self.error_modes
            .look(self.job, self.outside.is_dumping(), say);
        if let Some(reporting) = &mut self.reporting {
            let mut children = self.children.iter();
            let report = children.find(|child| Some(child.place) == reporting.place);
            let watched = report.and_then(|child| child.watched.as_ref());
            reporting.look(elapsed, watched.is_some_and(Watched::is_loading));
        }
        for child in &mut self.children {
            let may_be_cloned = child.watched.as_ref().is_some_and(Watched::may_be_cloned);
            if let Some(tree) = &mut child.tree {
                tree.look(&child.record, may_be_cloned, say);
            }
        }
        // Before a new dump begins, whose time begins with this look.
        for at in (0..self.children.len()).rev() {
            self.dumped(at, elapsed);
        }
        for Running {
            place,
            record,
            child,
            watched,
            hangs,
            ..
        } in self.children.iter_mut().filter(|child| !child.exited)
        {
            if let Some(Reporting { interface, .. }) = &mut self.reporting
                && interface.place == *place
            {
                let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
                let beat = state.report_beat.take();
                drop(state);
                // As in the watch: one that is stuck in its own crash can beat, and a dump of its own may hold it.
                let beat = beat.filter(|_| !record.requests.has_crashed());
                let by_its_dump = watched.as_ref().is_some_and(Watched::is_held_by_its_dump);
                interface.look(elapsed, beat, || {
                    is_stopped(&record.process)
                        .filter(|why| *why == Stopped::Debugger || !by_its_dump)
                });
            }
            if is_judged
                && let Some(watched) = watched
                && watched.look(record, elapsed, || is_stopped(&record.process), say)
            {
                let (shared, dumped) = (shared.clone(), record.clone());
                let over = move || shared.tell(Event::Dumped(dumped));
                watched.dump(self.outside.start(record, over));
            }
            // It beat again before the loop ended it, so the records of its dumps cannot wait for an end that may come in
            // days. One that has ended gets them with its end.
            let ends = watched.as_ref().is_some_and(Watched::wants_end);
            if !ends && !hangs.is_empty() && record.process.is_running().unwrap_or(false) {
                let tail = child.last_log_lines();
                for hang in mem::take(hangs) {
                    let wanted = Some((&hang).into());
                    self.crashes.record(&record.who(), wanted, None, &tail, say);
                }
            }
            for request in record.requests.outlived(Instant::now()) {
                let tail = child.last_log_lines();
                let wanted = Some((&request).into());
                self.crashes.record(&record.who(), wanted, None, &tail, say);
            }
        }
        for at in 0..self.children.len() {
            self.end_hung(at, elapsed);
        }
        self.look_for_late_ends();
        self.name_creations(self.slow_creation);
    }

    /// A process whose end nobody has seen can still go, for example once the disk has answered it. Then the plan says what
    /// comes next, as after every other end (ADR-0039 item 3).
    fn look_for_late_ends(&mut self) {
        let mut gone = Vec::new();
        self.unseen
            .retain(|(place, record)| match record.process.exit_code() {
                Ok(Some(code)) => {
                    gone.push((*place, record.clone(), code));
                    false
                }
                _ => true,
            });
        for (place, record, code) in gone {
            let mut fields = record.fields();
            fields["exitCode"] = exit_code_text(code).into();
            fields["exitCodeName"] = exit_code_name(code).into();
            let msg = "The child whose end nobody had seen has gone.";
            self.shared.log(Level::Info, "proc.gone", msg, fields, None);
            self.sound_ends_with(&record);
            let state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
            let (done, ready, shown) = (state.done, state.ready, state.shown);
            drop(state);
            let end = restart::End::of(&record.entry.role, Some(code), done);
            let next = self.decide(place, &record.entry, &end, ready, None);
            self.report_end(place, &end, shown, None);
            // Its end was said when it was given up.
            let said = self.news.ended(place, None, next);
            self.tell(place, &said);
        }
    }

    /// Names each process once whose creation has lasted that long. Until it is created nothing else in the log tells of it.
    fn name_creations(&mut self, lasted: Duration) {
        let now = self.begun.elapsed();
        for creation in &mut self.creations {
            let elapsed = now.saturating_sub(creation.since);
            if creation.named || elapsed < lasted {
                continue;
            }
            creation.named = true;
            let entry = &self.plan[creation.place].0;
            let msg = "The process of the child has not been created yet.";
            let fields = json!({"role": entry.role, "instance": entry.instance, "elapsedMs": elapsed.as_millis() as u64});
            self.shared
                .log(Level::Warn, "proc.creationDelayed", msg, fields, None);
        }
    }

    /// Ends a child that the watch wants ended once no dump of it is written any more, and gives up waiting for one that
    /// does not go (docs/dev/guardian.md, "A child that hangs").
    fn end_hung(&mut self, at: usize, elapsed: Duration) {
        let child = &mut self.children[at];
        if child.exited || child.given_up {
            return;
        }
        if let Some(spent) = &mut child.ending {
            // As for every silence, only time in which the loop itself ran counts.
            if elapsed <= LATE {
                *spent += elapsed;
            }
            if *spent >= self.not_ending {
                self.give_up(at);
            }
            return;
        }
        let Some(watched) = &mut child.watched else {
            return;
        };
        // The dump server would lose the dump of its crash, or the process the code with which it ends after its dump.
        let requests = &child.record.requests;
        if !watched.wants_end() || watched.is_being_dumped() || requests.is_waiting(Instant::now())
        {
            return;
        }
        // Somebody looks at it in a debugger, or holds it: it waits for that and then has half its limit to beat, and a beat
        // meanwhile saves it. A dump of its own that holds it is no reason to wait.
        if !watched.may_end((self.is_stopped)(&child.record.process), elapsed) {
            return;
        }
        let record = child.record.clone();
        // Under the lock under which its goodbye is noted: either it has said goodbye, or its end is marked as that of a hang.
        let state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.done || !record.process.is_running().unwrap_or(true) {
            return;
        }
        let ended = (self.end_hung)(&record.process);
        child.ended_by_watch = ended.is_ok();
        child.ending = Some(Duration::ZERO);
        drop(state);
        // A process that ended by itself just before cannot be ended any more, and that is no failure.
        if let Err(error) = ended
            && record.process.is_running().unwrap_or(true)
        {
            // It may run on. Then it is given up after the same time as one that does not go.
            self.shared.failed_call(call_error(error));
        }
    }

    /// Gives up a process that the guardian tried to end and that has not gone. Nothing starts in its place, and each look
    /// asks whether it has gone after all.
    fn give_up(&mut self, at: usize) {
        let child = &mut self.children[at];
        child.given_up = true;
        let error = not_ending_error(&child.record);
        let mut fields = child.record.fields();
        fields["error"] = json!(error);
        self.shared.log(
            Level::Error,
            "proc.notEnding",
            "The child did not end in time after the guardian tried to end it. Nothing starts in its place until it has gone.",
            fields,
            Some(&error.code),
        );
        // Its waiter reports an end without a code now.
        if let Err(error) = child.child.give_up() {
            self.shared.failed_call(call_error(error));
        }
    }

    /// Takes what became of the dump of a child, if it is over, and finishes an end that waited for it. A child that runs on
    /// gets the record of the dump now, and one that has ended with its end.
    fn dumped(&mut self, at: usize, elapsed: Duration) {
        let shared = self.shared;
        let say: Say<'_> =
            &|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code);
        let child = &mut self.children[at];
        let Some(watched) = &mut child.watched else {
            return;
        };
        let Some(hang) = watched.dumped(&child.record, elapsed, &self.outside, say) else {
            return;
        };
        // One that is to be ended gets the record of its dump with its end.
        if child.exited || !child.record.process.is_running().unwrap_or(true) || watched.wants_end()
        {
            child.hangs.push(hang);
        } else {
            let tail = child.child.last_log_lines();
            let wanted = Some((&hang).into());
            self.crashes
                .record(&child.record.who(), wanted, None, &tail, say);
        }
        if let Some(end) = child.ended.take() {
            let child = self.children.remove(at);
            self.end(child, end);
        }
    }

    /// Takes over the processes that a shell left running when it ended. `end`: they are ended, because they can hold what the
    /// next start needs for itself, such as the data folder of the web engine, and nobody uses them any more. Otherwise they
    /// get time to end by themselves, which a sign-out does not give.
    fn take_what_is_left(&mut self, place: usize, shell: &Record, mut tree: Tree, end: bool) {
        let shared = self.shared;
        let say: Say<'_> =
            &|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code);
        // What has ended before this comes into the log now, and what runs is held, so that its end can be seen.
        tree.look(shell, false, say);
        if !end {
            let wait = match (self.signs_out)() {
                true => Duration::ZERO,
                false => self.engine_wait,
            };
            self.let_go.push(Left {
                place,
                tree,
                until: self.begun.elapsed() + wait,
            });
            return;
        }
        // One that was given up still runs in its job.
        let mut running = tree.running();
        running.retain(|process| process["pid"] != shell.process.pid());
        log_left_running(shared, &shell.entry, running);
        if let Err(error) = (self.end_left)(&tree.job) {
            shared.failed_call(call_error(error));
        }
        self.left.push(Left {
            place,
            tree,
            until: self.begun.elapsed() + self.left_wait,
        });
    }

    /// Holds back the next start of a shell while a process of its last one still runs, but not for ever. The loop goes on
    /// meanwhile.
    fn wait_for_what_is_left(&mut self, now: Duration) {
        self.left.retain_mut(|Left { place, tree, until }| {
            if tree.is_gone() {
                return false;
            }
            // A shell that was given up is one of them itself. The next start waits for that, however long it takes.
            if self.unseen.iter().any(|(unseen, _)| unseen == place) {
                *until = now + self.left_wait;
                return true;
            }
            if now < *until {
                self.instances.postpone(*place, now + LEFT_LOOK);
                return true;
            }
            let entry = &self.plan[*place].0;
            self.shared.log(
                Level::Warn,
                "job.notEmpty",
                "Processes that a shell left running have not ended in time. No start waits for them any longer.",
                json!({"role": entry.role, "instance": entry.instance, "processes": tree.running()}),
                None,
            );
            false
        });
    }

    fn not_ready_in_time(&self, place: usize) {
        if let Some(child) = self.children.iter().find(|child| child.place == place) {
            child.record.not_ready_in_time(self.shared);
        }
    }

    /// A core that has just become ready and a shell that has just been linked hear the state of the other instances, and
    /// from then on what becomes of them, as far as it is for them (docs/dev/guardian.md, "What core hears").
    fn tell_state(&mut self, at: usize) {
        let child = &self.children[at];
        if child.told {
            return;
        }
        // A child without a link to the guardian hears nothing. That of a shell can come after its readiness.
        let Some(link) = child.record.link() else {
            return;
        };
        let state = self.news.state(child.place);
        send(self.shared, &child.record, &link, &state);
        self.children[at].told = true;
    }

    fn tell(&self, place: usize, messages: &[Message]) {
        tell(self.shared, &self.children, place, messages);
    }

    /// Begins a start. The rest of it happens on its thread, which hands the process to [`Self::created`].
    fn start(&mut self, place: usize) {
        let (entry, exe) = self.plan[place].clone();
        let (options, shared) = (self.options, self.shared);
        let parent = exe.parent().expect("checked before the first start");
        let channel = self
            .channel
            .and_then(|channel| Some((channel.socket()?, channel.uptime())));
        let (socket, uptime) = channel.unzip();
        let environment = child_environment(options, &entry, parent, shared.diag, socket);
        let spec = Spawn {
            args: entry.args.iter().map(Into::into).collect(),
            current_dir: options.app_root.clone(),
            environment,
            log_dir: options.app_root.join("logs"),
            events_on_stdout: entry.stdout == Stdout::JsonLines,
            role: entry.role.0.clone(),
            instance: entry.instance.clone(),
            run: options.run.to_string(),
            exe,
        };
        self.instances.creating(place);
        let now = self.begun.elapsed();
        if let Some(interface) = self.interface(place) {
            interface.starting(now);
        }
        let started = (self.start_thread)(Start {
            place,
            entry,
            spec,
            server: uptime,
            job: self.job.clone(),
            shared: shared.clone(),
            create: self.create.clone(),
            wait: self.wait,
        });
        match started {
            Ok(()) => self.creations.push(Creation {
                place,
                since: self.begun.elapsed(),
                named: false,
            }),
            Err(error) => self.not_started(place, &os_error("start waiter thread", &error)),
        }
    }

    /// Lets the process of a start run, which only this does, or finishes a start that failed.
    fn created(&mut self, place: usize, created: utai_supervise::Result<Box<Created>>) {
        self.creations.retain(|creation| creation.place != place);
        if self.ending.is_some() {
            // The process ends here, and never runs.
            return;
        }
        let Created {
            record,
            child,
            suspended,
            tree,
        } = match created {
            Ok(created) => *created,
            Err(error) => return self.not_started(place, &error),
        };
        let shared = self.shared;
        let mut fields = record.fields();
        fields["crashChannel"] = record.server.is_some().into();
        if let Some(interface) = self.interface(place) {
            let _ = record.windows_before.set(interface.windows().clone());
        }
        // Before the process runs, so that its first word on the pipe finds its identity held.
        let mut records = shared
            .records
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        records.push(record.clone());
        let msg = "The child process started.";
        shared.log(Level::Info, "proc.started", msg, fields, None);
        drop(records);
        if let Err(error) = (self.let_run)(suspended) {
            record.set_ended();
            shared.forget(&record);
            return self.not_started(place, &error);
        }
        let entry = &record.entry;
        let limit = Duration::from_millis(entry.ready_timeout_ms);
        self.instances.started(place, self.begun.elapsed() + limit);
        if !entry.connects {
            record.ready(shared);
        }
        let watched = entry.connects.then(|| Watched::new(entry));
        let started = self.news.started(place, record.started());
        self.children.push(Running {
            place,
            record,
            child,
            tree,
            exited: false,
            watched,
            hangs: Vec::new(),
            ended: None,
            ended_by_watch: false,
            ending: None,
            given_up: false,
            told: false,
            told_to_end: None,
            overdue: false,
        });
        self.tell(place, &started);
    }

    fn not_started(&mut self, place: usize, error: &utai_supervise::Error) {
        let entry = self.plan[place].0.clone();
        self.shared.log(Level::Error,"proc.startFailed","The child could not be started.",json!({"role":entry.role,"instance":entry.instance,"call":error.call,"os_error":error.os_error,"detail":error.to_string()}),Some(ErrorCode::ProcStartFailed.as_str()));
        let own = Some(start_error(&entry, error));
        let end = restart::End::StartFailed;
        let next = self.decide(place, &entry, &end, false, own.clone());
        self.report_end(place, &end, false, own);
        let said = self.news.ended(place, None, next);
        self.tell(place, &said);
    }

    /// Decides whether an instance that ended or could not start is started again, and says so. `ready`: whether it was
    /// ready before that. `own`: what this end or failed start is to the user, if that says more than that the instance
    /// stays off. Returns what core hears of it.
    fn decide(
        &mut self,
        place: usize,
        entry: &Entry,
        end: &restart::End,
        ready: bool,
        own: Option<ErrorObject>,
    ) -> Next {
        // Windows ends the processes one after the other then, and a shell may not come to its goodbye.
        if self.ending.is_none() && (self.signs_out)() {
            self.begin_to_end("sessionEnd");
        }
        if self.ending.is_some() {
            return Next::Stay(None);
        }
        let decision = self
            .instances
            .ended(place, entry.restart, end, ready, self.begun.elapsed());
        let mut fields = json!({"role": entry.role, "instance": entry.instance});
        match decision {
            Decision::Again {
                attempt,
                remaining,
                wait,
            } => {
                let backoff_ms = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX);
                fields["attempt"] = attempt.into();
                fields["budgetRemaining"] = remaining.into();
                fields["backoffMs"] = backoff_ms.into();
                let msg = "The child is started again.";
                self.shared
                    .log(Level::Info, "proc.restarting", msg, fields, None);
                if let Some(interface) = self.interface(place) {
                    interface.restarts(attempt);
                }
                Next::Again(ProcRestarting {
                    role: entry.role.clone(),
                    instance: entry.instance.clone(),
                    attempt,
                    budget_remaining: remaining,
                    backoff_ms,
                })
            }
            Decision::Stay(why) => {
                let off = || own.unwrap_or_else(|| stays_off_error(entry));
                let (level, error) = match why {
                    // Under `never` no line says that it stays off. Core hears it, unless it exited cleanly.
                    Why::Policy => return Next::Stay((!end.is_clean()).then(off)),
                    Why::Spent => (Level::Error, Some(spent_error(entry))),
                    Why::NeverReady => {
                        let starts = self.instances.never_ready(place);
                        (Level::Error, Some(never_ready_error(entry, starts)))
                    }
                    Why::Refused | Why::Unknown => (Level::Error, Some(off())),
                    Why::Clean => (Level::Info, None),
                };
                fields["reason"] = why.name().into();
                let code = error.as_ref().map(|error| error.code.clone());
                if let Some(error) = &error {
                    fields["error"] = json!(error);
                }
                let msg = "The child is not started again.";
                self.shared
                    .log(level, "proc.notRestarted", msg, fields, code.as_deref());
                Next::Stay(error)
            }
        }
    }

    /// Finishes one end: its class, its records in the crash folder, its line in the log, whether it starts again and what
    /// becomes of the processes below a shell, in this order.
    fn end(&mut self, running: Running, end: Ended) {
        let Running {
            place,
            record,
            tree,
            watched,
            hangs,
            ended_by_watch,
            given_up,
            ..
        } = running;
        let shared = self.shared;
        let Ended {
            report,
            served,
            requests,
        } = end;
        let ready = record.set_ended();
        let (exit_code, class, log_tail) = match &report {
            Ok(report) => (
                Some(report.exit_code),
                Some(report.end_class.clone()),
                &report.last_log_lines,
            ),
            Err(failure) => (
                failure.exit_code,
                failure.end_class.clone(),
                &failure.last_log_lines,
            ),
        };
        // The end of a process that comes at the same time as the give-up still counts.
        let given_up = given_up && exit_code.is_none();
        // The first class that fits: a process that is stuck in its own crash keeps that class in the crash records.
        let class = match exit_code {
            Some(code) if ended_by_watch && code == HANG_TERMINATED_EXIT as u32 => {
                Some(EndClass::Hang)
            }
            _ => class,
        };
        // The guardian has tried to end a process that it gave up. If that end failed, it tries once more.
        if exit_code.is_none()
            && !(given_up && ended_by_watch)
            && record.process.is_running().unwrap_or(true)
            && let Err(error) = record.process.terminate(1)
        {
            // Its waiter failed or no longer waits, which the line below says. It may run on until a look finds it gone.
            shared.failed_call(call_error(error));
        }
        let say: Say<'_> =
            &|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code);
        let end = End {
            exit_code,
            class,
            served,
        };
        let Ending {
            class,
            dump_path,
            no_dump_reason,
        } = self
            .crashes
            .ended(&record.who(), end, &requests, &hangs, log_tail, say);
        let mut fields = record.fields();
        if let Some(code) = exit_code {
            fields["exitCode"] = exit_code_text(code).into();
            fields["exitCodeName"] = exit_code_name(code).into();
        }
        let done = class == Some(EndClass::CleanExit);
        if let Some(class) = class {
            fields["endClass"] = json!(class);
        }
        if let Some(path) = dump_path {
            fields["dumpPath"] = json!(path);
        }
        if let Some(reason) = no_dump_reason {
            fields["noDumpReason"] = reason.name().into();
        }
        if let Some(watched) = watched {
            fields["longestSilenceMs"] = watched.longest_silence();
        }
        fields["lastLogLines"] = json!(log_tail);
        let mut output_error = None;
        let (level, msg, error) = match report {
            Ok(report) => {
                fields["stdioLogPath"] = json!(report.stdio_log_path);
                output_error = report.output_error;
                (Level::Info, "The child process ended.", None)
            }
            // Nothing failed in the guardian: the process did not go.
            Err(failure) if given_up => {
                if let Some(path) = failure.stdio_log_path {
                    fields["stdioLogPath"] = json!(path);
                }
                let msg = "The guardian has given up the child, which has not gone yet.";
                (Level::Error, msg, Some(not_ending_error(&record)))
            }
            Err(failure) => {
                shared.failed.store(true, Ordering::Release);
                if let Some(path) = failure.stdio_log_path {
                    fields["stdioLogPath"] = json!(path);
                }
                let msg = "The child waiter failed.";
                (Level::Error, msg, Some(call_error(failure.error)))
            }
        };
        // What core hears has the fields of the line, and those that the contract does not have are left out. The error of
        // the line is not among them: what core hears of an end carries only the error of what comes of it (below).
        let ended = match serde_json::from_value::<ProcEnded>(fields.clone()) {
            Ok(ended) => Some(ended),
            Err(error) => {
                shared.failed_call(utai_ipc::malformed("guardian", error.to_string()));
                None
            }
        };
        let code = error.as_ref().map(|error| error.code.clone());
        if let Some(error) = error {
            fields["error"] = json!(error);
        }
        shared.log(level, "proc.ended", msg, fields, code.as_deref());
        if let Some(error) = output_error {
            shared.failed_call(call_error(error));
        }
        shared.forget(&record);
        let end = restart::End::of(&record.entry.role, exit_code, done);
        if exit_code.is_none() {
            self.unseen.push((place, record.clone()));
        }
        // One that nobody saw end stays off for that reason, whatever its plan entry says, until its process has gone.
        let own = exit_code.is_none().then(|| not_ending_error(&record));
        let next = self.decide(place, &record.entry, &end, ready, own);
        let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (shown, refusal) = (state.shown, state.refusal.take());
        drop(state);
        self.report_end(place, &end, shown, refusal);
        if let Some(tree) = tree {
            // The dump of a hang needed it until now, or its waiter has failed.
            self.take_what_is_left(place, &record, tree, !end.is_clean());
        }
        let said = self.news.ended(place, ended, next);
        self.tell(place, &said);
    }
}

/// What a process is to the user that nobody saw end: it did not go in time after the guardian tried to end it, or its
/// waiter failed.
fn not_ending_error(record: &Record) -> ErrorObject {
    error(
        ErrorCode::ProcNotEnding,
        json!({"component": record.entry.role}),
        "The guardian has not seen the end of the process, which may still run.",
    )
}

/// What a start that failed is to the user.
fn start_error(entry: &Entry, failed: &utai_supervise::Error) -> ErrorObject {
    let params = json!({"role": entry.role, "call": failed.call, "os_error": failed.os_error});
    error(ErrorCode::ProcStartFailed, params, failed.to_string())
}

/// What an instance that is not started again is to the user when nothing says more.
fn stays_off_error(entry: &Entry) -> ErrorObject {
    let params = json!({"component": entry.role});
    let detail = "The child ended other than cleanly and is not started again.";
    error(ErrorCode::ProcStaysOff, params, detail)
}

/// What an instance whose restarts are used up is to the user.
fn spent_error(entry: &Entry) -> ErrorObject {
    let params = json!({"component": entry.role, "restarts": RESTART_MAX, "minutes": RESTART_WINDOW_SEC / 60});
    let detail =
        "The child ended again after it had been started again as often as the budget allows.";
    error(ErrorCode::ProcRestartBudgetSpent, params, detail)
}

/// What an instance that never became ready in this many starts is to the user.
fn never_ready_error(entry: &Entry, starts: u64) -> ErrorObject {
    let params = json!({"component": entry.role, "starts": starts});
    let detail = "Every one of its last starts failed or ended before the child was ready.";
    error(ErrorCode::ProcNeverReady, params, detail)
}

/// Tells every child that has heard the state what became of the instance at this place. One that is linked but has not
/// heard the state yet hears nothing, because the state that it hears next already has it.
fn tell(shared: &Shared, children: &[Running], place: usize, messages: &[Message]) {
    if messages.is_empty() {
        return;
    }
    for child in children {
        if child.told
            && child.place != place
            && let Some(link) = child.record.link()
        {
            send(shared, &child.record, &link, messages);
        }
    }
}

/// Sends a child those of these messages that are for it, and writes one line for each that cannot be sent.
fn send(shared: &Shared, child: &Record, link: &utai_ipc::Sender, messages: &[Message]) {
    let role = &child.entry.role.0;
    for message in messages.iter().filter(|message| message.is_for(role)) {
        if let Err(error) = message.send(link) {
            let (role, instance) = message.about();
            let about = json!({"role": role, "instance": instance});
            not_sent(shared, child, message.method(), Some(about), error);
        }
    }
}

/// Logs that a notification to a child could not be sent. `about`: the instance that it is about.
fn not_sent(
    shared: &Shared,
    child: &Record,
    method: &str,
    about: Option<Value>,
    error: utai_ipc::SendError,
) {
    let mut fields = child.fields();
    fields["method"] = method.into();
    if let Some(about) = about {
        fields["about"] = about;
    }
    let code = match error {
        utai_ipc::SendError::Error(error) => {
            let code = error.code.clone();
            fields["error"] = json!(error);
            Some(code)
        }
        utai_ipc::SendError::NoRoom => {
            fields["reason"] = "noRoom".into();
            None
        }
        utai_ipc::SendError::Closed => {
            fields["reason"] = "closed".into();
            None
        }
    };
    let msg = "A notification to a child could not be sent.";
    shared.log(
        Level::Warn,
        "session.notifyFailed",
        msg,
        fields,
        code.as_deref(),
    );
}

/// Names the processes that a shell left running, right before they are ended.
fn log_left_running(shared: &Shared, shell: &Entry, running: Vec<Value>) {
    if !running.is_empty() {
        shared.log(
            Level::Info,
            "job.leftRunning",
            "These processes of the shell still run, and the guardian ends them now.",
            json!({"role": shell.role, "instance": shell.instance, "processes": running}),
            None,
        );
    }
}

/// What the waiter of a child found out about its end.
pub struct Ended {
    report: Result<EndReport, Box<EndFailure>>,
    /// Whether the process could reach the dump server around its end.
    served: bool,
    requests: Vec<Request>,
}

/// A process that has been created and has not run yet. If this is dropped, it ends and never runs.
pub struct Created {
    record: Arc<Record>,
    child: Arc<Child>,
    suspended: Suspended,
    /// The job of a shell.
    tree: Option<Tree>,
}

/// One start of a child, as its thread, the waiter, gets it.
struct Start {
    place: usize,
    entry: Entry,
    spec: Spawn,
    /// The dump server of which the child is told.
    server: Option<Arc<Uptime>>,
    job: Arc<Job>,
    shared: Arc<Shared>,
    create: Create,
    wait: Wait,
}

/// Starts the thread of a start. A test can take another one, and so for the next three.
type StartThread = fn(Start) -> io::Result<()>;
/// Creates the process of a child.
type Create = Arc<
    dyn Fn(&Job, &Spawn, Option<&Job>) -> utai_supervise::Result<(Child, Suspended)> + Send + Sync,
>;
/// Lets the process of a child run. If it does not, the process ends and never runs.
type LetRun = fn(Suspended) -> utai_supervise::Result<()>;
/// Waits for the end of a child.
type Wait = fn(&Child, &Arc<Record>, &Shared) -> Ended;

impl Start {
    /// Windows can read the whole program before it has created the process, which takes minutes from a slow drive, and the
    /// folder of the web engine is a walk over many files. The loop waits for neither.
    fn on_a_thread(self) -> io::Result<()> {
        let waiter = thread::Builder::new().name("child waiter".into());
        waiter.spawn(move || self.run()).map(drop)
    }

    /// The loop hears of the process and of its end in any case, also when this panics. Telling it is the last thing that
    /// this does, so nobody needs to wait for its thread. It writes nothing into the log, so that no line can follow the last
    /// one of the guardian.
    fn run(self) {
        let Self {
            place,
            entry,
            spec,
            server,
            job,
            shared,
            create,
            wait,
        } = self;
        let created = catch_unwind(AssertUnwindSafe(|| {
            let mut tree = None;
            if entry.role.0 == Role::SHELL {
                if let Some(checked) = check_runtime_access(&spec.exe) {
                    shared.tell(Event::AccessChecked(checked));
                }
                tree = Some(Tree::new()?);
            }
            let (child, suspended) = create(&job, &spec, tree.as_ref().map(|tree| &tree.job))?;
            let child = Arc::new(child);
            Ok(Box::new(Created {
                record: Arc::new(Record::new(entry, child.process.clone(), server)),
                child,
                suspended,
                tree,
            }))
        }));
        let panicked = |_| Err(os_error("create child", &io::Error::other("it panicked")));
        let created = created.unwrap_or_else(panicked);
        let waits = created.as_ref().ok();
        let waits = waits.map(|created| (created.child.clone(), created.record.clone()));
        // Once the loop has ended, nobody takes the process, and it ends in here.
        shared.tell(Event::Created(place, created));
        let Some((child, record)) = waits else {
            return;
        };
        let waited = catch_unwind(AssertUnwindSafe(|| wait(&child, &record, &shared)));
        let ended = waited.unwrap_or_else(|_| {
            let error = os_error("child waiter", &io::Error::other("it panicked"));
            Ended {
                report: child.report(Err(error), |_| false),
                served: false,
                // What the server has already taken gets its record. Only a dump that is being named is still
                // waited for, so that its name and the record agree; the naming does not need the loop.
                requests: record.requests.take(Instant::now()),
            }
        });
        shared.tell(Event::Ended(record, Box::new(ended)));
    }
}

/// Waits for the end of one child and for what comes after it. It writes nothing into the log, so that the lines of an
/// end stand together.
fn wait_for_end(child: &Child, record: &Arc<Record>, shared: &Shared) -> Ended {
    let exit = child.wait_exit();
    let served = record
        .server
        .as_ref()
        .is_some_and(|server| server.served(Instant::now()));
    // Whether a shell that exited with 0 was closed or has failed is known only once everything that it said has been read.
    // The loop acts on that before the output has come to an end, which a process below the shell can hold open.
    if exit == Ok(0) && record.entry.role.0 == Role::SHELL {
        record.session_done(Instant::now() + DRAIN_GRACE);
    }
    // A wait that failed says nothing about the process, which may run on until its end is finished.
    if exit.is_ok() {
        shared.tell(Event::Exited(record.clone()));
    }
    let report = child.report(exit, |deadline| record.session_done(deadline));
    // The server finishes a dump before the process ends, unless something else ended the process meanwhile.
    let requests = record.requests.take(Instant::now() + DRAIN_GRACE);
    Ended {
        report,
        served,
        requests,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use utai_crash_format::{Announcement, Trigger, filetime};
    /// A log in a new folder of its own, with this limit for one file.
    fn shared(limit: u64) -> (PathBuf, utai_ipc::RunId, Arc<Shared>) {
        let run = utai_ipc::RunId::generate().unwrap();
        let folder = std::env::temp_dir().join(format!("guardian-log-test-{run}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test-owned"), b"utai-guardian").unwrap();
        let log = Logger::with_limit(&folder, "guardian", "guardian", run.as_str(), limit).unwrap();
        (folder, run, Arc::new(Shared::new(log, false)))
    }
    /// An error of Windows. Its `Debug` form, which a panic takes, has the text of the system.
    fn denied() -> io::Result<()> {
        Err(io::Error::from_raw_os_error(5))
    }
    #[test]
    fn a_panic_of_any_thread_is_in_the_log() {
        let (folder, _, shared) = shared(LOG_ROTATION_BYTES);
        report_panics(&shared);
        let ended = thread::Builder::new()
            .name("test thread".into())
            // The message of Windows would come in the language of the user.
            .spawn(|| denied().expect("the test panicked"))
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
        assert_eq!(
            line["f"]["message"],
            "the test panicked: Os { code: 5, kind: PermissionDenied }"
        );
        assert_eq!(line["f"]["dump"], "noChannel");
        let location = line["f"]["location"].as_str().unwrap();
        assert!(location.contains("runtime.rs:"), "{location}");
        drop(shared);
        let _ = fs::remove_dir_all(folder);
    }
    #[test]
    fn a_start_that_lacks_something_is_a_warning() {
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
        let mut shutdown = ShutdownLevel::now();
        log_shutdown_level(&shared.log, shutdown);
        shutdown.os_error = Some(5);
        log_shutdown_level(&shared.log, shutdown);
        let text = fs::read_to_string(shared.log.current_path().unwrap()).unwrap();
        let lines: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect();
        for event in ["crash.capture", "shutdown.level"] {
            let levels: Vec<_> = lines
                .iter()
                .filter(|line| line["evt"] == event)
                .map(|line| &line["lvl"])
                .collect();
            assert_eq!(levels, ["info", "warn"], "{event}");
        }
        drop(shared);
        let _ = fs::remove_dir_all(folder);
    }
    /// A sweep that skipped a file, one that could not list the folder and one in a folder that is a link are warnings;
    /// the start goes on in each.
    #[test]
    fn a_sweep_that_skipped_could_not_list_or_met_a_link_is_a_warning() {
        let (folder, _, shared) = shared(LOG_ROTATION_BYTES);
        let swept = utai_log::files::Swept {
            kept_runs: 3,
            skipped: vec![("core.01234567.0.jsonl".into(), 5), ("x".into(), 1)],
            ..Default::default()
        };
        log_swept(&shared, Ok(swept), 7);
        sweep_logs(&shared, &folder.join("not there"));
        use std::os::windows::process::CommandExt;
        let link = folder.with_extension("link");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &folder])
            // With a console of its own, so that a Ctrl+C in that of the tests cannot end it.
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        sweep_logs(&shared, &link);
        fs::remove_dir(&link).unwrap();
        let text = fs::read_to_string(shared.log.current_path().unwrap()).unwrap();
        let lines: Vec<_> = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|line| line["evt"] == "logs.swept")
            .collect();
        assert_eq!(lines.len(), 3, "{text}");
        let skipped = &lines[0];
        assert_eq!(skipped["lvl"], "warn", "{skipped}");
        assert_eq!(skipped["f"]["skipped"], 2, "{skipped}");
        assert_eq!(skipped["f"]["keptRuns"], 3, "{skipped}");
        let first = json!({"name": "core.01234567.0.jsonl", "osError": 5});
        assert_eq!(skipped["f"]["firstSkipped"], first, "{skipped}");
        let listing = &lines[1];
        assert_eq!(listing["lvl"], "warn", "{listing}");
        assert_eq!(listing["f"]["osError"], 3, "{listing}");
        assert!(listing["f"]["deletedRuns"].is_null(), "{listing}");
        let linked = &lines[2];
        assert_eq!(linked["lvl"], "warn", "{linked}");
        assert_eq!(linked["f"]["folderIsLink"], true, "{linked}");
        assert!(linked["f"]["deletedRuns"].is_null(), "{linked}");
        drop(shared);
        let _ = fs::remove_dir_all(folder);
    }
    /// Asks until there is an answer.
    fn until<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + LONG;
        loop {
            if let Some(answer) = ask() {
                return answer;
            }
            assert!(Instant::now() < deadline, "{what}");
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn a_child_without_a_waiter_is_ended_and_the_others_live_on() {
        static STARTED: Mutex<Vec<Arc<Record>>> = Mutex::new(Vec::new());
        let hooks = Hooks {
            start_thread: |start| match start.entry.instance.as_str() {
                "refused" => Err(io::Error::from_raw_os_error(8)),
                _ => start.on_a_thread(),
            },
            wait: |child, record, shared| {
                STARTED.lock().unwrap().push(record.clone());
                if record.entry.instance == "broken" {
                    // The dump server has accepted a request of it, whose dump never came.
                    crashed(record);
                    panic!("the test panicked");
                }
                wait_for_end(child, record, shared)
            },
            ..Hooks::default()
        };
        let (folder, run, shared) = shared(LOG_ROTATION_BYTES);
        fs::create_dir(folder.join("logs")).unwrap();
        fs::create_dir_all(folder.join("data").join("temp")).unwrap();
        // This test program again: in a test that only waits, and without any test.
        let waits = ["--exact", "crash::tests::waits_as_a_child", "--ignored"];
        let exe = std::env::current_exe().unwrap();
        let plan = ["first", "refused", "broken", "last"]
            .map(|instance| {
                let args = if instance == "last" {
                    &["--exact", "no test"][..]
                } else {
                    &waits
                };
                // The broken one would become ready only through its link, which it never makes.
                let connects = instance == "broken";
                let entry = json!({"role": "test", "instance": instance, "exe": exe, "args": args, "connects": connects});
                (serde_json::from_value(entry).unwrap(), exe.clone())
            })
            .into();
        let options = Options {
            plan: None,
            app_root: folder.clone(),
            run,
        };
        let supervising = thread::spawn({
            let shared = shared.clone();
            move || supervise(&options, &shared, plan, hooks)
        });
        let about = |event: &str, instance: &str| {
            let text = fs::read_to_string(shared.log.current_path().unwrap()).unwrap();
            text.split_inclusive('\n')
                .filter(|line| line.ends_with('\n'))
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|line| line["evt"] == event && line["f"]["instance"] == instance)
        };
        let last = until("no end of the last child", || about("proc.ended", "last"));
        assert_eq!(last["f"]["exitCode"], "0x00000000");

        let refused = about("proc.startFailed", "refused").unwrap();
        assert_eq!(refused["f"]["call"], "start waiter thread");
        assert_eq!(refused["f"]["os_error"], 8);
        // It has no process at all.
        for event in ["proc.started", "proc.ended"] {
            assert_eq!(about(event, "refused"), None, "{event}");
        }
        let broken = until("no end of the broken child", || {
            about("proc.ended", "broken")
        });
        assert_eq!(broken["lvl"], "error");
        assert_eq!(broken["f"]["error"]["params"]["call"], "child waiter");
        assert_eq!(broken["f"].get("exitCode"), None);
        // It crashed, and still an end without a code has no class.
        assert_eq!(broken["f"].get("endClass"), None);
        let started = std::mem::take(&mut *STARTED.lock().unwrap());
        assert_eq!(started.len(), 3);
        let unwatched = started
            .iter()
            .find(|record| record.entry.instance == "broken");
        let deadline = Instant::now() + LONG;
        assert!(unwatched.unwrap().process.wait_until(deadline).unwrap());
        // Its waiter panicked, and still the request that it had is in a record.
        let crash = folder.join("logs").join("crash");
        let records: Vec<_> = fs::read_dir(crash)
            .unwrap()
            .map(|file| file.unwrap().path())
            .filter(|path| path.extension().is_some_and(|suffix| suffix == "json"))
            .map(|path| serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap())
            .collect();
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0]["instance"], "broken");
        assert_eq!(records[0]["trigger"], "crashHandler");

        // Only the one that still runs is known, and the loop goes on for it.
        let first = until("another child is still known", || {
            let records = shared.records.lock().unwrap();
            (records.len() == 1).then(|| records[0].clone())
        });
        assert_eq!(first.entry.instance, "first");
        assert!(first.process.is_running().unwrap());
        assert!(!supervising.is_finished());
        first.process.terminate(7).unwrap();
        until("the loop did not end", || {
            supervising.is_finished().then_some(())
        });
        assert_eq!(supervising.join().unwrap(), Ok(()));
        let first = about("proc.ended", "first").unwrap();
        assert_eq!(first["f"]["exitCode"], "0x00000007");
        // A waiter failed, and a start that failed alone is none of these.
        assert!(shared.failed.load(Ordering::Acquire));
        assert!(shared.records.lock().unwrap().is_empty());
        // What a late session says changes nothing once the end is written: the broken one was never ready, and the others
        // were.
        for record in &started {
            record.ready(&shared);
            record.not_ready_in_time(&shared);
        }
        assert_eq!(about("proc.ready", "broken"), None);
        for instance in ["first", "broken", "last"] {
            assert_eq!(about("proc.readyTimeout", instance), None, "{instance}");
        }
        drop((started, shared));
        let _ = fs::remove_dir_all(folder);
    }

    const LONG: Duration = Duration::from_secs(60);

    /// For a test that says nothing about how long Windows takes to create a process or to let it go.
    fn patient() -> Hooks {
        Hooks {
            slow_creation: LONG,
            not_ending: LONG,
            ..Hooks::default()
        }
    }

    /// In the folder of the profile: this test program is in deps, or in build/<package>/<hash>/out.
    fn test_child() -> PathBuf {
        let this = std::env::current_exe().unwrap();
        let folder_of = |name| {
            this.ancestors()
                .find(|folder| folder.file_name() == Some(name))
        };
        let deps = folder_of("deps".as_ref()).and_then(Path::parent);
        let build = || folder_of("build".as_ref()).and_then(Path::parent);
        let exe = deps.or_else(build).unwrap().join("test-child.exe");
        assert!(exe.is_file(), "run cargo build -p utai-test-child");
        exe
    }

    /// A child of test-child that the loop supervises and that does what the test writes into its file of commands.
    struct Supervised {
        folder: PathBuf,
        shared: Arc<Shared>,
        commands: PathBuf,
        supervising: thread::JoinHandle<Result<(), ErrorObject>>,
    }
    impl Supervised {
        /// `commands` are there from the start.
        fn start(hooks: Hooks, commands: &str) -> Self {
            Self::with(hooks, commands, json!({}))
        }
        /// `more` are fields of its plan entry.
        fn with(hooks: Hooks, commands: &str, more: Value) -> Self {
            Self::before(hooks, commands, more, &[])
        }
        /// After it the loop starts each of `others`: this test program again, which only waits.
        fn before(hooks: Hooks, commands: &str, more: Value, others: &[&str]) -> Self {
            let this = std::env::current_exe().unwrap();
            let args = ["--exact", "crash::tests::waits_as_a_child", "--ignored"];
            let others = others.iter().map(|instance| {
                json!({"role": "test", "instance": instance, "exe": this, "args": args, "connects": false})
            });
            Self::plan(hooks, commands, more, others)
        }
        /// The child is a shell, and after it the loop starts a core and an audio process, which end when they are told to.
        fn program(hooks: Hooks, commands: &str) -> Self {
            let others = ["core", "audio"].map(|role| {
                json!({"role": role, "instance": role, "exe": test_child(), "args": ["connect"], "connects": true})
            });
            let more = json!({"role": "shell", "restart": "onFailure"});
            Self::plan(hooks, commands, more, others)
        }
        /// `others` are the entries of the plan after the child.
        fn plan(
            hooks: Hooks,
            commands: &str,
            more: Value,
            others: impl IntoIterator<Item = Value>,
        ) -> Self {
            let (folder, run, shared) = shared(LOG_ROTATION_BYTES);
            fs::create_dir(folder.join("logs")).unwrap();
            fs::create_dir_all(folder.join("data").join("temp")).unwrap();
            let path = folder.join("child.commands");
            fs::write(&path, commands).unwrap();
            let args = json!(["connect", "--commands", path]);
            let mut child = json!({"role": "test", "instance": "child", "exe": test_child(), "args": args,
                "connects": true, "heartbeatTimeoutMs": 3000});
            child
                .as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            let entry = |entry: Value| {
                let exe = PathBuf::from(entry["exe"].as_str().unwrap());
                (serde_json::from_value(entry).unwrap(), exe)
            };
            let plan = [child].into_iter().chain(others).map(entry).collect();
            let options = Options {
                plan: None,
                app_root: folder.clone(),
                run,
            };
            let supervising = thread::spawn({
                let shared = shared.clone();
                move || supervise(&options, &shared, plan, hooks)
            });
            Self {
                folder,
                shared,
                commands: path,
                supervising,
            }
        }
        fn lines(&self) -> Vec<Value> {
            let text = fs::read_to_string(self.shared.log.current_path().unwrap()).unwrap();
            text.split_inclusive('\n')
                .filter(|line| line.ends_with('\n'))
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .collect()
        }
        fn events(&self) -> Vec<String> {
            let lines = self.lines().into_iter();
            lines
                .map(|line| line["evt"].as_str().unwrap().into())
                .collect()
        }
        /// Waits for the first line of this kind and gives its fields.
        fn until(&self, event: &str) -> Value {
            let deadline = Instant::now() + LONG;
            loop {
                if let Some(line) = self.lines().into_iter().find(|line| line["evt"] == event) {
                    return line["f"].clone();
                }
                assert!(Instant::now() < deadline, "no {event}");
                thread::sleep(Duration::from_millis(20));
            }
        }
        fn command(&self, command: &str) {
            let mut commands = fs::OpenOptions::new()
                .append(true)
                .open(&self.commands)
                .unwrap();
            io::Write::write_all(&mut commands, format!("{command}\n").as_bytes()).unwrap();
        }
        /// The records of crashes and hangs.
        fn records(&self) -> Vec<Value> {
            let folder = self.folder.join("logs").join("crash");
            let paths = fs::read_dir(folder)
                .unwrap()
                .map(|entry| entry.unwrap().path());
            let records =
                paths.filter(|path| path.extension().is_some_and(|suffix| suffix == "json"));
            records
                .map(|path| serde_json::from_slice(&fs::read(path).unwrap()).unwrap())
                .collect()
        }
        /// Waits for the first record. The loop writes it after the line of its dump in the log.
        fn first_record(&self) -> Value {
            let deadline = Instant::now() + LONG;
            loop {
                if let Some(record) = self.records().into_iter().next() {
                    return record;
                }
                assert!(Instant::now() < deadline, "no record");
                thread::sleep(Duration::from_millis(20));
            }
        }
        fn end(self) {
            until("the loop goes on", || {
                self.supervising.is_finished().then_some(())
            });
            assert_eq!(self.supervising.join().unwrap(), Ok(()));
            drop(self.shared);
            let _ = fs::remove_dir_all(self.folder);
        }
    }

    /// The limit of a dump that is to reach it. Its thread must have begun by then, also on a busy machine: one that is still
    /// before its turn ends in another way.
    const DUMP_LIMIT: Duration = Duration::from_secs(3);

    #[test]
    fn a_dump_into_a_file_that_takes_nothing_is_interrupted_and_the_child_lives_on() {
        // For the whole test: a wait for the turn would take the limit of its dumps.
        let turn = Arc::new(crate::crash::tests::dbghelp());
        // Each kind, not the one that the memory of this machine gives. A dump of the process itself can hold it while
        // it waits, and that hold is no suspension of the child.
        for kind in [
            utai_supervise::DumpKind::Snapshot,
            utai_supervise::DumpKind::Live,
        ] {
            let (reader, writer) = io::pipe().unwrap();
            let writer = Mutex::new(fs::File::from(std::os::windows::io::OwnedHandle::from(
                writer,
            )));
            let turn = turn.clone();
            let hooks = Hooks {
                write_dump: Arc::new(
                    move |process: &Process, _: &fs::File, _, is_stopped: &dyn Fn() -> bool| {
                        let file = &writer.lock().unwrap();
                        crate::crash::tests::real_dump(&turn, process, file, kind, is_stopped)
                    },
                ),
                dump_limit: DUMP_LIMIT,
                // On a busy machine DbgHelp can need more than a second to stop.
                dump_grace: LONG,
                ..Hooks::default()
            };
            let child = Supervised::start(hooks, "silent\n");
            let failed = child.until("crash.dumpFailed");
            assert_eq!(failed["trigger"], "hangWatchdog", "{kind:?}");
            assert_eq!(failed["error"]["params"]["os_error"], 1460, "{kind:?}");
            let record = &child.first_record();
            assert_eq!(record["trigger"], "hangWatchdog");
            assert_eq!(record["noDumpReason"], "interrupted");
            let expected = "MiniDumpWriteDump failed: the dump took more than 3000 ms";
            assert_eq!(record["noDumpDetail"], expected, "{kind:?}");
            // It runs on.
            assert_eq!(record.get("exitCode"), None);
            child.command("beat");
            child.until("proc.recovered");
            child.command("done");
            assert_eq!(child.until("proc.ended")["endClass"], "cleanExit");
            assert_eq!(child.records().len(), 1);
            child.end();
            drop(reader);
        }
    }

    #[test]
    fn an_end_waits_for_the_dump_of_its_hang_and_a_dump_that_never_returns_is_left_behind() {
        let (begins, begun) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let (returns, returned) = mpsc::channel();
        let (begins, released) = (Mutex::new(begins), Mutex::new(released));
        let hooks = Hooks {
            write_dump: Arc::new(move |_: &Process, _: &fs::File, _, _: &dyn Fn() -> bool| {
                begins.lock().unwrap().send(()).unwrap();
                // It does not listen.
                let _ = released.lock().unwrap().recv_timeout(LONG);
                returns.send(()).unwrap();
                Ok(utai_supervise::DumpSource::Snapshot)
            }),
            dump_limit: DUMP_LIMIT,
            ..Hooks::default()
        };
        let child = Supervised::start(hooks, "silent\n");
        begun.recv_timeout(LONG).unwrap();
        child.command("done");
        assert_eq!(child.until("proc.ended")["endClass"], "cleanExit");
        let events = child.events();
        let at = |event| events.iter().position(|seen| seen == event).unwrap();
        assert!(at("crash.dumpFailed") < at("proc.ended"), "{events:?}");
        let record = &child.records()[0];
        assert_eq!(record["trigger"], "hangWatchdog");
        assert_eq!(record["noDumpReason"], "interrupted");
        assert_eq!(
            record["noDumpDetail"],
            "MiniDumpWriteDump failed: the dump took more than 3000 ms; it did not stop when it was asked to"
        );
        assert_eq!(record["exitCode"], "0x00000000");
        let folder = child.folder.join("logs").join("crash");
        let parts = || {
            let names = fs::read_dir(&folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name());
            names
                .filter(|name| name.to_string_lossy().ends_with(".part"))
                .count()
        };
        // The loop has ended, and the thread still runs.
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        assert_eq!(parts(), 1);
        let lines = child.lines().len();
        drop(release);
        returned.recv_timeout(LONG).unwrap();
        until("the thread keeps its file", || (parts() == 0).then_some(()));
        assert_eq!(child.lines().len(), lines);
        child.end();
    }

    /// A writer of whole dumps that writes nothing else.
    fn whole_dumps() -> WriteDump {
        Arc::new(
            |process: &Process, mut file: &fs::File, _, _: &dyn Fn() -> bool| {
                let dump = crate::crash::tests::whole_dump(process.pid());
                io::Write::write_all(&mut file, &dump).unwrap();
                Ok(utai_supervise::DumpSource::Snapshot)
            },
        )
    }

    impl Supervised {
        /// The lines of this kind, with their level and code.
        fn all(&self, event: &str) -> Vec<Value> {
            let lines = self.lines().into_iter();
            lines.filter(|line| line["evt"] == event).collect()
        }
        /// Waits until this instance runs and is ready.
        fn record_of(&self, instance: &str) -> Arc<Record> {
            until(&format!("{instance} is not ready"), || {
                let records = self.shared.records.lock().unwrap().clone();
                let mut records = records.into_iter();
                let record = records.find(|one| one.entry.instance == instance)?;
                let ready = record.state.lock().unwrap().ready;
                ready.then_some(record)
            })
        }
    }

    #[test]
    fn a_child_that_hangs_under_on_failure_is_ended_after_its_dump_and_started_again() {
        let hooks = Hooks {
            write_dump: whole_dumps(),
            ..patient()
        };
        let child = Supervised::with(hooks, "silent\n", json!({"restart": "onFailure"}));
        let restarting = child.until("proc.restarting");
        let numbers = ["attempt", "budgetRemaining", "backoffMs"].map(|field| &restarting[field]);
        assert_eq!(numbers, [&json!(1), &json!(2), &json!(0)]);
        let hang = child.until("proc.hang");
        assert_eq!(hang["action"], "end");
        let ended = child.until("proc.ended");
        assert_eq!(ended["endClass"], "hang");
        assert_eq!(ended["exitCode"], "0x20550010");
        assert_eq!(ended["pid"], hang["pid"]);
        // The dump came first, and its record has the end.
        let events = child.events();
        let at = |event| events.iter().position(|seen| seen == event).unwrap();
        assert!(at("crash.dumpWritten") < at("proc.ended"), "{events:?}");
        assert!(at("proc.ended") < at("proc.restarting"), "{events:?}");
        let record = child.first_record();
        assert_eq!(record["trigger"], "hangWatchdog");
        assert_eq!(record["pid"], hang["pid"]);
        assert_eq!(record["endClass"], "hang");
        assert_eq!(record["exitCode"], "0x20550010");
        assert_eq!(child.records().len(), 1);
        // A new process: the first one is gone. It says goodbye after its own silence.
        child.command("done");
        let second = until("no second end", || child.all("proc.ended").get(1).cloned());
        assert_ne!(second["f"]["pid"], hang["pid"]);
        assert_eq!(second["f"]["endClass"], "cleanExit");
        let started = child.all("proc.started");
        assert_eq!(started.len(), 2);
        assert_eq!(started[1]["f"]["pid"], second["f"]["pid"]);
        let stays = child.until("proc.notRestarted");
        assert_eq!(stays["reason"], "clean");
        assert_eq!(stays.get("error"), None);
        child.end();
    }

    #[test]
    fn a_shell_that_beats_but_never_says_that_it_is_ready_is_ended_and_stays_off_after_four_starts()
    {
        let hooks = Hooks {
            write_dump: whole_dumps(),
            // No restart counts against the budget, as if every start had taken long.
            restart_window: Duration::ZERO,
            ..patient()
        };
        let more = json!({"role": "shell", "restart": "onFailure", "readyTimeoutMs": 3000});
        let child = Supervised::with(hooks, "", more);
        assert_eq!(child.until("proc.notRestarted")["reason"], "neverReady");
        assert_eq!(child.all("proc.ready"), [json!(null); 0]);
        let messages = child.all("proc.hang").into_iter();
        let messages: Vec<_> = messages.map(|hang| hang["msg"].clone()).collect();
        assert_eq!(messages, ["The child did not become ready in time."; 4]);
        let ends = child.all("proc.ended").into_iter();
        let ends: Vec<_> = ends.map(|ended| ended["f"]["endClass"].clone()).collect();
        assert_eq!(ends, ["hang"; 4]);
        child.end();
    }

    #[test]
    fn the_log_has_the_heartbeats_of_a_shell_that_was_ready_whether_it_says_goodbye_or_not() {
        for goodbye in [true, false] {
            let child = Supervised::with(Hooks::default(), "ready\n", json!({"role": "shell"}));
            child.until("proc.ready");
            if goodbye {
                child.command("done");
            } else {
                let record = child.shared.records.lock().unwrap()[0].clone();
                record.process.terminate(7).unwrap();
            }
            let beats = child.until("session.beats");
            assert_eq!(beats["instance"], "child");
            assert!(beats["count"].is_u64(), "{beats}");
            assert!(beats["largestGapMs"].is_u64(), "{beats}");
            child.end();
        }
    }

    #[test]
    fn a_child_stays_off_after_four_starts_that_were_never_ready_and_none_that_was_ready_counts() {
        static STARTS: AtomicUsize = AtomicUsize::new(0);
        // Each process becomes ready and is ended then. A shell says itself when it is ready.
        for (role, commands) in [("test", ""), ("shell", "ready\n")] {
            STARTS.store(0, Ordering::Relaxed);
            let hooks = Hooks {
                // No restart counts against the budget, as if every start had taken long.
                restart_window: Duration::ZERO,
                // The first six run. From then on every start fails.
                start_thread: |start| match STARTS.fetch_add(1, Ordering::Relaxed) {
                    0..6 => start.on_a_thread(),
                    _ => Err(io::Error::from_raw_os_error(8)),
                },
                wait: |child, record, shared| {
                    until("it is not ready", || {
                        record.state.lock().unwrap().ready.then_some(())
                    });
                    record.process.terminate(1).unwrap();
                    wait_for_end(child, record, shared)
                },
                ..Hooks::default()
            };
            let more = json!({"role": role, "restart": "onFailure"});
            let child = Supervised::with(hooks, commands, more);
            let stays = until("it goes on", || {
                child.all("proc.notRestarted").first().cloned()
            });
            let counts = ["proc.ended", "proc.startFailed"].map(|event| child.all(event).len());
            assert_eq!(counts, [6, 4], "{role}");
            assert_eq!(stays["lvl"], "error");
            assert_eq!(stays["code"], "PROC_NEVER_READY");
            assert_eq!(stays["f"]["reason"], "neverReady");
            let params = json!({"component": role, "starts": 4});
            assert_eq!(stays["f"]["error"]["params"], params);
            child.end();
        }
    }

    #[test]
    fn a_process_that_runs_and_ends_before_it_is_ready_counts_as_a_start_that_was_never_ready() {
        let hooks = Hooks {
            // No restart counts against the budget, as if every start had taken long.
            restart_window: Duration::ZERO,
            ..Hooks::default()
        };
        // Each process runs and ends without a word to the guardian.
        let more = json!({"restart": "onFailure", "args": ["exitCode", "1"]});
        let child = Supervised::with(hooks, "", more);
        let stays = until("it goes on", || {
            child.all("proc.notRestarted").first().cloned()
        });
        assert_eq!(child.all("proc.ended").len(), 4);
        assert_eq!(stays["f"]["reason"], "neverReady");
        child.end();
    }

    #[test]
    fn a_child_that_does_not_go_after_its_end_is_given_up_and_stays_off() {
        static STARTED: Mutex<Vec<Arc<Record>>> = Mutex::new(Vec::new());
        let hooks = Hooks {
            write_dump: whole_dumps(),
            // As if a debugger held it, which never answers.
            end_hung: |_| Ok(()),
            not_ending: Duration::from_secs(1),
            wait: |child, record, shared| {
                STARTED.lock().unwrap().push(record.clone());
                wait_for_end(child, record, shared)
            },
            ..Hooks::default()
        };
        let child = Supervised::with(hooks, "silent\n", json!({"restart": "onFailure"}));
        let given_up = child.until("proc.notEnding");
        assert_eq!(given_up["error"]["code"], "PROC_NOT_ENDING");
        assert_eq!(given_up["error"]["params"]["component"], "test");
        let ended = until("no end", || child.all("proc.ended").first().cloned());
        assert_eq!(ended["lvl"], "error");
        assert_eq!(ended["code"], "PROC_NOT_ENDING");
        for field in ["exitCode", "endClass"] {
            assert_eq!(ended["f"].get(field), None, "{field}");
        }
        let stays = child.until("proc.notRestarted");
        assert_eq!(stays["reason"], "unknown");
        assert_eq!(stays["error"]["code"], "PROC_NOT_ENDING");
        // The loop has ended without its end. The end of the job was the last that could end it.
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        assert!(!child.shared.failed.load(Ordering::Acquire));
        assert_eq!(child.all("proc.started").len(), 1);
        let started = STARTED.lock().unwrap().remove(0);
        let deadline = Instant::now() + LONG;
        assert!(started.process.wait_until(deadline).unwrap());
        drop(started);
        child.end();
    }

    /// A child that hangs does not go when the loop ends it, as if the disk or a debugger held it. [`goes`] ends it.
    fn nothing_goes() -> Hooks {
        Hooks {
            write_dump: whole_dumps(),
            end_hung: |_| Ok(()),
            // The job of a shell would end it too.
            end_left: |_| Ok(()),
            not_ending: Duration::from_secs(1),
            ..Hooks::default()
        }
    }
    fn goes(record: &Record) {
        let code = HANG_TERMINATED_EXIT as u32;
        record.process.terminate(code).unwrap();
    }

    #[test]
    fn a_child_that_goes_late_but_in_order_stays_off() {
        let more = json!({"restart": "onFailure"});
        let child = Supervised::before(nothing_goes(), "silent\n", more, &["other"]);
        let record = child.record_of("child");
        child.waits_for("proc.notRestarted", 1);
        // Its goodbye came after it was given up.
        record.state.lock().unwrap().done = true;
        record.process.terminate(0).unwrap();
        let stays = &child.waits_for("proc.notRestarted", 2)[1];
        assert_eq!(
            (&stays["lvl"], &stays["f"]["reason"]),
            (&json!("info"), &json!("clean"))
        );
        assert_eq!(child.starts_of("child"), 1);
        child.shared.tell(Event::Quit("test"));
        child.end();
    }

    #[test]
    fn a_child_that_was_given_up_starts_again_once_it_has_gone_and_each_time_is_one_restart() {
        let hooks = nothing_goes();
        let looks = hooks.looks.clone();
        // The other one keeps the loop going.
        let child = Supervised::before(hooks, "", json!({"restart": "onFailure"}), &["other"]);
        for attempt in 1..=2 {
            let record = child.record_of("child");
            child.command("silent");
            let stays = child.waits_for("proc.notRestarted", attempt);
            assert_eq!(stays[attempt - 1]["f"]["reason"], "unknown");
            // The next process reads all commands again, and is well.
            child.command("beat");
            // No second one runs beside it.
            looks_go_by(&looks, 3);
            assert_eq!(child.starts_of("child"), attempt);
            assert_eq!(child.all("proc.restarting").len(), attempt - 1);
            goes(&record);
            let again = child.waits_for("proc.restarting", attempt);
            let expected = json!({"role": "test", "instance": "child", "attempt": attempt,
                "budgetRemaining": 3 - attempt, "backoffMs": (attempt - 1) * 1000});
            assert_eq!(again[attempt - 1]["f"], expected);
            let mut gone = record.fields();
            gone["exitCode"] = json!("0x20550010");
            gone["exitCodeName"] = json!(exit_code_name(HANG_TERMINATED_EXIT as u32));
            let lines = child.all("proc.gone");
            assert_eq!(
                (&lines[attempt - 1]["f"], &lines[attempt - 1]["lvl"]),
                (&gone, &json!("info"))
            );
            until("no next start", || {
                (child.starts_of("child") > attempt).then_some(())
            });
        }
        // Each process has one end in the log.
        assert_eq!(child.all("proc.ended").len(), 2);
        child.shared.tell(Event::Quit("test"));
        child.end();
    }

    #[test]
    fn a_child_whose_waiter_failed_starts_again_once_its_process_has_gone() {
        static STARTS: AtomicUsize = AtomicUsize::new(0);
        let hooks = Hooks {
            wait: |child, record, shared| {
                if record.entry.instance == "child" && STARTS.fetch_add(1, Ordering::Relaxed) == 0 {
                    panic!("the test panicked");
                }
                wait_for_end(child, record, shared)
            },
            ..Hooks::default()
        };
        let child = Supervised::before(hooks, "", json!({"restart": "onFailure"}), &["other"]);
        let stays = child.waits_for("proc.notRestarted", 1).remove(0);
        // What stays off is the user's concern, the call that failed is not.
        assert_eq!(
            (&stays["lvl"], &stays["code"]),
            (&json!("error"), &json!("PROC_NOT_ENDING"))
        );
        assert_eq!(stays["f"]["reason"], "unknown");
        assert_eq!(stays["f"]["error"]["params"], json!({"component": "test"}));
        // The loop has ended the process, whose end nobody else would see.
        assert_eq!(child.until("proc.gone")["exitCode"], "0x00000001");
        assert_eq!(child.until("proc.restarting")["attempt"], 1);
        until("no next start", || {
            (child.starts_of("child") == 2).then_some(())
        });
        child.command("done");
        until("no clean end", || {
            let ends = child.ends().into_iter();
            ends.rev()
                .find(|end| *end == (json!("child"), json!("cleanExit")))
        });
        child.record_of("other").process.terminate(7).unwrap();
        child.end();
    }

    #[test]
    fn a_child_that_goes_after_the_program_began_to_end_is_not_started_again() {
        let hooks = Hooks {
            end_wait: LONG,
            ..nothing_goes()
        };
        let looks = hooks.looks.clone();
        // The end waits for audio until this test lets it connect.
        let more = json!({"restart": "onFailure"});
        let child = Supervised::plan(hooks, "", more, with_a_late_audio());
        let record = child.record_of("child");
        child.waits_for("proc.started", 3);
        child.command("silent");
        child.until("proc.notRestarted");
        child.shared.tell(Event::Quit("test"));
        child.until("quit.begun");
        goes(&record);
        child.until("proc.gone");
        looks_go_by(&looks, 2);
        assert_eq!(child.all("proc.restarting"), [json!(null); 0]);
        assert_eq!(child.starts_of("child"), 1);
        fs::write(child.folder.join("now"), "").unwrap();
        child.ends_in_order("test");
        child.end();
    }

    #[test]
    fn a_child_whose_end_failed_is_ended_once_more_when_it_is_given_up() {
        static STARTED: Mutex<Vec<Arc<Record>>> = Mutex::new(Vec::new());
        let hooks = Hooks {
            write_dump: whole_dumps(),
            // The end fails, and the process runs on.
            end_hung: |_| {
                Err(utai_supervise::Error {
                    call: "TerminateProcess",
                    os_error: 5,
                    cleanup: vec![],
                })
            },
            not_ending: Duration::from_secs(1),
            wait: |child, record, shared| {
                STARTED.lock().unwrap().push(record.clone());
                wait_for_end(child, record, shared)
            },
            ..Hooks::default()
        };
        // The other one keeps the loop going, whose end would end the child as well.
        let more = json!({"restart": "onFailure"});
        let child = Supervised::before(hooks, "silent\n", more, &["other"]);
        child.until("proc.notEnding");
        child.until("proc.ended");
        let started = STARTED.lock().unwrap().remove(0);
        let deadline = Instant::now() + LONG;
        assert!(started.process.wait_until(deadline).unwrap());
        assert_eq!(started.process.exit_code().unwrap(), Some(1));
        // That one succeeds, so the next one can come.
        assert_eq!(child.until("proc.gone")["exitCode"], "0x00000001");
        child.until("proc.restarting");
        child.shared.tell(Event::Quit("test"));
        drop(started);
        child.end();
    }

    /// The creation of the process of one instance, which waits for the test as it would for a slow drive.
    struct Held {
        /// One word for each creation that has begun.
        begun: Receiver<()>,
        /// Without this no creation waits any more.
        release: mpsc::Sender<()>,
        /// The processes that then came of it.
        created: Receiver<Result<Arc<Process>, String>>,
    }
    fn held(instance: &'static str) -> (Create, Held) {
        let (begins, begun) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (tells, created) = mpsc::channel();
        let ends = Mutex::new((begins, released, tells));
        let create = move |job: &Job, spec: &Spawn, inner: Option<&Job>| {
            if spec.instance != instance {
                return job.create(spec, inner);
            }
            let (begins, released, tells) = &*ends.lock().unwrap();
            let _ = begins.send(());
            let _ = released.recv_timeout(LONG);
            let created = job.create(spec, inner);
            let process = created.as_ref().map(|(child, _)| child.process.clone());
            let _ = tells.send(process.map_err(ToString::to_string));
            created
        };
        let held = Held {
            begun,
            release,
            created,
        };
        (Arc::new(create), held)
    }

    #[test]
    fn a_child_is_found_to_hang_and_to_beat_again_while_the_process_of_another_one_is_created() {
        assert_eq!(Hooks::default().slow_creation, Duration::from_secs(10));
        let (create, held) = held("other");
        let hooks = Hooks {
            create,
            // Shorter than the silence that is a hang.
            slow_creation: Duration::from_secs(1),
            write_dump: whole_dumps(),
            ..Hooks::default()
        };
        let child = Supervised::before(hooks, "", json!({}), &["other"]);
        held.begun.recv_timeout(LONG).unwrap();
        child.command("silent");
        assert_eq!(child.until("proc.hang")["action"], "report");
        child.until("crash.dumpWritten");
        child.command("beat");
        child.until("proc.recovered");
        // All those turns of the loop have begun no second process for the same place, and the log has named the first once.
        assert!(held.begun.try_recv().is_err());
        assert_eq!(child.all("proc.started").len(), 1);
        let mut named = child.all("proc.creationDelayed");
        named.retain(|line| line["f"]["instance"] == "other");
        assert_eq!(named.len(), 1, "{named:?}");
        assert_eq!(
            (&named[0]["lvl"], &named[0]["f"]["role"]),
            (&json!("warn"), &json!("test"))
        );
        let lasted = named[0]["f"]["elapsedMs"].as_u64().unwrap();
        assert!(lasted >= 1000, "{lasted}");
        drop(held.release);
        child.record_of("other").process.terminate(7).unwrap();
        child.command("done");
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        assert_eq!(child.all("proc.started").len(), 2);
        assert_eq!(child.all("proc.ended").len(), 2);
        child.end();
    }

    #[test]
    fn a_child_is_started_again_while_the_process_of_another_one_is_created() {
        let (create, held) = held("other");
        let hooks = Hooks {
            create,
            ..Hooks::default()
        };
        let more = json!({"restart": "onFailure"});
        let child = Supervised::before(hooks, "", more, &["other"]);
        held.begun.recv_timeout(LONG).unwrap();
        child.record().process.terminate(7).unwrap();
        let second = until("it is not started again", || {
            child.all("proc.ready").get(1).cloned()
        });
        assert_eq!(second["f"]["instance"], "child");
        drop(held.release);
        child.record_of("other").process.terminate(7).unwrap();
        child.command("done");
        child.end();
    }

    #[test]
    fn a_process_that_is_created_after_the_loop_has_ended_never_runs_and_holds_nothing_up() {
        let (create, held) = held("late");
        let hooks = Hooks {
            create,
            ..patient()
        };
        let child = Supervised::before(hooks, "", json!({}), &["other", "late"]);
        held.begun.recv_timeout(LONG).unwrap();
        // It has no link to the guardian whose end it could see.
        let running = child.record_of("other");
        child.shared.tell(Event::Quit("test"));
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        // The thread of the creation still holds the job open.
        let deadline = Instant::now() + LONG;
        assert!(running.process.wait_until(deadline).unwrap());
        assert_eq!(running.process.exit_code().unwrap(), Some(1));
        // The log names it as the end begins: no line of its end will come.
        let named = child.all("proc.creationDelayed");
        assert_eq!(named.len(), 1, "{named:?}");
        assert_eq!(named[0]["f"]["instance"], "late");
        let lines = child.lines().len();
        drop(held.release);
        match held.created.recv_timeout(LONG).unwrap() {
            Ok(late) => {
                assert!(late.wait_until(Instant::now() + LONG).unwrap());
                // The code with which a process ends that never ran. One that ends with the last handle of the job has 0.
                assert_eq!(late.exit_code().unwrap(), Some(1));
            }
            // For some 0.1 s after the end of a job Windows creates no process in it.
            Err(refused) => assert_eq!(refused, "CreateProcessW: Win32 5"),
        }
        assert_eq!(child.lines().len(), lines);
        drop(running);
        child.end();
    }

    #[test]
    fn a_process_that_has_been_created_when_the_program_ends_is_not_started() {
        static TOLD: AtomicBool = AtomicBool::new(false);
        let (create, held) = held("other");
        let hooks = Hooks {
            create,
            wait: |child, record, shared| {
                if record.entry.instance == "other" {
                    TOLD.store(true, Ordering::Release);
                }
                wait_for_end(child, record, shared)
            },
            ..Hooks::default()
        };
        let child = Supervised::before(hooks, "", json!({}), &["other"]);
        held.begun.recv_timeout(LONG).unwrap();
        let first = child.record();
        // The loop finishes the end of the first child and then waits for this lock, so it finds both events at once.
        let records = child.shared.records.lock().unwrap();
        first.process.terminate(7).unwrap();
        child.until("proc.ended");
        child.shared.tell(Event::Quit("test"));
        drop(held.release);
        until("nothing is created", || {
            TOLD.load(Ordering::Acquire).then_some(())
        });
        drop(records);
        let late = held.created.recv_timeout(LONG).unwrap().unwrap();
        assert!(late.wait_until(Instant::now() + LONG).unwrap());
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        assert_eq!(child.all("proc.started").len(), 1);
        drop((first, late));
        child.end();
    }

    #[test]
    fn a_process_does_not_run_before_the_guardian_knows_it() {
        let (create, held) = held("other");
        let hooks = Hooks {
            create,
            ..Hooks::default()
        };
        let child = Supervised::before(hooks, "", json!({}), &["other"]);
        held.begun.recv_timeout(LONG).unwrap();
        // Whoever looks for the process that a first word on the pipe comes from waits for this lock as well.
        let records = child.shared.records.lock().unwrap();
        drop(held.release);
        let process = held.created.recv_timeout(LONG).unwrap().unwrap();
        for _ in 0..25 {
            assert_eq!(process.stopped().unwrap(), Some(Stopped::Suspended));
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(child.all("proc.started").len(), 1);
        drop(records);
        child.record_of("other").process.terminate(7).unwrap();
        child.command("done");
        child.end();
    }

    #[test]
    fn the_time_of_a_start_begins_when_its_process_runs() {
        let (create, held) = held("child");
        let hooks = Hooks {
            create,
            slow_creation: LONG,
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::before(hooks, "", json!({"readyTimeoutMs": 1}), &["other"]);
        held.begun.recv_timeout(LONG).unwrap();
        // Counted from here its time is over before the second look, and the other one starts.
        looks_go_by(&looks, 2);
        for event in ["proc.started", "proc.readyTimeout", "proc.creationDelayed"] {
            assert_eq!(child.all(event), [json!(null); 0], "{event}");
        }
        drop(held.release);
        child.record_of("other").process.terminate(7).unwrap();
        let started = child.all("proc.started").into_iter();
        let started: Vec<_> = started.map(|line| line["f"]["instance"].clone()).collect();
        assert_eq!(started, ["child", "other"]);
        child.command("done");
        child.end();
    }

    #[test]
    fn a_creation_that_fails_or_panics_is_a_failed_start_and_the_others_start() {
        let hooks = Hooks {
            create: Arc::new(|job, spec, inner| match spec.instance.as_str() {
                "failed" => Err(utai_supervise::Error {
                    call: "CreateProcessW",
                    os_error: 5,
                    cleanup: vec![],
                }),
                "panicked" => panic!("the test panicked"),
                _ => job.create(spec, inner),
            }),
            ..Hooks::default()
        };
        let others = ["failed", "panicked", "last"];
        let child = Supervised::before(hooks, "", json!({}), &others);
        child.record_of("last").process.terminate(7).unwrap();
        let failed = child.all("proc.startFailed").into_iter();
        let failed: Vec<_> = failed
            .map(|line| {
                assert_eq!(line["lvl"], "error");
                assert_eq!(line["code"], "PROC_START_FAILED");
                let fields = ["role", "instance", "call"].map(|field| line["f"][field].clone());
                (fields, line["f"]["os_error"] == 5)
            })
            .collect();
        let expected = [
            (["test", "failed", "CreateProcessW"].map(Value::from), true),
            (["test", "panicked", "create child"].map(Value::from), false),
        ];
        assert_eq!(failed, expected);
        assert_eq!(child.all("proc.started").len(), 2);
        child.command("done");
        child.end();
    }

    #[test]
    fn a_process_that_windows_does_not_let_run_is_a_failed_start_and_the_next_one_starts() {
        static STARTS: AtomicUsize = AtomicUsize::new(0);
        let hooks = Hooks {
            let_run: |suspended| match STARTS.fetch_add(1, Ordering::Relaxed) {
                0 => Err(utai_supervise::Error {
                    call: "ResumeThread",
                    os_error: 5,
                    cleanup: vec![],
                }),
                _ => suspended.run(),
            },
            ..patient()
        };
        let child = Supervised::before(hooks, "", json!({}), &["other"]);
        let other = child.record_of("other");
        // Nothing is left of the first one, which never ran.
        assert_eq!(child.shared.records.lock().unwrap().len(), 1);
        other.process.terminate(7).unwrap();
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        let lines = child.lines().into_iter();
        let lines = lines.filter(|line| line["f"]["instance"] == "child");
        let lines: Vec<_> = lines
            .map(|line| (line["evt"].clone(), line["f"]["call"].clone()))
            .collect();
        let started = (json!("proc.started"), json!(null));
        let failed = (json!("proc.startFailed"), json!("ResumeThread"));
        assert_eq!(lines, [started, failed]);
        drop(other);
        child.end();
    }

    /// The request of the crash callback of this process, which the server has accepted.
    fn crashed(record: &Record) -> Announcement {
        let process = &record.process;
        let asked = Announcement {
            trigger: Trigger::CrashHandler,
            pid: process.pid(),
            thread_id: 1,
            process_start_time: process.process_start_time().parse().unwrap(),
            request_time: filetime(std::time::SystemTime::now()),
            exception_code: 0xC000_0005,
        };
        record.requests.accept(asked, String::new()).unwrap();
        asked
    }

    /// The server has given up the dump of that crash.
    fn no_dump(record: &Record, asked: &Announcement) {
        let failure = crate::crash::Failure {
            call: "MiniDumpWriteDump",
            os_error: 5,
            detail: "the test wrote none".into(),
        };
        let outcome = crate::crash::Outcome::Failed(failure);
        record.requests.finish(asked, outcome);
    }

    /// A writer for a child that has crashed: it gets no dump of a hang.
    fn no_hang_dumps() -> WriteDump {
        Arc::new(|_: &Process, _: &fs::File, _, _: &dyn Fn() -> bool| {
            panic!("the dump of its crash shows more")
        })
    }

    #[test]
    fn a_child_that_is_stuck_in_its_own_crash_is_ended_also_under_never() {
        let hooks = Hooks {
            write_dump: no_hang_dumps(),
            // The dump server has given up the dump of its crash, and the process does not end.
            wait: |child, record, shared| {
                no_dump(record, &crashed(record));
                wait_for_end(child, record, shared)
            },
            ..patient()
        };
        // It beats, but no beat counts any more.
        let child = Supervised::start(hooks, "");
        let hang = child.until("proc.hang");
        assert_eq!(hang["action"], "end");
        let ended = child.until("proc.ended");
        assert_eq!(ended["exitCode"], "0x20550010");
        assert_eq!(ended["endClass"], "nativeCrash");
        assert_eq!(child.all("crash.dumpWritten"), [json!(null); 0]);
        // The plan says `never`, so it is not started again, and no line says so.
        child.end_with_one_start();
    }

    impl Supervised {
        /// Ends the test of a child whose plan says `never`: once the loop is over, it had one start, and it was neither
        /// started again nor said to stay off.
        fn end_with_one_start(self) {
            until("the loop goes on", || {
                self.supervising.is_finished().then_some(())
            });
            for event in ["proc.restarting", "proc.notRestarted"] {
                assert_eq!(self.all(event), [json!(null); 0], "{event}");
            }
            assert_eq!(self.all("proc.started").len(), 1);
            self.end();
        }
    }

    /// Waits until the loop has begun this many more looks.
    fn looks_go_by(looks: &AtomicUsize, count: usize) {
        let seen = looks.load(Ordering::Relaxed);
        until("the loop does not look", || {
            (looks.load(Ordering::Relaxed) >= seen + count).then_some(())
        });
    }

    #[test]
    fn a_child_is_not_ended_while_the_server_may_still_write_the_dump_of_its_crash() {
        static CRASHED: Mutex<Vec<(Arc<Record>, Announcement)>> = Mutex::new(Vec::new());
        let hooks = Hooks {
            write_dump: no_hang_dumps(),
            // The server has accepted its request and writes the dump.
            wait: |child, record, shared| {
                let asked = crashed(record);
                CRASHED.lock().unwrap().push((record.clone(), asked));
                wait_for_end(child, record, shared)
            },
            ..patient()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::start(hooks, "");
        assert_eq!(child.until("proc.hang")["action"], "end");
        looks_go_by(&looks, 4);
        assert_eq!(child.all("proc.ended"), [json!(null); 0]);
        let (record, asked) = CRASHED.lock().unwrap().remove(0);
        no_dump(&record, &asked);
        let given = Instant::now();
        let ended = child.until("proc.ended");
        assert_eq!(ended["exitCode"], "0x20550010");
        assert_eq!(ended["endClass"], "nativeCrash");
        // The process had the time to get its answer and end by itself.
        assert!(given.elapsed() >= crate::crash::AFTER_ITS_DUMP);
        drop(record);
        child.end();
    }

    #[test]
    fn a_child_that_hung_before_it_is_stuck_in_its_own_crash_is_ended_under_never() {
        static STARTED: Mutex<Vec<Arc<Record>>> = Mutex::new(Vec::new());
        let hooks = Hooks {
            write_dump: whole_dumps(),
            wait: |child, record, shared| {
                STARTED.lock().unwrap().push(record.clone());
                wait_for_end(child, record, shared)
            },
            ..patient()
        };
        let child = Supervised::start(hooks, "silent\n");
        assert_eq!(child.until("proc.hang")["action"], "report");
        child.until("crash.dumpWritten");
        // The child runs on, so the record of the dump is written at once.
        assert_eq!(child.first_record()["trigger"], "hangWatchdog");
        // Then it crashes, and the server gives up the dump of the crash. No new verdict comes for the same silence.
        let record = STARTED.lock().unwrap().remove(0);
        no_dump(&record, &crashed(&record));
        let ended = child.until("proc.ended");
        assert_eq!(ended["exitCode"], "0x20550010");
        assert_eq!(ended["endClass"], "nativeCrash");
        drop(record);
        child.end_with_one_start();
    }

    #[test]
    fn a_child_under_a_debugger_is_not_ended_and_one_that_beats_then_gets_the_record_of_its_dump_at_once()
     {
        static DEBUGGER: AtomicBool = AtomicBool::new(false);
        let hooks = Hooks {
            write_dump: debugger_after_the_verdict(&DEBUGGER),
            is_stopped: |_| {
                DEBUGGER
                    .load(Ordering::Relaxed)
                    .then_some(Stopped::Debugger)
            },
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::with(hooks, "silent\n", json!({"restart": "onFailure"}));
        assert_eq!(child.until("proc.hang")["action"], "end");
        child.until("crash.dumpWritten");
        looks_go_by(&looks, 4);
        assert_eq!(child.all("proc.ended"), [json!(null); 0]);
        // Its record waits for its end.
        assert_eq!(child.records().len(), 0);
        // It works again, so it is not to be ended any more, and the record cannot wait for an end in days.
        child.command("beat");
        child.until("proc.recovered");
        let record = child.first_record();
        assert_eq!(record["trigger"], "hangWatchdog");
        assert_eq!(record.get("exitCode"), None);
        assert_eq!(child.all("proc.ended"), [json!(null); 0]);
        DEBUGGER.store(false, Ordering::Relaxed);
        child.command("done");
        assert_eq!(child.until("proc.ended")["endClass"], "cleanExit");
        child.end();
    }

    /// A writer of whole dumps, and a debugger that is attached when the dump begins: after the verdict, so the watch does
    /// not ask about it any more.
    fn debugger_after_the_verdict(debugger: &'static AtomicBool) -> WriteDump {
        let whole = whole_dumps();
        Arc::new(
            move |process: &Process, file: &fs::File, kind, is_stopped: &dyn Fn() -> bool| {
                debugger.store(true, Ordering::Relaxed);
                whole(process, file, kind, is_stopped)
            },
        )
    }

    #[test]
    fn a_child_that_a_debugger_lets_go_is_not_ended_if_it_beats_in_time() {
        static DEBUGGER: AtomicBool = AtomicBool::new(false);
        type LetsGo = (mpsc::Sender<()>, mpsc::Receiver<()>);
        static LETS_GO: Mutex<Option<LetsGo>> = Mutex::new(None);
        let hooks = Hooks {
            write_dump: debugger_after_the_verdict(&DEBUGGER),
            is_stopped: |_| {
                if let Some((asked, go_on)) = LETS_GO.lock().unwrap().take() {
                    DEBUGGER.store(false, Ordering::Relaxed);
                    asked.send(()).unwrap();
                    go_on.recv_timeout(LONG).unwrap();
                }
                DEBUGGER
                    .load(Ordering::Relaxed)
                    .then_some(Stopped::Debugger)
            },
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::with(hooks, "silent\n", json!({"restart": "onFailure"}));
        assert_eq!(child.until("proc.hang")["action"], "end");
        child.until("crash.dumpWritten");
        looks_go_by(&looks, 2);
        // The loop stands in the first look that finds no debugger until the beat is there, so the child has all the time that
        // it needs. Without a time to beat this look would end it.
        let (asked, is_asked) = mpsc::channel();
        let (go_on, goes_on) = mpsc::channel();
        *LETS_GO.lock().unwrap() = Some((asked, goes_on));
        is_asked.recv_timeout(LONG).unwrap();
        child.command("beat");
        let record = child.shared.records.lock().unwrap()[0].clone();
        until("no beat", || record.state.lock().unwrap().beat.map(drop));
        go_on.send(()).unwrap();
        child.until("proc.recovered");
        assert_eq!(child.all("proc.ended"), [json!(null); 0]);
        child.command("done");
        assert_eq!(child.until("proc.ended")["endClass"], "cleanExit");
        child.end();
    }

    #[test]
    fn a_child_that_its_own_dump_still_holds_is_judged_again_and_ended() {
        static HOLDING: AtomicBool = AtomicBool::new(false);
        let (reader, writer) = io::pipe().unwrap();
        let writer = Mutex::new(writer);
        let hooks = Hooks {
            // A dump of the process itself into a file that takes nothing and that does not stop when it is asked to: each
            // write that is called off begins again. The hook below says that every thread of the process is held
            // meanwhile, as Windows can hold them.
            write_dump: Arc::new(
                move |process: &Process, _: &fs::File, _, _: &dyn Fn() -> bool| {
                    HOLDING.store(true, Ordering::Relaxed);
                    let deadline = Instant::now() + LONG;
                    while process.is_running().unwrap_or(false) && Instant::now() < deadline {
                        let written =
                            io::Write::write_all(&mut *writer.lock().unwrap(), &[0; 1 << 20]);
                        if written.is_err() {
                            thread::sleep(Duration::from_millis(5));
                        }
                    }
                    HOLDING.store(false, Ordering::Relaxed);
                    let failed = utai_supervise::Error {
                        call: "MiniDumpWriteDump",
                        os_error: 5,
                        cleanup: vec![],
                    };
                    Err(failed.into())
                },
            ),
            dump_limit: DUMP_LIMIT,
            is_stopped: |_| {
                HOLDING
                    .load(Ordering::Relaxed)
                    .then_some(Stopped::Suspended)
            },
            ..patient()
        };
        let child = Supervised::with(hooks, "silent\n", json!({"restart": "onFailure"}));
        let first = child.until("proc.hang");
        // It waited for its file, so the child gets another limit, after which it is judged again although it is held.
        let ended = child.until("proc.ended");
        assert_eq!(ended["pid"], first["pid"]);
        assert_eq!(ended["endClass"], "hang");
        assert_eq!(ended["exitCode"], "0x20550010");
        assert!(child.all("proc.hang").len() >= 2);
        // The next dump finds the first one still in its call and gives the child no other limit. One that is slow to begin
        // can reach its own limit before that, and then there is one more.
        let dumps = child.all("crash.dumpFailed");
        let found = |dump: &Value| dump.to_string().contains("still holds DbgHelp");
        let found = dumps.iter().position(found);
        assert!(found.is_none_or(|at| at + 1 == dumps.len()), "{dumps:?}");
        // Its end lets the dump return, once its file takes something.
        drop(reader);
        until("the dump holds it", || {
            (!HOLDING.load(Ordering::Relaxed)).then_some(())
        });
        child.command("done");
        let second = until("no second end", || child.all("proc.ended").get(1).cloned());
        assert_eq!(second["f"]["endClass"], "cleanExit");
        child.end();
    }

    #[test]
    fn a_child_that_ends_by_itself_while_it_is_ended_is_no_failure() {
        let hooks = Hooks {
            write_dump: whole_dumps(),
            // It ends by itself just before the call, which then fails.
            end_hung: |process| {
                process.terminate(7)?;
                assert!(process.wait_until(Instant::now() + LONG)?);
                Err(utai_supervise::Error {
                    call: "TerminateProcess",
                    os_error: 5,
                    cleanup: vec![],
                })
            },
            ..Hooks::default()
        };
        let child = Supervised::with(hooks, "silent\n", json!({"restart": "onFailure"}));
        let ended = child.until("proc.ended");
        assert_eq!(ended["exitCode"], "0x00000007");
        assert_eq!(ended["endClass"], "errorExit");
        assert_eq!(child.all("guardian.failed"), [json!(null); 0]);
        child.command("done");
        let second = until("no second end", || child.all("proc.ended").get(1).cloned());
        assert_eq!(second["f"]["endClass"], "cleanExit");
        assert_eq!(child.all("guardian.failed"), [json!(null); 0]);
        assert!(!child.shared.failed.load(Ordering::Acquire));
        child.end();
    }

    /// A process that a child started, held by the test. The child had printed its pid while it ran.
    struct Below(std::os::windows::io::OwnedHandle);
    impl Below {
        fn open(pid: u32) -> Self {
            use windows_sys::Win32::System::Threading::{
                OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
            };
            // SAFETY: A successful call gives one handle, which this value owns from then on.
            unsafe {
                let raw = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
                assert!(!raw.is_null(), "{}", io::Error::last_os_error());
                Self(std::os::windows::io::FromRawHandle::from_raw_handle(raw))
            }
        }
        fn end(&self, code: u32) {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::Threading::TerminateProcess;
            // SAFETY: The handle is held and has the right.
            assert_ne!(unsafe { TerminateProcess(self.0.as_raw_handle(), code) }, 0);
        }
        fn has_ended(&self) -> bool {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::Threading::WaitForSingleObject;
            // SAFETY: The handle is held and has the right.
            unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) == 0 }
        }
    }
    impl Supervised {
        /// Everything after this word in the output of every start of the child, once there are `count` lines with it.
        fn said(&self, word: &str, count: usize) -> Vec<String> {
            self.said_by("", word, count)
        }
        /// The same of the instances alone whose names begin so.
        fn said_by(&self, instance: &str, word: &str, count: usize) -> Vec<String> {
            until(&format!("nothing says {word}"), || {
                let files = fs::read_dir(self.folder.join("logs")).unwrap();
                let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
                // One start has one file here, and there are fewer than ten.
                files.sort();
                files.retain(|path| {
                    let name = path.file_name().unwrap().to_string_lossy();
                    name.starts_with(instance) && name.contains(".stdio.")
                });
                let text: String = files
                    .iter()
                    .map(|path| fs::read_to_string(path).unwrap())
                    .collect();
                let word = format!("out {word} ");
                let lines = text
                    .split_inclusive('\n')
                    .filter(|line| line.ends_with('\n'));
                let said: Vec<_> = lines
                    .filter_map(|line| {
                        utai_log::without_time(line)
                            .strip_prefix(&word)
                            .map(|rest| rest.trim_end().to_owned())
                    })
                    .collect();
                (said.len() >= count).then_some(said)
            })
        }
        /// The process that the child started as the last one of `count`.
        fn below(&self, count: usize) -> Below {
            Below::open(self.said("started", count)[count - 1].parse().unwrap())
        }
        fn record(&self) -> Arc<Record> {
            self.shared.records.lock().unwrap()[0].clone()
        }
    }

    #[test]
    fn the_next_start_of_a_shell_finds_free_what_the_last_one_left_held() {
        // Without a goodbye an exit with 0 is a failure too. The other role has no job for its start, so what it leaves goes
        // on.
        for (role, code) in [("shell", 7), ("shell", 0), ("test", 7)] {
            let more = json!({"role": role, "restart": "onFailure", "readyTimeoutMs": 120_000});
            let child = Supervised::with(Hooks::default(), "ready\nstart hold held\n", more);
            child.said("holds", 1);
            child.record().process.terminate(code).unwrap();
            if role == "shell" {
                child.said("holds", 2);
            } else {
                // A sharing violation.
                assert_eq!(child.said("held-by-another", 1), ["32"]);
            }
            assert_eq!(child.all("job.notEmpty"), [json!(null); 0], "{role}");
            child.command("done");
            child.end();
        }
    }

    #[test]
    fn the_loop_goes_on_while_a_start_waits_for_what_the_last_one_left() {
        let hooks = Hooks {
            // As if it took long to go.
            end_left: |_| Ok(()),
            left_wait: LONG,
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "onFailure"});
        let child = Supervised::with(hooks, "ready\nstart idle\n", more);
        let below = child.below(1);
        child.record().process.terminate(7).unwrap();
        assert_eq!(child.until("proc.restarting")["backoffMs"], 0);
        looks_go_by(&looks, 4);
        assert_eq!(child.all("proc.started").len(), 1);
        assert!(!below.has_ended());
        below.end(1);
        until("it does not start again", || {
            (child.all("proc.started").len() == 2).then_some(())
        });
        child.command("done");
        child.end();
    }

    #[test]
    fn a_start_does_not_wait_for_ever_for_what_the_last_one_left() {
        let hooks = Hooks {
            end_left: |_| Ok(()),
            left_wait: Duration::from_millis(100),
            ..Hooks::default()
        };
        let more = json!({"role": "shell", "restart": "onFailure"});
        let child = Supervised::with(hooks, "ready\nstart idle\n", more);
        let idle: u32 = child.said("started", 1)[0].parse().unwrap();
        child.record().process.terminate(7).unwrap();
        child.until("job.notEmpty");
        // The log names them twice: when the guardian ends them, and when it no longer waits.
        for (event, level) in [("job.leftRunning", "info"), ("job.notEmpty", "warn")] {
            let line = &child.all(event)[0];
            assert_eq!(line["lvl"], level);
            let left = &line["f"];
            assert_eq!(
                (&left["role"], &left["instance"]),
                (&json!("shell"), &json!("child"))
            );
            let processes = left["processes"].as_array().unwrap();
            let named = processes.iter().find(|process| process["pid"] == idle);
            let named = named.unwrap_or_else(|| panic!("{event}: {processes:?}"));
            assert_eq!(named["imageName"], "test-third-party.exe");
            let start = named["processStartTime"].as_str().unwrap();
            assert!(start.parse::<u64>().is_ok_and(|time| time > 0), "{start}");
        }
        until("it does not start again", || {
            (child.all("proc.started").len() == 2).then_some(())
        });
        child.command("done");
        child.end();
    }

    #[test]
    fn the_time_for_what_a_shell_left_begins_when_the_shell_has_gone() {
        let hooks = Hooks {
            left_wait: Duration::from_millis(100),
            ..nothing_goes()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "onFailure"});
        // The other one keeps the loop going.
        let child = Supervised::before(hooks, "ready\nstart idle\n", more, &["other"]);
        let idle: u32 = child.said("started", 1)[0].parse().unwrap();
        let shell = child.record_of("child");
        child.command("silent");
        child.waits_for("proc.notRestarted", 1);
        looks_go_by(&looks, 3);
        assert_eq!(child.all("job.notEmpty"), [json!(null); 0]);
        child.command("beat");
        goes(&shell);
        child.waits_for("job.notEmpty", 1);
        // The lines about its own end name the shell, and these name what it left.
        for event in ["job.leftRunning", "job.notEmpty"] {
            let lines = child.all(event);
            assert_eq!(lines.len(), 1, "{lines:?}");
            let processes = lines[0]["f"]["processes"].as_array().unwrap();
            let is_there = |pid: u32| processes.iter().any(|process| process["pid"] == pid);
            assert!(
                is_there(idle) && !is_there(shell.process.pid()),
                "{lines:?}"
            );
        }
        until("it does not start again", || {
            (child.starts_of("child") == 2).then_some(())
        });
        child.shared.tell(Event::Quit("test"));
        child.end();
    }

    #[test]
    fn what_a_shell_left_running_goes_on_until_the_dump_of_its_hang_is_over() {
        let (begins, begun) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let (begins, released) = (Mutex::new(begins), Mutex::new(released));
        let hooks = Hooks {
            write_dump: Arc::new(
                move |process: &Process, mut file: &fs::File, _, _: &dyn Fn() -> bool| {
                    begins.lock().unwrap().send(()).unwrap();
                    let _ = released.lock().unwrap().recv_timeout(LONG);
                    let dump = crate::crash::tests::whole_dump(process.pid());
                    io::Write::write_all(&mut file, &dump).unwrap();
                    Ok(utai_supervise::DumpSource::Snapshot)
                },
            ),
            dump_limit: LONG,
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell"});
        let child = Supervised::with(hooks, "ready\nstart idle\nsilent\n", more);
        let below = child.below(1);
        begun.recv_timeout(LONG).unwrap();
        child.record().process.terminate(7).unwrap();
        looks_go_by(&looks, 3);
        assert!(!below.has_ended());
        assert_eq!(child.all("proc.ended"), [json!(null); 0]);
        drop(release);
        until("it goes on after the dump", || {
            below.has_ended().then_some(())
        });
        assert_eq!(child.until("proc.ended")["endClass"], "errorExit");
        assert_eq!(child.records()[0]["trigger"], "hangWatchdog");
        child.end();
    }

    #[test]
    fn what_becomes_of_the_processes_below_a_shell_does_not_wait_for_the_last_step_of_its_end() {
        static RELEASED: AtomicBool = AtomicBool::new(false);
        // Without a goodbye an exit with 0 is a failure too. The web engine of one that was closed gets its time from the
        // exit.
        for (command, code) in [(None, 7), (None, 0), (Some("done"), 0)] {
            RELEASED.store(false, Ordering::Release);
            let hooks = Hooks {
                // As if its output did not come to an end, which one of those processes can hold open.
                wait: |child, record, shared| {
                    let ended = wait_for_end(child, record, shared);
                    until("nothing releases the waiter", || {
                        RELEASED.load(Ordering::Acquire).then_some(())
                    });
                    ended
                },
                shell_wait: LONG,
                engine_wait: Duration::from_millis(100),
                ..Hooks::default()
            };
            let child = Supervised::with(hooks, "ready\nstart idle\n", json!({"role": "shell"}));
            let below = child.below(1);
            match command {
                Some(command) => child.command(command),
                None => child.record().process.terminate(code).unwrap(),
            }
            until("it goes on", || below.has_ended().then_some(()));
            assert_eq!(child.all("proc.ended"), [json!(null); 0]);
            assert_eq!(child.all("job.leftRunning").len(), 1);
            RELEASED.store(true, Ordering::Release);
            let ended = child.until("proc.ended");
            assert_eq!(ended["exitCode"], exit_code_text(code));
            child.end();
        }
    }

    #[test]
    fn the_loop_hears_of_an_exit_of_a_shell_with_0_once_everything_that_it_said_has_been_read() {
        let folder = crate::crash::tests::Folder::new();
        let job = Job::new().unwrap();
        let child = crate::crash::tests::idle_child(&job, &folder, "shell");
        let entry = json!({"role": "shell", "instance": "shell", "exe": "shell.exe"});
        let entry = serde_json::from_value(entry).unwrap();
        let record = Arc::new(Record::new(entry, child.process.clone(), None));
        let shared = folder.shared();
        let (sender, events) = mpsc::channel();
        assert!(shared.events.set(sender).is_ok());
        record.state.lock().unwrap().active_sessions = 1;
        thread::scope(|scope| {
            scope.spawn(|| wait_for_end(&child, &record, &shared));
            record.process.terminate(0).unwrap();
            assert!(record.process.wait_until(Instant::now() + LONG).unwrap());
            // Its goodbye is still on the way.
            thread::sleep(Duration::from_millis(100));
            let mut state = record.state.lock().unwrap();
            assert!(events.try_recv().is_err());
            state.active_sessions = 0;
            drop(state);
            record.changed.notify_all();
            let told = events.recv_timeout(LONG).unwrap();
            assert!(matches!(told, Event::Exited(_)));
        });
    }

    impl Supervised {
        /// The line of the first end of this instance, once there is one.
        fn end_of(&self, instance: &str) -> Value {
            until(&format!("{instance} has not ended"), || {
                let mut ends = self.all("proc.ended").into_iter();
                ends.find(|end| end["f"]["instance"] == instance)
            })
        }
        /// Waits for the end of the loop. Core and audio were told once to end and did so, and after its first start nothing
        /// was started.
        fn ends_in_order(&self, source: &str) {
            until("the loop goes on", || {
                self.supervising.is_finished().then_some(())
            });
            let begun: Vec<_> = self.all("quit.begun").into_iter().collect();
            assert_eq!(begun.len(), 1, "{begun:?}");
            assert_eq!(begun[0]["f"], json!({"source": source}));
            let told = self.said("heard session.shutdown", 2).into_iter();
            let told: Vec<Value> = told.map(|word| word.parse().unwrap()).collect();
            let shutdown = json!({"reason": "userQuit", "deadlineMs": 4000});
            assert_eq!(told, [shutdown.clone(), shutdown]);
            for instance in ["core", "audio"] {
                assert_eq!(self.end_of(instance)["f"]["endClass"], "cleanExit");
            }
            assert_eq!(self.all("proc.overdue"), [json!(null); 0]);
        }
    }

    #[test]
    fn the_goodbye_of_a_shell_ends_core_audio_and_the_program_whatever_the_shell_does_then() {
        for (crashes, class) in [(false, "cleanExit"), (true, "nativeCrash")] {
            let hooks = Hooks {
                end_wait: LONG,
                ..Hooks::default()
            };
            let child = Supervised::program(hooks, "ready\n");
            child.record_of("audio");
            if crashes {
                let shell = child.record_of("child");
                child.command("goodbye");
                child.until("quit.begun");
                shell.process.terminate(0xC000_0005).unwrap();
            } else {
                child.command("done");
            }
            child.ends_in_order("shell");
            assert_eq!(child.end_of("child")["f"]["endClass"], class);
            // Its plan entry says `onFailure`.
            assert_eq!(child.all("proc.restarting"), [json!(null); 0]);
            assert_eq!(child.all("proc.started").len(), 3);
            child.end();
        }
    }

    #[test]
    fn a_shell_that_ends_without_a_goodbye_does_not_end_the_program() {
        let hooks = Hooks::default();
        let looks = hooks.looks.clone();
        let child = Supervised::program(hooks, "ready\n");
        let audio = child.record_of("audio");
        child.record_of("child").process.terminate(0).unwrap();
        assert_eq!(child.end_of("child")["f"]["endClass"], "silentExit");
        until("it does not start again", || {
            (child.all("proc.started").len() == 4).then_some(())
        });
        looks_go_by(&looks, 2);
        assert_eq!(child.all("quit.begun"), [json!(null); 0]);
        assert!(audio.process.is_running().unwrap());
        drop(audio);
        child.command("done");
        child.end();
    }

    #[test]
    fn a_core_that_does_not_end_with_the_program_in_time_is_ended_once_while_a_shell_has_longer() {
        static EXITED: AtomicBool = AtomicBool::new(false);
        static RELEASED: AtomicBool = AtomicBool::new(false);
        let hooks = Hooks {
            end_wait: Duration::from_millis(100),
            shell_wait: LONG,
            wait: |child, record, shared| {
                let released = || {
                    until("nothing releases the waiter", || {
                        RELEASED.load(Ordering::Acquire).then_some(())
                    });
                };
                // The loop does not hear that core has gone, and only the last step of the end of audio is missing.
                if record.entry.role.0 == Role::CORE {
                    released();
                }
                let ended = wait_for_end(child, record, shared);
                if record.entry.role.0 == Role::AUDIO {
                    EXITED.store(true, Ordering::Release);
                    released();
                }
                ended
            },
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        // Without a link to the guardian nothing tells them to end.
        let others = ["core", "audio"].map(|role| {
            json!({"role": role, "instance": role, "exe": test_child(), "args": ["idle"], "connects": false})
        });
        let child = Supervised::plan(hooks, "ready\n", json!({"role": "shell"}), others);
        let [shell, core, audio] =
            ["child", "core", "audio"].map(|instance| child.record_of(instance));
        audio.process.terminate(7).unwrap();
        until("audio does not end", || {
            EXITED.load(Ordering::Acquire).then_some(())
        });
        // The shell says goodbye and stays.
        child.command("goodbye");
        child.until("proc.overdue");
        assert!(core.process.wait_until(Instant::now() + LONG).unwrap());
        assert_eq!(core.process.exit_code().unwrap(), Some(1));
        looks_go_by(&looks, 3);
        assert!(shell.process.is_running().unwrap());
        assert!(!child.supervising.is_finished());
        RELEASED.store(true, Ordering::Release);
        child.command("done");
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        let overdue = child.all("proc.overdue");
        assert_eq!(overdue.len(), 1, "{overdue:?}");
        assert_eq!(overdue[0]["lvl"], "warn");
        assert_eq!(overdue[0]["f"]["instance"], "core");
        assert_eq!(child.end_of("child")["f"]["endClass"], "cleanExit");
        drop((shell, core, audio));
        child.end();
    }

    #[test]
    fn a_shell_that_stays_after_its_goodbye_is_ended() {
        let product = Hooks::default();
        let limits = [product.end_wait, product.shell_wait, product.engine_wait];
        assert_eq!(limits.map(|limit| limit.as_secs()), [6, 15, 15]);
        let hooks = Hooks {
            end_wait: LONG,
            shell_wait: Duration::from_millis(100),
            ..product
        };
        let child = Supervised::with(hooks, "ready\n", json!({"role": "shell"}));
        let shell = child.record_of("child");
        child.command("goodbye");
        until("the loop goes on", || {
            child.supervising.is_finished().then_some(())
        });
        let overdue = child.all("proc.overdue");
        assert_eq!(overdue.len(), 1, "{overdue:?}");
        assert_eq!(overdue[0]["f"]["instance"], "child");
        assert!(shell.process.wait_until(Instant::now() + LONG).unwrap());
        assert_eq!(shell.process.exit_code().unwrap(), Some(1));
        drop(shell);
        child.end();
    }

    #[test]
    fn a_shell_that_windows_takes_down_when_its_time_is_over_is_no_failure() {
        fn refused(os_error: u32) -> utai_supervise::Result<()> {
            Err(utai_supervise::Error {
                call: "TerminateProcess",
                os_error,
                cleanup: vec![],
            })
        }
        // What Windows says of a process that it takes down already, and another failure as the control.
        for (end_overdue, failures) in [
            ((|_| refused(5)) as EndProcess, 0),
            ((|_| refused(6)) as EndProcess, 1),
        ] {
            let hooks = Hooks {
                shell_wait: Duration::from_millis(100),
                end_overdue,
                ..Hooks::default()
            };
            let child = Supervised::with(hooks, "ready\n", json!({"role": "shell"}));
            child.command("goodbye");
            until("the loop goes on", || {
                child.supervising.is_finished().then_some(())
            });
            assert_eq!(child.all("proc.overdue").len(), 1);
            assert_eq!(child.all("guardian.failed").len(), failures);
            child.end();
        }
    }

    /// Core, and an audio process that connects once the test has made the file `now`.
    fn with_a_late_audio() -> [Value; 2] {
        [("core", None), ("audio", Some("now"))].map(|(role, after)| {
            let mut args = vec!["connect"];
            args.extend(after.iter().flat_map(|file| ["--after", *file]));
            json!({"role": role, "instance": role, "exe": test_child(), "args": args, "connects": true})
        })
    }

    #[test]
    fn a_child_that_connects_after_the_program_began_to_end_is_told_so() {
        let hooks = Hooks {
            end_wait: LONG,
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "onFailure"});
        let mut others = with_a_late_audio();
        others[1]["readyTimeoutMs"] = json!(3000);
        let child = Supervised::plan(hooks, "ready\n", more, others);
        until("audio does not run", || {
            (child.all("proc.started").len() == 3).then_some(())
        });
        child.command("done");
        child.end_of("core");
        // Longer than it may take until it is ready. But no silence is judged any more.
        looks_go_by(&looks, 8);
        assert!(!child.supervising.is_finished());
        let mut events = child.events().into_iter();
        assert!(events.any(|event| event == "quit.begun"));
        assert!(!events.any(|event| event == "proc.hang"));
        fs::write(child.folder.join("now"), "").unwrap();
        child.ends_in_order("shell");
        child.end();
    }

    #[test]
    fn a_restart_that_waits_does_not_come_once_the_program_ends() {
        let hooks = Hooks {
            // It waits for what the shell left running, which the end of the program does not wait for.
            end_left: |_| Ok(()),
            left_wait: LONG,
            end_wait: LONG,
            ..Hooks::default()
        };
        let child = Supervised::program(hooks, "ready\nstart idle\n");
        child.said("started", 1);
        child.record_of("audio");
        child.record_of("child").process.terminate(7).unwrap();
        child.until("proc.restarting");
        child.shared.tell(Event::Quit("test"));
        child.ends_in_order("test");
        assert_eq!(child.all("proc.started").len(), 3);
        child.end();
    }

    #[test]
    fn the_program_ends_when_the_web_engine_of_a_shell_that_was_closed_has_ended() {
        let hooks = Hooks {
            end_wait: LONG,
            engine_wait: LONG,
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::program(hooks, "ready\nstart idle\n");
        let engine = child.below(1);
        child.record_of("audio");
        child.command("done");
        // Nobody waits for the engine: neither core and audio, nor what the log says of them.
        for instance in ["child", "core", "audio"] {
            assert_eq!(child.end_of(instance)["f"]["endClass"], "cleanExit");
        }
        looks_go_by(&looks, 2);
        assert!(!child.supervising.is_finished());
        assert!(!engine.has_ended());
        engine.end(0);
        child.ends_in_order("shell");
        assert_eq!(child.all("job.leftRunning"), [json!(null); 0]);
        child.end();
    }

    #[test]
    fn a_web_engine_that_does_not_end_is_ended_with_the_program() {
        // How long it gets, and whether Windows signs the user out, which gives it no time.
        let cases: [(_, SignsOut); 2] = [(Duration::from_millis(100), || false), (LONG, || true)];
        for (engine_wait, signs_out) in cases {
            let hooks = Hooks {
                end_wait: LONG,
                engine_wait,
                signs_out,
                ..Hooks::default()
            };
            let child = Supervised::program(hooks, "ready\nstart idle\n");
            let idle: u32 = child.said("started", 1)[0].parse().unwrap();
            let engine = child.below(1);
            child.record_of("audio");
            child.command("done");
            child.ends_in_order("shell");
            let left = &child.all("job.leftRunning")[0]["f"];
            assert_eq!(left["instance"], "child");
            let processes = left["processes"].as_array().unwrap();
            assert!(
                processes.iter().any(|process| process["pid"] == idle),
                "{left}"
            );
            until("it outlives the guardian", || {
                engine.has_ended().then_some(())
            });
            child.end();
        }
    }

    #[test]
    fn a_shell_that_windows_ends_at_a_sign_out_ends_the_program_without_a_goodbye() {
        assert!(!crate::report::signs_out());
        let hooks = Hooks {
            end_wait: LONG,
            signs_out: || true,
            ..Hooks::default()
        };
        let child = Supervised::program(hooks, "ready\n");
        child.record_of("audio");
        child.record_of("child").process.terminate(1).unwrap();
        child.ends_in_order("sessionEnd");
        assert_eq!(child.all("proc.started").len(), 3);
        child.end();
        // So does the first end of any other child, however it ended.
        let hooks = Hooks {
            signs_out: || true,
            ..Hooks::default()
        };
        let child = Supervised::start(hooks, "done\n");
        assert_eq!(child.until("quit.begun")["source"], "sessionEnd");
        child.end();
    }

    /// A report process without a window: a test child that says what it hears and presses what the test writes. Its
    /// commands stand in the folder of the run, where the guardian starts its children.
    fn report_child(args: &[&str]) -> Result<(Entry, PathBuf), &'static str> {
        let entry = Entry {
            args: args.iter().copied().map(Into::into).collect(),
            ready_timeout_ms: LONG.as_millis() as u64,
            ..Entry::report(test_child())
        };
        Ok((entry, test_child()))
    }
    fn with_a_report() -> Hooks {
        Hooks {
            end_wait: LONG,
            // No start is slow and no report comes too late, however busy the machine is.
            patience: LONG,
            report_wait: LONG,
            report: report_child(&["connect", "--commands", "report.commands"]),
            ..Hooks::default()
        }
    }
    impl Supervised {
        /// As [`Self::program`], with the policy and the link of the shell as the plan of the product has them.
        fn product(hooks: Hooks, commands: &str) -> Self {
            let others = ["core", "audio"].map(|role| {
                json!({"role": role, "instance": role, "exe": test_child(), "args": ["connect"], "connects": true})
            });
            let more = json!({"role": "shell", "restart": "never", "connects": false});
            Self::plan(hooks, commands, more, others)
        }
        /// The shell, once its window is open. One without a link in its plan entry is ready before that.
        fn open(&self) -> Arc<Record> {
            let record = self.record_of("child");
            until("no window is open", || {
                record.state.lock().unwrap().shown.then_some(())
            });
            record
        }
        /// What the report processes were told to show, once that is so much.
        fn shows(&self, count: usize) -> Vec<Value> {
            let said = self.said("heard report.show", count).into_iter();
            said.map(|show| show.parse().unwrap()).collect()
        }
        /// The number and the state of each.
        fn states(&self, count: usize) -> Vec<(u64, String)> {
            let state = |show: Value| {
                let state = show["state"].as_str().unwrap();
                (show["number"].as_u64().unwrap(), state.to_owned())
            };
            self.shows(count).into_iter().map(state).collect()
        }
        /// Adds a line to a file of commands in the folder of the run.
        fn tells(&self, commands: &str, command: &str) {
            let mut commands = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.folder.join(commands))
                .unwrap();
            io::Write::write_all(&mut commands, format!("{command}\n").as_bytes()).unwrap();
        }
        fn press(&self, button: &str, number: u32) {
            let pressed = json!({"button": button, "number": number});
            self.tells("report.commands", &format!("press {pressed}"));
        }
        fn waits_for(&self, event: &str, count: usize) -> Vec<Value> {
            until(&format!("not {count} {event}"), || {
                Some(self.all(event)).filter(|lines| lines.len() >= count)
            })
        }
        /// The instances whose processes have started, in this order.
        fn started(&self) -> Vec<Value> {
            let started = self.all("proc.started").into_iter();
            started.map(|line| line["f"]["instance"].clone()).collect()
        }
        /// The instances whose processes have ended, in this order, and how.
        fn ends(&self) -> Vec<(Value, Value)> {
            let ends = self.all("proc.ended").into_iter();
            ends.map(|end| (end["f"]["instance"].clone(), end["f"]["endClass"].clone()))
                .collect()
        }
        fn waits_for_its_end(&self) {
            until("the loop goes on", || {
                self.supervising.is_finished().then_some(())
            });
        }
        /// Waits until this is in the last thing that the children heard.
        fn hears(&self, word: &str) {
            until(&format!("the last word is not {word}"), || {
                let last = self.said("heard", 1).pop();
                last.filter(|last| last.contains(word))
            });
        }
    }
    fn said_state(number: u64, state: &str) -> (u64, String) {
        (number, state.into())
    }

    #[test]
    fn the_report_follows_the_interface_and_a_press_counts_only_for_what_it_shows() {
        let hooks = with_a_report();
        let looks = hooks.looks.clone();
        let child = Supervised::product(hooks, "ready\n");
        child.record_of("audio");
        // While the interface is well there is no report process at all.
        looks_go_by(&looks, 2);
        assert_eq!(child.started(), ["child", "core", "audio"]);
        child.open().process.terminate(7).unwrap();
        let closed = json!({"number": 1, "state": "closed", "stop": "offered", "tryAgain": true, "goesOn": true,
            "audioRuns": true});
        assert_eq!(child.shows(1), [closed]);
        // A press for something else does nothing.
        child.press("tryAgain", 0);
        child.press("close", 0);
        let ignored = child.waits_for("report.pressIgnored", 2);
        assert_eq!(
            ignored[0]["f"],
            json!({"button": "tryAgain", "number": 0}),
            "{ignored:?}"
        );
        assert_eq!(child.started(), ["child", "core", "audio", "report"]);
        assert_eq!(child.all("quit.begun"), [json!(null); 0]);
        // One for what is there starts the interface, once.
        child.press("tryAgain", 1);
        child.press("tryAgain", 1);
        child.waits_for("report.pressIgnored", 3);
        child.said("heard report.hide", 1);
        let states = child.states(2);
        assert_eq!(states, [said_state(1, "closed"), said_state(2, "away")]);
        let started = ["child", "core", "audio", "report", "child"];
        assert_eq!(child.started(), started);
        assert_eq!(child.all("proc.startAgain").len(), 1);
        // Core hears of the interface and nothing of the report process.
        let heard = child.said("heard proc.started", 2).join("");
        assert!(heard.contains("child") && !heard.contains("report"));
        // Exit counts whatever was on the screen. The report process has nothing to say, so it ends with the others.
        child.press("exit", 2);
        child.waits_for_its_end();
        assert_eq!(child.until("quit.begun")["source"], "report");
        assert_eq!(child.shows(2).len(), 2);
        let mut ends = child.ends().split_off(1);
        ends.sort_by_key(|(instance, _)| instance.to_string());
        let clean = |instance| (json!(instance), json!("cleanExit"));
        assert_eq!(ends, ["audio", "core", "report"].map(clean));
        child.end();
    }

    #[test]
    fn a_shell_hears_why_core_stays_off_at_once_or_when_it_is_linked_and_nothing_else() {
        let child = Supervised::product(with_a_report(), "ready\n");
        // What the processes of the shell heard.
        let heard = |count: usize| {
            until("the shell hears nothing", || {
                let files = fs::read_dir(child.folder.join("logs")).unwrap();
                let mut files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
                files.sort();
                let text = files.iter().filter_map(|path| {
                    let name = path.file_name()?.to_str()?;
                    let is_its = name.starts_with("child.") && name.contains(".stdio.");
                    is_its.then(|| fs::read_to_string(path).unwrap())
                });
                let text: String = text.collect();
                let heard = text
                    .split_inclusive('\n')
                    .filter(|line| line.ends_with('\n'));
                let heard = heard.filter_map(|line| line.trim_end().split_once(" out heard "));
                let heard: Vec<_> = heard.map(|(_, heard)| heard.to_owned()).collect();
                (heard.len() >= count).then_some(heard)
            })
        };
        let shell = child.open();
        // Core hears of that, and tells the windows itself what it means for them.
        child.record_of("audio").process.terminate(7).unwrap();
        child.said("heard proc.ended", 1);
        child.record_of("core").process.terminate(7).unwrap();
        let first = heard(1);
        let ended = first[0].strip_prefix("proc.ended ").unwrap();
        let ended: Value = serde_json::from_str(ended).unwrap();
        assert_eq!(ended["role"], "core");
        assert_eq!(ended["exitCode"], "0x00000007");
        assert_eq!(ended["error"]["code"], "PROC_STAYS_OFF");
        // The next shell cannot have seen it.
        shell.process.terminate(7).unwrap();
        child.shows(1);
        child.press("tryAgain", 1);
        assert_eq!(heard(2), [first[0].clone(), first[0].clone()]);
        child.press("exit", 1);
        child.waits_for_its_end();
        assert_eq!(heard(2).len(), 2);
        drop(shell);
        child.end();
    }

    impl Supervised {
        /// What the loop answers to core that asks for one more start of this instance: `ok` or a code.
        fn answers_a_start_of(&self, instance: &str) -> String {
            let (send, answer) = mpsc::channel();
            let answered = move |answer: Result<(), ErrorObject>| {
                send.send(answer.map_or_else(|error| error.code, |()| "ok".into()))
                    .unwrap();
            };
            self.shared
                .tell(Event::StartAgain(instance.into(), Box::new(answered)));
            answer.recv_timeout(LONG).unwrap()
        }
        fn starts_of(&self, instance: &str) -> usize {
            let started = self.started().into_iter();
            started.filter(|started| started == instance).count()
        }
    }

    #[test]
    fn core_gets_one_start_for_each_time_that_it_asks_for_an_audio_that_stays_off() {
        let hooks = Hooks {
            // No restart counts against the budget, as if every start had taken long.
            restart_window: Duration::ZERO,
            ..Hooks::default()
        };
        // No process of audio is ever ready.
        let args = |commands| json!(["connect", "--commands", commands]);
        let others = [
            json!({"role": "core", "instance": "core", "exe": test_child(), "args": args("core.commands"),
                "connects": true}),
            json!({"role": "audio", "instance": "sound", "exe": test_child(), "args": ["exitCode", "1"],
                "connects": true, "restart": "onFailure"}),
        ];
        let child = Supervised::plan(hooks, "startAgain sound\n", json!({}), others);
        child.waits_for("proc.notRestarted", 1);
        assert_eq!(child.starts_of("sound"), 4);
        for more in 1..=2 {
            child.tells("core.commands", "startAgain sound");
            assert_eq!(child.waits_for("proc.startAgain", more).len(), more);
            let stays = child.waits_for("proc.notRestarted", 1 + more);
            // What was before still counts.
            assert_eq!(stays[more]["f"]["reason"], "neverReady");
            let params = json!({"component": "audio", "starts": 4 + more});
            assert_eq!(stays[more]["f"]["error"]["params"], params);
            assert_eq!(child.starts_of("sound"), 4 + more);
        }
        assert_eq!(
            child.all("proc.startAgain")[0]["f"],
            json!({"role": "audio", "instance": "sound"})
        );
        // Core hears of each of these starts, and of the end that says why audio stays off again.
        let heard = child.said("heard proc.started", 4).into_iter();
        assert!(heard.filter(|heard| heard.contains("sound")).count() >= 2);
        // Core has no other instance to ask for, and nobody but core can ask.
        child.tells("core.commands", "startAgain child");
        child.tells("core.commands", "startAgain audio");
        let said = child.said("start-again", 5);
        let unknown = "error 1 IPC_FRAME_MALFORMED";
        let (others, own): (Vec<_>, _) = (said.iter()).partition(|said| said.contains("-32601"));
        assert_eq!(own, ["ok", "ok", unknown, unknown], "{said:?}");
        assert_eq!(others.len(), 1, "{said:?}");
        child.shared.tell(Event::Quit("test"));
        child.end();
    }

    #[test]
    fn an_audio_that_runs_or_is_about_to_start_gets_no_second_process_and_the_policy_allows_one_more()
     {
        let child = Supervised::product(Hooks::default(), "ready\n");
        let first = child.record_of("audio");
        assert_eq!(child.answers_a_start_of("audio"), "ok");
        assert_eq!(child.all("proc.startAgain"), [json!(null); 0]);
        first.process.terminate(7).unwrap();
        child.said("heard proc.ended", 1);
        // Two windows ask at the same time.
        let answers = [(); 2].map(|()| child.answers_a_start_of("audio"));
        assert_eq!(answers, ["ok", "ok"]);
        let ready = child.waits_for("proc.ready", 4);
        assert_eq!(ready[3]["f"]["instance"], "audio", "{ready:?}");
        assert_eq!(child.answers_a_start_of("audio"), "ok");
        assert_eq!(child.starts_of("audio"), 2);
        assert_eq!(child.all("proc.startAgain").len(), 1);
        // Once the program ends nothing starts any more.
        child.shared.tell(Event::Quit("test"));
        assert_eq!(child.answers_a_start_of("audio"), "IPC_TIMEOUT");
        child.end();
    }

    #[test]
    fn an_audio_whose_end_nobody_knows_is_not_started_beside_it() {
        static STARTED: Mutex<Vec<Arc<Record>>> = Mutex::new(Vec::new());
        let hooks = Hooks {
            write_dump: whole_dumps(),
            // As if a debugger held it, which never answers.
            end_hung: |_| Ok(()),
            not_ending: Duration::from_secs(1),
            wait: |child, record, shared| {
                STARTED.lock().unwrap().push(record.clone());
                wait_for_end(child, record, shared)
            },
            ..Hooks::default()
        };
        let more = json!({"role": "audio", "restart": "onFailure"});
        // The other one keeps the loop going.
        let child = Supervised::before(hooks, "silent\n", more, &["other"]);
        assert_eq!(child.until("proc.notRestarted")["reason"], "unknown");
        assert_eq!(child.answers_a_start_of("child"), "PROC_NOT_ENDING");
        assert_eq!(child.starts_of("child"), 1);
        assert_eq!(child.all("proc.startAgain"), [json!(null); 0]);
        // Once it has gone it comes back by itself, and a request is no second start.
        goes(&STARTED.lock().unwrap().remove(0));
        child.until("proc.restarting");
        assert_eq!(child.answers_a_start_of("child"), "ok");
        assert_eq!(child.all("proc.startAgain"), [json!(null); 0]);
        until("no next start", || {
            (child.starts_of("child") == 2).then_some(())
        });
        child.shared.tell(Event::Quit("test"));
        child.end();
        STARTED.lock().unwrap().clear();
    }

    /// Core and audio, which do what the test writes into `core.commands` and `audio.commands`. Audio starts again after a
    /// failure.
    fn with_an_audio_that_obeys() -> [Value; 2] {
        [("core", "never"), ("audio", "onFailure")].map(|(role, restart)| {
            let args = json!(["connect", "--commands", format!("{role}.commands")]);
            json!({"role": role, "instance": role, "exe": test_child(), "args": args, "connects": true,
                "restart": restart})
        })
    }
    impl Supervised {
        /// What the audio processes were asked, once that is so much.
        fn stops(&self, count: usize) -> Vec<Value> {
            self.stops_for("audio", count)
        }
        /// The same of core or of audio.
        fn stops_for(&self, role: &str, count: usize) -> Vec<Value> {
            let said = self.said_by(role, "heard transport.stopAll", count);
            let asked = said.iter().map(|asked| serde_json::from_str(asked));
            asked.map(Result::unwrap).collect()
        }
        /// The number of each report, and what it says of the Stop.
        fn stages(&self, count: usize) -> Vec<(u64, String)> {
            let stage = |show: Value| {
                let stop = show["stop"].as_str().unwrap();
                (show["number"].as_u64().unwrap(), stop.to_owned())
            };
            self.shows(count).into_iter().map(stage).collect()
        }
    }
    fn stop_all(stops: u32) -> Value {
        json!({"stops": stops})
    }

    #[test]
    fn a_stop_of_the_report_reaches_audio_and_the_report_says_when_it_is_over() {
        let hooks = Hooks {
            stop_wait: LONG,
            ..with_a_report()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        let child = Supervised::plan(hooks, "ready\n", more, with_an_audio_that_obeys());
        // The first word to audio, before anybody has asked for a Stop.
        assert_eq!(child.stops(1), [stop_all(0)]);
        child.open().process.terminate(7).unwrap();
        assert_eq!(child.stages(1), [said_state(1, "offered")]);
        // A Stop counts also if it was pressed for something else.
        child.press("stop", 0);
        assert_eq!(child.stops(2)[1], stop_all(1));
        assert_eq!(child.stages(2)[1], said_state(1, "asked"));
        // The loop waits for no answer.
        looks_go_by(&looks, 2);
        assert_eq!(child.all("stop.answered"), [json!(null); 0]);
        child.tells("audio.commands", "answer {\"stopped\": true}");
        assert_eq!(child.stages(3)[2], said_state(1, "stopped"));
        // The next one, which audio does not follow.
        child.press("stop", 1);
        assert_eq!(child.stops(3)[2], stop_all(2));
        assert_eq!(child.stages(4)[3], said_state(1, "asked"));
        child.tells("audio.commands", "answer {\"stopped\": false}");
        assert_eq!(child.stages(5)[4], said_state(1, "failed"));
        // Core hears of both from audio, and not from the guardian.
        let asked = [1, 2].map(|stops| json!({"stops": stops, "told": "audio"}));
        let said = child.all("stop.asked").into_iter();
        assert_eq!(
            said.map(|line| line["f"].clone()).collect::<Vec<_>>(),
            asked
        );
        assert_eq!(child.stops_for("core", 0), [json!(null); 0]);
        // The user wants silence, not another interface or an end.
        assert_eq!(child.started(), ["child", "core", "audio", "report"]);
        for event in ["quit.begun", "report.pressIgnored", "stop.unanswered"] {
            assert_eq!(child.all(event), [json!(null); 0]);
        }
        // Once the interface has been back, the next report offers a new Stop.
        child.press("tryAgain", 1);
        child.said("heard report.hide", 1);
        child.open().process.terminate(7).unwrap();
        until("the next report offers no Stop", || {
            (child.stages(7).last().unwrap().1 == "offered").then_some(())
        });
        // Core stops audio itself once it is asked to end, so nobody tells it of a Stop that audio leaves unanswered.
        child.press("stop", 1);
        child.stops(4);
        child.press("exit", 1);
        child.waits_for_its_end();
        assert_eq!(child.all("stop.passedOn"), [json!(null); 0]);
        child.end();
    }

    #[test]
    fn a_stop_that_finds_no_room_on_the_link_to_audio_has_failed_and_can_be_asked_for_again() {
        let hooks = Hooks {
            stop_wait: LONG,
            ..with_a_report()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        let child = Supervised::plan(hooks, "ready\n", more, with_an_audio_that_obeys());
        child.stops(1);
        child.record_of("core");
        let audio = child.record_of("audio");
        let works = until("audio has no link", || audio.link());
        child.open().process.terminate(7).unwrap();
        child.shows(1);
        let (full, _far) = unready_link();
        audio.linked(full.sender());
        child.press("stop", 1);
        let stages = ["offered", "failed"].map(|stage| said_state(1, stage));
        assert_eq!(child.stages(2), stages);
        // Core hears of it instead.
        assert_eq!(
            child.until("stop.asked"),
            json!({"stops": 1, "told": "core"})
        );
        child.press("stop", 1);
        assert_eq!(child.stops_for("core", 2), [1, 2].map(stop_all));
        let failed = child.until("session.notifyFailed");
        assert_eq!(
            (&failed["method"], &failed["instance"]),
            (&json!("transport.stopAll"), &json!("audio"))
        );
        // The next request has the count of all.
        audio.linked(works);
        child.press("stop", 1);
        assert_eq!(child.stops(2)[1], stop_all(3));
        assert_eq!(child.stages(3)[2], said_state(1, "asked"));
        // It is the second one on this link, as the last one to core is on that link. So both have the same id, and only
        // audio can say that the playback has stopped.
        child.tells("core.commands", "answer {\"stopped\": true}");
        looks_go_by(&looks, 4);
        child.tells("audio.commands", "answer {\"stopped\": false}");
        assert_eq!(child.stages(4)[3], said_state(1, "failed"));
        let answered = child.all("stop.answered");
        assert_eq!(answered.len(), 1, "{answered:?}");
        // The process has ended, but its link still takes what is sent.
        child.shared.tell(Event::Exited(audio.clone()));
        child.press("stop", 1);
        let asked = &child.waits_for("stop.asked", 4)[3]["f"];
        assert_eq!(*asked, json!({"stops": 4, "told": "core"}));
        audio.process.terminate(7).unwrap();
        child.end_of("audio");
        child.press("exit", 1);
        child.waits_for_its_end();
        drop(audio);
        child.end();
    }

    #[test]
    fn a_late_answer_of_an_audio_process_that_has_ended_is_none_to_a_stop_of_the_next_one() {
        let hooks = Hooks {
            stop_wait: LONG,
            ..with_a_report()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        let child = Supervised::plan(hooks, "ready\n", more, with_an_audio_that_obeys());
        child.stops(1);
        child.open().process.terminate(7).unwrap();
        child.shows(1);
        child.press("stop", 1);
        child.stops(2);
        // Only the end of audio ends every sound.
        child.record_of("core").process.terminate(7).unwrap();
        child.end_of("core");
        assert_eq!(child.all("stop.passedOn"), [json!(null); 0]);
        assert_eq!(child.stages(2).last().unwrap().1, "asked");
        let first = child.record_of("audio");
        first.process.terminate(7).unwrap();
        // The next process hears of that Stop first, and then of one of its own, with the same ids as the first one.
        child.stops(3);
        child.press("stop", 1);
        assert_eq!(child.stops(4)[3], stop_all(2));
        for id in 0..10 {
            let id = utai_ipc::Id::Number(id);
            (child.shared).tell(Event::StopAnswered(first.clone(), id, true));
        }
        looks_go_by(&looks, 2);
        assert_eq!(child.all("stop.answered"), [json!(null); 0]);
        child.tells("audio.commands", "answer {\"stopped\": true}");
        child.waits_for("stop.answered", 1);
        let stages = ["offered", "asked", "stopped", "asked", "stopped"];
        let expected = stages.map(|stage| said_state(1, stage));
        // While no audio process runs the report has other words for the same stage.
        until("the report does not follow both", || {
            let mut stages = child.stages(5);
            stages.dedup();
            (stages == expected).then_some(())
        });
        child.press("exit", 1);
        child.waits_for_its_end();
        drop(first);
        child.end();
    }

    #[test]
    fn without_an_answer_the_report_says_that_the_playback_did_not_stop_until_audio_has_ended() {
        assert_eq!(Hooks::default().stop_wait, Duration::from_secs(3));
        let hooks = Hooks {
            stop_wait: Duration::from_millis(100),
            ..with_a_report()
        };
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        let child = Supervised::plan(hooks, "ready\n", more, with_an_audio_that_obeys());
        child.stops(1);
        child.open().process.terminate(7).unwrap();
        child.shows(1);
        child.press("stop", 1);
        let stages = ["offered", "asked", "failed"].map(|stage| said_state(1, stage));
        assert_eq!(child.stages(3), stages);
        assert_eq!(child.waits_for("stop.unanswered", 1).len(), 1);
        // With its process every sound ends, whatever became of the request.
        child.record_of("audio").process.terminate(7).unwrap();
        until("the report does not say that it has stopped", || {
            (child.stages(4).last().unwrap().1 == "stopped").then_some(())
        });
        // The next audio process hears of it before it plays anything.
        assert_eq!(child.stops(3)[1..], [stop_all(1), stop_all(1)]);
        // Nobody knows whether the one that has ended told core of it.
        let passed_on = json!({"stops": 1, "told": "core"});
        assert_eq!(child.until("stop.passedOn"), passed_on);
        assert_eq!(child.stops_for("core", 1), [stop_all(1)]);
        child.press("exit", 1);
        child.waits_for_its_end();
        child.end();
    }

    #[test]
    fn a_stop_that_audio_did_not_answer_is_over_when_its_process_goes_late() {
        for again in [false, true] {
            let hooks = Hooks {
                write_dump: whole_dumps(),
                end_hung: |_| Ok(()),
                not_ending: Duration::from_secs(1),
                stop_wait: Duration::from_millis(100),
                ..with_a_report()
            };
            let looks = hooks.looks.clone();
            let more = json!({"role": "shell", "restart": "never", "connects": false});
            let mut others = with_an_audio_that_obeys();
            others[1]["heartbeatTimeoutMs"] = json!(3000);
            let child = Supervised::plan(hooks, "ready\n", more, others);
            child.stops(1);
            child.open().process.terminate(7).unwrap();
            child.shows(1);
            child.press("stop", 1);
            child.waits_for("stop.unanswered", 1);
            let audio = child.record_of("audio");
            child.tells("audio.commands", "silent");
            child.end_of("audio");
            if again {
                // Only core can take this one.
                child.press("stop", 1);
                assert_eq!(child.stops_for("core", 1), [stop_all(2)]);
                looks_go_by(&looks, 2);
            }
            // It may still run and sound, so the Stop is not over.
            assert_eq!(child.all("stop.passedOn"), [json!(null); 0]);
            assert_eq!(child.stages(3).last().unwrap().1, "failed");
            child.tells("audio.commands", "beat");
            goes(&audio);
            until("the report does not say that it has stopped", || {
                (child.stages(4).last().unwrap().1 == "stopped").then_some(())
            });
            // Core hears of each one once.
            let count = if again { 2 } else { 1 };
            assert_eq!(child.stops_for("core", 1), [stop_all(count)]);
            assert_eq!(child.all("stop.passedOn").len(), usize::from(!again));
            child.press("exit", 1);
            child.waits_for_its_end();
            child.end();
        }
    }

    #[test]
    fn a_stop_without_an_audio_process_that_is_linked_is_over_at_once_and_the_next_one_hears_of_it()
    {
        let hooks = Hooks {
            stop_wait: LONG,
            ..with_a_report()
        };
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        // Audio connects once this test lets it.
        let child = Supervised::plan(hooks, "ready\n", more, with_a_late_audio());
        let shell = child.open();
        child.waits_for("proc.started", 3);
        let core = child.record_of("core");
        shell.process.terminate(7).unwrap();
        child.shows(1);
        child.press("stop", 1);
        let stages = ["offered", "stopped"].map(|stage| said_state(1, stage));
        assert_eq!(child.stages(2), stages);
        // Until audio is linked, core hears of it from the guardian.
        assert_eq!(child.stops_for("core", 1), [stop_all(1)]);
        core.process.terminate(7).unwrap();
        child.end_of("core");
        child.press("stop", 1);
        let asked = child.waits_for("stop.asked", 2).into_iter();
        assert_eq!(
            asked.map(|line| line["f"].clone()).collect::<Vec<_>>(),
            [(1, "core"), (2, "nobody")].map(|(stops, told)| json!({"stops": stops, "told": told}))
        );
        fs::write(child.folder.join("now"), "").unwrap();
        assert_eq!(child.stops(1), [stop_all(2)]);
        child.press("exit", 1);
        child.waits_for_its_end();
        drop(shell);
        child.end();
    }

    #[test]
    fn a_report_that_is_on_the_screen_says_that_the_program_ends_and_goes_last() {
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        // The end waits for audio until this test lets it connect.
        let child = Supervised::plan(with_a_report(), "ready\n", more, with_a_late_audio());
        let shell = child.open();
        child.waits_for("proc.started", 3);
        shell.process.terminate(7).unwrap();
        child.shows(1);
        child.press("exit", 1);
        // The user can press nothing any more, and nothing is told of exports that would go on.
        let ending = json!({"number": 2, "state": "ending", "stop": "none", "tryAgain": false, "goesOn": false,
            "audioRuns": false});
        assert_eq!(child.shows(2)[1], ending);
        // A press for it starts nothing.
        child.press("tryAgain", 2);
        child.waits_for("report.pressIgnored", 1);
        assert_eq!(child.all("proc.startAgain"), [json!(null); 0]);
        fs::write(child.folder.join("now"), "").unwrap();
        child.waits_for_its_end();
        let ends = child.ends();
        assert_eq!(ends.len(), 4, "{ends:?}");
        assert_eq!(ends[3], (json!("report"), json!("cleanExit")));
        assert_eq!(child.all("proc.overdue"), [json!(null); 0]);
        drop(shell);
        child.end();
    }

    #[test]
    fn a_report_on_the_screen_has_its_time_to_end_also_after_a_shell_that_took_long() {
        let hooks = Hooks {
            patience: Duration::from_secs(3),
            end_wait: Duration::from_secs(3),
            shell_wait: LONG,
            ..with_a_report()
        };
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        let child = Supervised::with(hooks, "ready\nsilent\n", more);
        child.hears("hung");
        let shell = child.open();
        // It says goodbye and stays, longer than any other child may.
        child.command("goodbye");
        child.hears("ending");
        looks_go_by(&looks, 8);
        shell.process.terminate(0).unwrap();
        child.waits_for_its_end();
        assert_eq!(child.all("proc.overdue"), [json!(null); 0]);
        let clean = |instance| (json!(instance), json!("cleanExit"));
        assert_eq!(child.ends(), ["child", "report"].map(clean));
        drop(shell);
        child.end();
    }

    #[test]
    fn a_state_that_could_not_be_sent_is_sent_later_and_the_log_says_so_once() {
        let hooks = with_a_report();
        let looks = hooks.looks.clone();
        let child = Supervised::product(hooks, "ready\n");
        child.record_of("audio");
        let core = child.record_of("core");
        child.open().process.terminate(7).unwrap();
        assert_eq!(child.shows(1)[0]["goesOn"], true);
        let report = child.record_of("report");
        let works = report.link().unwrap();
        let (full, _far) = unready_link();
        report.linked(full.sender());
        // Without core only the exports go on, so there is something new to say.
        core.process.terminate(7).unwrap();
        child.until("session.notifyFailed");
        looks_go_by(&looks, 3);
        let failed = child.all("session.notifyFailed");
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0]["f"]["method"], "report.show");
        assert_eq!(failed[0]["f"]["instance"], "report");
        assert_eq!(child.shows(1).len(), 1);
        report.linked(works);
        let closed = json!({"number": 1, "state": "closed", "stop": "offered", "tryAgain": true, "goesOn": false,
            "audioRuns": true});
        assert_eq!(child.shows(2)[1], closed);
        child.press("close", 1);
        child.waits_for_its_end();
        drop((core, report));
        child.end();
    }

    #[test]
    fn a_report_that_stays_keeps_the_program_until_the_user_answers() {
        let hooks = with_a_report();
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        let child = Supervised::with(hooks, "ready\n", more);
        child.open().process.terminate(7).unwrap();
        child.shows(1);
        // Nothing of the plan runs. A report process that ends is started again and shows the same.
        child.record_of("report").process.terminate(1).unwrap();
        let shown = child.shows(2);
        assert_eq!(shown[0], shown[1]);
        assert_eq!(shown[0]["state"], "closed");
        assert_eq!(shown[0]["goesOn"], false);
        looks_go_by(&looks, 3);
        assert!(!child.supervising.is_finished());
        child.press("close", 1);
        child.waits_for_its_end();
        assert_eq!(child.until("quit.begun")["source"], "report");
        child.end();
    }

    #[test]
    fn a_start_is_slow_counted_from_the_start_of_the_guardian_also_while_its_process_is_created() {
        assert_eq!(Hooks::default().patience, Duration::from_secs(10));
        let hooks = Hooks {
            // As long ago as its patience, which is longer than this test waits.
            begun: Instant::now().checked_sub(LONG).unwrap(),
            start_thread: |start| match start.entry.instance.as_str() {
                // Its creation never comes back.
                "child" => Ok(()),
                _ => start.on_a_thread(),
            },
            ..with_a_report()
        };
        let child = Supervised::product(hooks, "");
        let slow = json!({"number": 1, "state": "slow", "stop": "none", "tryAgain": false, "goesOn": false,
            "audioRuns": false});
        assert_eq!(child.shows(1), [slow]);
        assert_eq!(child.started(), ["report"]);
        // The close box only puts such a report away.
        child.press("close", 1);
        child.waits_for("report.pressIgnored", 1);
        // The end waits for nobody, so the window goes at once.
        child.press("exit", 1);
        child.waits_for_its_end();
        child.said("heard session.shutdown", 1);
        // Nothing follows that, whether the process still hears it or not.
        let mut links = child.all("link.stats").into_iter();
        let link = links.find(|link| link["f"]["peer"] == "report").unwrap();
        let shows = &link["f"]["stats"]["byMethod"]["report.show"];
        assert_eq!(shows["msgsOut"], 1, "{link}");
        assert_eq!(child.ends(), [(json!("report"), json!("cleanExit"))]);
        child.end();
    }

    #[test]
    fn a_window_that_does_not_beat_hangs_until_it_beats_again_also_without_a_watch() {
        let hooks = Hooks {
            patience: Duration::from_secs(3),
            ..with_a_report()
        };
        let child = Supervised::product(hooks, "ready\nsilent\n");
        // On a slow machine its start can be slow as well.
        child.hears("hung");
        // Its plan entry says that it does not connect, so nothing else becomes of it.
        assert_eq!(child.all("proc.hang"), [json!(null); 0]);
        child.command("beat");
        child.hears("report.hide");
        child.command("done");
        child.waits_for_its_end();
        assert_eq!(child.until("quit.begun")["source"], "shell");
        child.end();
    }

    #[test]
    fn a_window_whose_process_is_stuck_in_its_own_crash_hangs_although_it_beats() {
        let hooks = Hooks {
            patience: Duration::from_secs(3),
            // The dump server has given up the dump of its crash, and the process does not end.
            wait: |child, record, shared| {
                if record.entry.role.0 == Role::SHELL {
                    no_dump(record, &crashed(record));
                }
                wait_for_end(child, record, shared)
            },
            ..with_a_report()
        };
        let child = Supervised::product(hooks, "ready\n");
        child.hears("hung");
        child.shared.tell(Event::Quit("test"));
        child.waits_for_its_end();
        child.end();
    }

    #[test]
    fn a_refused_start_is_final_and_the_report_says_why() {
        let hooks = Hooks {
            wait: |child, record, shared| {
                if record.entry.role.0 == Role::SHELL {
                    let params = json!({"check": "module"});
                    let refusal = error(ErrorCode::ShellPinCheckFailed, params, "A test.");
                    record.state.lock().unwrap().refusal = Some(refusal);
                    let code = SHELL_PIN_REFUSED_EXIT as u32;
                    record.process.terminate(code).unwrap();
                }
                wait_for_end(child, record, shared)
            },
            ..with_a_report()
        };
        let child = Supervised::program(hooks, "");
        let show = &child.shows(1)[0];
        assert_eq!(show["state"], "refused");
        assert_eq!(show["error"]["code"], "SHELL_PIN_CHECK_FAILED");
        assert_eq!(show["tryAgain"], true);
        let stays = &child.waits_for("proc.notRestarted", 1)[0];
        assert_eq!(stays["lvl"], "error");
        assert_eq!(stays["code"], "PROC_STAYS_OFF");
        assert_eq!(stays["f"]["reason"], "refused");
        // Its plan entry says `onFailure`.
        assert_eq!(child.all("proc.restarting"), [json!(null); 0]);
        child.press("exit", 1);
        child.waits_for_its_end();
        child.end();
    }

    #[test]
    fn a_start_that_fails_says_why_and_the_user_can_try_it_again() {
        static STARTS: AtomicUsize = AtomicUsize::new(0);
        let hooks = Hooks {
            start_thread: |start| match start.entry.role.0.as_str() {
                Role::SHELL if STARTS.fetch_add(1, Ordering::Relaxed) == 0 => {
                    Err(io::Error::from_raw_os_error(8))
                }
                _ => start.on_a_thread(),
            },
            ..with_a_report()
        };
        let child = Supervised::product(hooks, "ready\n");
        let show = &child.shows(1)[0];
        assert_eq!(show["state"], "off");
        assert_eq!(show["starts"], 1);
        assert_eq!(show["error"]["code"], "PROC_START_FAILED");
        child.press("tryAgain", 1);
        // No window was open before, so its next start is slow at once.
        child.said("heard report.hide", 1);
        let states = child.states(2);
        assert_eq!(states, [said_state(1, "off"), said_state(2, "slow")]);
        child.open();
        child.command("done");
        child.waits_for_its_end();
        child.end();
    }

    #[test]
    fn another_try_of_the_user_has_all_its_starts_again() {
        let hooks = Hooks {
            start_thread: |start| match start.entry.role.0.as_str() {
                Role::SHELL => Err(io::Error::from_raw_os_error(8)),
                _ => start.on_a_thread(),
            },
            // No restart counts against the budget, as if every start had taken long.
            restart_window: Duration::ZERO,
            ..with_a_report()
        };
        let child = Supervised::program(hooks, "");
        child.waits_for("proc.notRestarted", 1);
        // The first state was that the start is slow.
        child.press("tryAgain", 2);
        let stays = child.waits_for("proc.notRestarted", 2);
        assert_eq!(stays[1]["f"]["reason"], "neverReady");
        assert_eq!(child.all("proc.startFailed").len(), 8);
        let off = until("the report does not say that it stays off", || {
            let mut shows = child.shows(1).into_iter();
            shows.find(|show| show["number"] == 4)
        });
        assert_eq!((&off["state"], &off["starts"]), (&json!("off"), &json!(4)));
        child.press("exit", 4);
        child.waits_for_its_end();
        child.end();
    }

    #[test]
    fn the_report_says_that_a_shell_has_not_gone_until_it_has_and_then_the_next_one_comes() {
        let hooks = Hooks {
            write_dump: whole_dumps(),
            end_hung: |_| Ok(()),
            end_left: |_| Ok(()),
            not_ending: Duration::from_secs(1),
            ..with_a_report()
        };
        let child = Supervised::program(hooks, "ready\n");
        let shell = child.open();
        child.record_of("audio");
        child.command("silent");
        let closed = json!({"number": 1, "state": "closed", "stop": "offered", "tryAgain": false, "goesOn": true,
            "audioRuns": true});
        assert_eq!(child.shows(1), [closed]);
        // The window has no such button, and there would be two shells.
        child.press("tryAgain", 1);
        child.until("report.pressIgnored");
        assert_eq!(child.starts_of("child"), 1);
        child.command("beat");
        goes(&shell);
        child.said("heard report.hide", 1);
        let states = child.states(2);
        assert_eq!(states, [said_state(1, "closed"), said_state(2, "away")]);
        assert_eq!(child.starts_of("child"), 2);
        assert_eq!(child.until("proc.restarting")["attempt"], 1);
        child.shared.tell(Event::Quit("test"));
        child.end();
    }

    #[test]
    fn the_report_says_how_a_shell_that_went_late_has_ended() {
        let hooks = Hooks {
            write_dump: whole_dumps(),
            end_hung: |_| Ok(()),
            end_left: |_| Ok(()),
            not_ending: Duration::from_secs(1),
            ..with_a_report()
        };
        let child = Supervised::program(hooks, "ready\n");
        let shell = child.open();
        child.command("silent");
        let closed = &child.shows(1)[0];
        assert_eq!(
            (&closed["state"], &closed["tryAgain"]),
            (&json!("closed"), &json!(false))
        );
        // This end is final, so only the user can start it again.
        let code = SHELL_PIN_REFUSED_EXIT as u32;
        shell.process.terminate(code).unwrap();
        let refused = &child.shows(2)[1];
        assert_eq!(
            (&refused["state"], &refused["tryAgain"]),
            (&json!("refused"), &json!(true))
        );
        assert_eq!(child.starts_of("child"), 1);
        child.press("exit", 2);
        child.waits_for_its_end();
        child.end();
    }

    #[test]
    fn a_report_process_that_goes_late_makes_room_for_one_that_shows_what_is_true_then() {
        for is_back in [false, true] {
            let (mut entry, exe) =
                report_child(&["connect", "--commands", "report.commands"]).unwrap();
            entry.heartbeat_timeout_ms = Some(3000);
            let hooks = Hooks {
                write_dump: whole_dumps(),
                end_hung: |_| Ok(()),
                not_ending: Duration::from_secs(1),
                report: Ok((entry, exe)),
                ..with_a_report()
            };
            let looks = hooks.looks.clone();
            let child = Supervised::product(hooks, "ready\n");
            child.record_of("audio");
            child.open().process.terminate(7).unwrap();
            assert_eq!(child.states(1), [said_state(1, "closed")]);
            let report = child.record_of("report");
            child.tells("report.commands", "silent");
            assert_eq!(child.until("proc.notRestarted")["reason"], "unknown");
            // Its window can still be there and take a press. The next process takes all commands again, and is well.
            child.press("tryAgain", 1);
            child.tells("report.commands", "beat");
            let shell = child.open();
            if !is_back {
                shell.process.terminate(7).unwrap();
                child.waits_for("proc.ended", 3);
            }
            // Whatever there is to say, no second window comes up beside the old one, and the program goes on.
            looks_go_by(&looks, 3);
            assert_eq!(child.starts_of("report"), 1);
            assert_eq!(child.all("quit.begun"), [json!(null); 0]);
            goes(&report);
            let again = child.until("proc.restarting");
            assert_eq!(
                (&again["instance"], &again["attempt"]),
                (&json!("report"), &json!(1))
            );
            if is_back {
                // Its window stays hidden.
                child.said("heard report.hide", 1);
                assert_eq!(child.states(1), [said_state(1, "closed")]);
            } else {
                // A window that opens and closes within one turn of the loop is no state with a number.
                let states = child.states(2);
                let newest = states[1].0;
                assert!(newest > 1);
                assert_eq!(
                    states,
                    [said_state(1, "closed"), said_state(newest, "closed")]
                );
            }
            assert_eq!(child.starts_of("report"), 2);
            child.shared.tell(Event::Quit("test"));
            child.end();
        }
    }

    #[test]
    fn the_program_ends_in_order_when_neither_the_interface_nor_the_report_can_come_back() {
        let hooks = Hooks {
            // Each of its processes ends with a fault before it is there.
            report: report_child(&["exitCode", "1"]),
            // No restart counts against the budget, as if every start had taken long.
            restart_window: Duration::ZERO,
            ..with_a_report()
        };
        let child = Supervised::product(hooks, "ready\n");
        child.record_of("audio");
        child.open().process.terminate(7).unwrap();
        child.ends_in_order("noWindow");
        // Core and audio go on until the report process has had all its starts.
        let mut expected = vec![(json!("child"), json!("errorExit"))];
        expected.extend(vec![(json!("report"), json!("errorExit")); 4]);
        assert_eq!(child.ends()[..5], expected);
        let events = child.events();
        let at = |event| events.iter().position(|seen| seen == event).unwrap();
        assert!(at("proc.notRestarted") < at("quit.begun"), "{events:?}");
        assert_eq!(child.until("proc.notRestarted")["reason"], "neverReady");
        child.end();
    }

    #[test]
    fn the_program_ends_in_order_when_nobody_shows_for_a_while_that_the_interface_is_gone() {
        assert_eq!(Hooks::default().report_wait, Duration::from_secs(30));
        assert_eq!(Entry::report(test_child()).ready_timeout_ms, 10_000);
        let never_created: StartThread = |start| match start.entry.role.0.as_str() {
            Role::REPORT => Ok(()),
            _ => start.on_a_thread(),
        };
        // The other one runs and never answers.
        for start_thread in [never_created, Start::on_a_thread] {
            let hooks = Hooks {
                start_thread,
                report: report_child(&["idle"]),
                report_wait: Duration::from_secs(1),
                ..with_a_report()
            };
            let child = Supervised::product(hooks, "ready\n");
            child.record_of("audio");
            child.open().process.terminate(7).unwrap();
            child.ends_in_order("noWindow");
            child.end();
        }
    }

    /// An interface that hangs and was given up, while nothing can say so.
    fn without_any_window(report: &[&str], report_wait: Duration) -> Hooks {
        Hooks {
            write_dump: whole_dumps(),
            end_hung: |_| Ok(()),
            end_left: |_| Ok(()),
            not_ending: Duration::from_secs(1),
            restart_window: Duration::ZERO,
            report: report_child(report),
            report_wait,
            ..with_a_report()
        }
    }

    #[test]
    fn a_report_process_that_stays_off_ends_nothing_while_the_interface_may_still_go() {
        let hooks = without_any_window(&["exitCode", "1"], LONG);
        let looks = hooks.looks.clone();
        let child = Supervised::program(hooks, "ready\n");
        let shell = child.open();
        child.record_of("audio");
        child.command("silent");
        child.waits_for("proc.notRestarted", 2);
        looks_go_by(&looks, 3);
        assert_eq!(child.all("quit.begun"), [json!(null); 0]);
        child.command("beat");
        goes(&shell);
        until("the interface does not come back", || {
            (child.starts_of("child") == 2).then_some(())
        });
        child.shared.tell(Event::Quit("test"));
        child.end();
    }

    #[test]
    fn without_any_window_the_program_ends_later_if_the_interface_may_still_go() {
        // It ends after four times as long, or once the interface has gone and stays off.
        for (seconds, goes_late) in [(1, false), (4, true)] {
            let hooks = without_any_window(&["idle"], Duration::from_secs(seconds));
            let looks = hooks.looks.clone();
            let child = Supervised::program(hooks, "ready\n");
            let shell = child.open();
            child.record_of("audio");
            child.command("silent");
            child.waits_for("proc.notRestarted", 1);
            if goes_late {
                // Longer than it would wait for an interface that has gone.
                looks_go_by(&looks, 9);
                assert_eq!(child.all("quit.begun"), [json!(null); 0]);
                let code = SHELL_PIN_REFUSED_EXIT as u32;
                shell.process.terminate(code).unwrap();
                // The time begins anew.
                child.waits_for("proc.gone", 1);
                looks_go_by(&looks, 2);
                assert_eq!(child.all("quit.begun"), [json!(null); 0]);
            }
            child.ends_in_order("noWindow");
            child.end();
        }
    }

    #[test]
    fn the_program_waits_for_a_report_process_that_windows_still_loads() {
        static RUN: AtomicUsize = AtomicUsize::new(0);
        static LOADS: Mutex<Option<Suspended>> = Mutex::new(None);
        let hooks = Hooks {
            // The report process comes last. It stands for one whose loader waits for the disk.
            create: Arc::new(|job, spec, inner| {
                until("the others do not run", || {
                    let others = RUN.load(Ordering::Relaxed);
                    (spec.instance != "report" || others == 3).then_some(())
                });
                job.create(spec, inner)
            }),
            let_run: |suspended| {
                if RUN.fetch_add(1, Ordering::Relaxed) < 3 {
                    return suspended.run();
                }
                *LOADS.lock().unwrap() = Some(suspended);
                Ok(())
            },
            // The start of the shell is slow at once, so the process is there before a report that stays.
            patience: Duration::ZERO,
            report: report_child(&["idle"]),
            report_wait: Duration::from_secs(1),
            ..with_a_report()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::product(hooks, "");
        child.waits_for("proc.started", 4);
        child.record_of("child").process.terminate(7).unwrap();
        child.end_of("child");
        // Longer than it waits for one that runs.
        looks_go_by(&looks, 5);
        assert_eq!(child.all("quit.begun"), [json!(null); 0]);
        // It runs and never answers.
        LOADS.lock().unwrap().take().unwrap().run().unwrap();
        child.ends_in_order("noWindow");
        child.end();
    }

    #[test]
    fn a_report_process_that_never_answers_ends_nothing_while_the_interface_may_still_come() {
        let hooks = Hooks {
            // The start is slow at once, and its window never opens.
            patience: Duration::ZERO,
            report: report_child(&["idle"]),
            report_wait: Duration::from_secs(1),
            ..with_a_report()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::product(hooks, "");
        child.record_of("audio");
        child.waits_for("proc.started", 4);
        // Longer than a report that stays would have.
        looks_go_by(&looks, 5);
        assert_eq!(child.all("quit.begun"), [json!(null); 0]);
        // The end of the program does not wait for it either.
        child.shared.tell(Event::Quit("test"));
        child.ends_in_order("test");
        assert_eq!(child.ends().len(), 2);
        child.end();
    }

    #[test]
    fn no_report_comes_once_the_program_ends() {
        let hooks = with_a_report();
        let looks = hooks.looks.clone();
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        // The end waits for audio until this test lets it connect.
        let child = Supervised::plan(hooks, "ready\n", more, with_a_late_audio());
        let shell = child.open();
        child.waits_for("proc.started", 3);
        child.command("goodbye");
        child.until("quit.begun");
        shell.process.terminate(7).unwrap();
        child.end_of("child");
        looks_go_by(&looks, 3);
        assert_eq!(child.started(), ["child", "core", "audio"]);
        fs::write(child.folder.join("now"), "").unwrap();
        child.ends_in_order("shell");
        child.end();
    }

    #[test]
    fn without_anybody_to_see_a_report_the_log_says_so_once_and_nothing_waits_for_an_answer() {
        let hooks = Hooks {
            patience: Duration::ZERO,
            ..Hooks::default()
        };
        let more = json!({"role": "shell", "restart": "never", "connects": false});
        let child = Supervised::with(hooks, "", more);
        // It is slow at once, and then its start has failed.
        child.until("report.notShown");
        child.record_of("child").process.terminate(7).unwrap();
        child.waits_for_its_end();
        let unseen = child.all("report.notShown");
        assert_eq!(unseen.len(), 1, "{unseen:?}");
        assert_eq!(unseen[0]["f"], json!({"reason": "test"}));
        assert_eq!(child.all("quit.begun"), [json!(null); 0]);
        child.end();
    }

    #[test]
    fn nothing_is_taken_for_a_process_below_the_shell_while_a_dump_may_have_a_clone_of_it() {
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let hooks = Hooks {
            // It is left to its thread, which goes on.
            write_dump: Arc::new(move |_: &Process, _: &fs::File, _, _: &dyn Fn() -> bool| {
                let _ = released.lock().unwrap().recv_timeout(LONG);
                Ok(utai_supervise::DumpSource::Snapshot)
            }),
            dump_limit: DUMP_LIMIT,
            ..Hooks::default()
        };
        let looks = hooks.looks.clone();
        let child = Supervised::with(hooks, "ready\nsilent\n", json!({"role": "shell"}));
        child.until("crash.dumpFailed");
        // As the clone does, it comes while the dump is written, and nobody knows it.
        child.command("start idle");
        let during = child.below(1);
        looks_go_by(&looks, 2);
        during.end(3);
        until("it goes on", || during.has_ended().then_some(()));
        looks_go_by(&looks, 2);
        assert_eq!(child.all("job.memberEnded"), [json!(null); 0]);
        drop(release);
        child.command("done");
        child.end();
    }

    #[test]
    fn the_log_says_which_processes_below_a_shell_ended_and_how() {
        // One whose plan entry says that it does not connect is ready at once, and says `shell.ready` all the same.
        for connects in [true, false] {
            let hooks = Hooks::default();
            let looks = hooks.looks.clone();
            let more = json!({"role": "shell", "connects": connects});
            let child = Supervised::with(hooks, "", more);
            // Two more processes, which the next looks see. They end one after the other with these codes.
            let two_end = |before: usize, codes: [u32; 2]| {
                child.command("start idle");
                child.command("start idle");
                let two = [1, 2].map(|more| child.below(before + more));
                looks_go_by(&looks, 2);
                for (below, code) in two.iter().zip(codes) {
                    below.end(code);
                }
            };
            // Their console hosts are processes below the shell too.
            let ended = |count| {
                until("the log does not say it", || {
                    let lines = child.all("job.memberEnded").into_iter();
                    let ours: Vec<_> = lines
                        .filter(|line| line["f"]["imageName"] == "test-third-party.exe")
                        .collect();
                    (ours.len() >= count).then_some(ours)
                })
            };
            two_end(0, [0, 3]);
            let lines = ended(2);
            let pids = child.said("started", 2);
            for (pid, code) in pids.iter().zip(["0x00000000", "0x00000003"]) {
                let line = lines
                    .iter()
                    .find(|line| line["f"]["pid"].as_u64() == pid.parse().ok());
                let line = line.unwrap_or_else(|| panic!("{pid}: {lines:?}"));
                assert_eq!(line["lvl"], "info");
                let f = &line["f"];
                assert_eq!(
                    (&f["role"], &f["instance"]),
                    (&json!("shell"), &json!("child"))
                );
                assert_eq!(f["exitCode"], code);
                let start = f["processStartTime"].as_str().unwrap();
                assert!(start.parse::<u64>().is_ok_and(|time| time > 0), "{start}");
            }
            // Once its window is on the screen, a process that ends with 0 is nothing to write about.
            child.command("ready");
            let record = child.record();
            until("the shell is not ready", || {
                record.state.lock().unwrap().shown.then_some(())
            });
            two_end(2, [0, 5]);
            ended(3);
            // The look that wrote the line is over.
            looks_go_by(&looks, 1);
            let third = &ended(3)[2..];
            assert_eq!(third.len(), 1, "{third:?}");
            assert_eq!(third[0]["f"]["exitCode"], "0x00000005");
            drop(record);
            child.command("done");
            child.end();
        }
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
        assert!(!shared.failed.load(Ordering::Acquire));
        // Once a name is free again, the next line says how many were lost.
        let second = folder.join(format!("guardian.{}.1.jsonl", &run.as_str()[..8]));
        fs::remove_file(&second).unwrap();
        shared.log(
            Level::Info,
            "test.again",
            "The log writes again.",
            json!({}),
            None,
        );
        let line: Value = serde_json::from_str(&fs::read_to_string(&second).unwrap()).unwrap();
        assert_eq!(
            (&line["evt"], &line["lost"]),
            (&json!("test.again"), &json!(2))
        );
        drop(shared);
        assert_eq!(
            fs::read(folder.join("test-owned")).unwrap(),
            b"utai-guardian"
        );
        let _ = fs::remove_dir_all(folder);
    }

    /// A link of the guardian to a core whose hello nobody answers, so that every message to it finds no room.
    fn unready_link() -> (utai_ipc::Connection, utai_ipc::MemoryTransport) {
        let (near, far) = utai_ipc::MemoryTransport::pair();
        let hello = utai_protocol::types::Hello {
            protocol: utai_protocol::types::ProtocolVersion {
                major: PROTOCOL_MAJOR as u16,
                minor: PROTOCOL_MINOR as u16,
            },
            role: Role(Role::CORE.into()),
            instance: "core".into(),
            pid: 1,
            process_start_time: "1".into(),
            build_id: "test".into(),
            capabilities: vec![],
            max_message_bytes: MAX_MESSAGE_BYTES as u32,
            qpc_frequency: 10_000_000,
        };
        let options = utai_ipc::ConnectionOptions::default();
        let connection =
            utai_ipc::Connection::client(near, hello, [], Some("guardian"), None, options).unwrap();
        (connection, far)
    }

    #[test]
    fn only_a_core_that_has_heard_the_state_hears_what_becomes_of_the_others() {
        let folder = crate::crash::tests::Folder::new();
        let job = Job::new().unwrap();
        let mut links = Vec::new();
        let mut child_at = |place: usize, told: bool| {
            let child = crate::crash::tests::idle_child(&job, &folder, &format!("core{place}"));
            let entry =
                json!({"role": "core", "instance": format!("core{place}"), "exe": "core.exe"});
            let record = Record::new(
                serde_json::from_value(entry).unwrap(),
                child.process.clone(),
                None,
            );
            let (connection, far) = unready_link();
            record.linked(connection.sender());
            links.push((connection, far));
            Running {
                place,
                record: Arc::new(record),
                child: Arc::new(child),
                tree: None,
                exited: false,
                watched: None,
                hangs: Vec::new(),
                ended: None,
                ended_by_watch: false,
                ending: None,
                given_up: false,
                told,
                told_to_end: None,
                overdue: false,
            }
        };
        // One has heard the state, one is linked but has not heard it yet, and one is the instance that this is about.
        let children = [child_at(0, true), child_at(1, false), child_at(2, true)];
        let started = Message::Started(ProcStarted {
            role: Role(Role::CORE.into()),
            instance: "core2".into(),
            pid: 2,
            process_start_time: "2".into(),
        });
        tell(&folder.shared(), &children, 2, &[started]);
        let lines: Vec<_> = folder
            .own_lines()
            .into_iter()
            .filter(|line| line["evt"] == "session.notifyFailed")
            .collect();
        // Only the first one was to hear it, and its link has no room.
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["f"]["instance"], "core0");
        assert_eq!(lines[0]["f"]["reason"], "noRoom");
        drop(links);
    }

    #[test]
    fn core_hears_why_a_child_that_ended_without_an_exit_code_stays_off_under_never() {
        static STARTED: Mutex<Vec<Arc<Record>>> = Mutex::new(Vec::new());
        let (folder, run, shared) = shared(LOG_ROTATION_BYTES);
        fs::create_dir(folder.join("logs")).unwrap();
        fs::create_dir_all(folder.join("data").join("temp")).unwrap();
        let commands = folder.join("core.commands");
        fs::write(&commands, "").unwrap();
        let exe = test_child();
        let core = json!({"role": "core", "instance": "core", "exe": exe,
            "args": ["connect", "--commands", commands], "connects": true, "heartbeatTimeoutMs": 3000});
        // The other two under `never`, the default.
        let audio = json!({"role": "audio", "instance": "audio", "exe": exe, "args": ["connect"],
            "connects": true, "heartbeatTimeoutMs": 3000});
        let unseen = json!({"role": "test", "instance": "unseen", "exe": exe, "args": ["connect"],
            "connects": true});
        let plan = [core, audio, unseen]
            .map(|entry| (serde_json::from_value(entry).unwrap(), exe.clone()))
            .into();
        let hooks = Hooks {
            write_dump: no_hang_dumps(),
            // Audio is stuck in its crash, and does not go when it is ended.
            end_hung: |_| Ok(()),
            not_ending: Duration::from_secs(1),
            wait: |child, record, shared| {
                STARTED.lock().unwrap().push(record.clone());
                match record.entry.instance.as_str() {
                    "audio" => no_dump(record, &crashed(record)),
                    // Its waiter fails, so nobody sees its end.
                    "unseen" => panic!("the test panicked"),
                    _ => {}
                }
                wait_for_end(child, record, shared)
            },
            ..Hooks::default()
        };
        let options = Options {
            plan: None,
            app_root: folder.clone(),
            run,
        };
        let supervising = thread::spawn({
            let shared = shared.clone();
            move || supervise(&options, &shared, plan, hooks)
        });
        // The output of core: the test child prints each notification that it hears.
        let heard = |count: usize| {
            let logs = fs::read_dir(folder.join("logs")).unwrap();
            let paths = logs.map(|entry| entry.unwrap().path());
            let outputs = paths.filter(|path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                name.starts_with("core.") && name.ends_with(".log")
            });
            let text: String = outputs
                .map(|path| fs::read_to_string(path).unwrap_or_default())
                .collect();
            let ends = text
                .lines()
                .filter_map(|line| line.split_once("heard proc.ended "));
            let ends: Vec<Value> = ends
                .filter_map(|(_, end)| serde_json::from_str(end).ok())
                .collect();
            (ends.len() >= count).then_some(ends)
        };
        // The one whose waiter failed is ended at once, and has gone by the next look.
        until("core did not hear three ends", || heard(3));
        let audio = |record: &&Arc<Record>| record.entry.instance == "audio";
        goes(STARTED.lock().unwrap().iter().find(audio).unwrap());
        let ends = until("core did not hear four ends", || heard(4));
        for instance in ["audio", "unseen"] {
            let ends = ends.iter().filter(|end| end["instance"] == instance);
            let codes: Vec<_> = ends
                .map(|end| {
                    assert_eq!(end.get("exitCode"), None, "{end}");
                    end["error"]["code"].clone()
                })
                .collect();
            // Then nothing keeps it off but its policy.
            assert_eq!(codes, ["PROC_NOT_ENDING", "PROC_STAYS_OFF"], "{instance}");
        }
        assert_eq!(ends.len(), 4);
        assert_eq!(STARTED.lock().unwrap().len(), 3);
        let mut file = fs::OpenOptions::new().append(true).open(&commands).unwrap();
        io::Write::write_all(&mut file, b"done\n").unwrap();
        until("the loop goes on", || {
            supervising.is_finished().then_some(())
        });
        assert_eq!(supervising.join().unwrap(), Ok(()));
        let started = std::mem::take(&mut *STARTED.lock().unwrap());
        for record in &started {
            assert!(record.process.wait_until(Instant::now() + LONG).unwrap());
        }
        drop((started, shared));
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn a_notification_that_cannot_be_sent_is_one_line_for_each() {
        let folder = crate::crash::tests::Folder::new();
        let job = Job::new().unwrap();
        let child = crate::crash::tests::idle_child(&job, &folder, "core");
        let entry = json!({"role": "core", "instance": "core", "exe": "core.exe"});
        let entry = serde_json::from_value(entry).unwrap();
        let core = Record::new(entry, child.process.clone(), None);
        // Nobody answers its hello, so it is never ready.
        let (connection, _far) = unready_link();
        let link = connection.sender();
        let role = Role("audio".into());
        let started = Message::Started(ProcStarted {
            role: role.clone(),
            instance: "audio".into(),
            pid: 2,
            process_start_time: "2".into(),
        });
        let restarting = Message::Restarting(ProcRestarting {
            role,
            instance: "audio".into(),
            attempt: 1,
            budget_remaining: 2,
            backoff_ms: 0,
        });
        send(
            &folder.shared(),
            &core,
            &link,
            &[started.clone(), restarting],
        );
        connection.close(Duration::ZERO);
        send(&folder.shared(), &core, &link, &[started]);
        let lines: Vec<_> = folder
            .own_lines()
            .into_iter()
            .filter(|line| line["evt"] == "session.notifyFailed")
            .collect();
        let said: Vec<_> = lines
            .iter()
            .map(|line| json!([line["lvl"], line["f"]["method"], line["f"]["reason"]]))
            .collect();
        let expected = [
            ["warn", "proc.started", "noRoom"],
            ["warn", "proc.restarting", "noRoom"],
            ["warn", "proc.started", "closed"],
        ];
        assert_eq!(said, expected.map(|line| json!(line)));
        for line in &lines {
            assert_eq!(line["f"]["pid"], core.process.pid(), "{line}");
            assert_eq!(line["f"]["role"], "core", "{line}");
            let about = json!({"role": "audio", "instance": "audio"});
            assert_eq!(line["f"]["about"], about, "{line}");
        }
    }
}
