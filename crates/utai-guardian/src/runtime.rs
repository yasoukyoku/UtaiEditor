// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    Options,
    crash::{
        Channel, Crashes, End, Ending, Hang, Outside, Request, Requests, Say, Uptime, Who,
        WriteDump, clear_sockets,
    },
    error_mode::Keeper,
    hang::Watched,
    plan::{Entry, Plan, REMOVED_NAMES, REMOVED_PREFIXES, Stdout},
    restart::Instances,
    runtime_access,
    server::Server,
};
use serde_json::{Value, json};
use std::{
    fs, io, mem,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use utai_crash::{AfterPanic, DUMP_WAIT_MS, PanicEvent, SOCKET_VARIABLE, StartReport};
use utai_errors::ErrorCode;
use utai_log::{Level, Logger};
use utai_protocol::{constants::*, types::ErrorObject};
use utai_supervise::{
    Beat, Child, DRAIN_GRACE, EndFailure, EndReport, Job, Process, Spawn, environment::Environment,
    exit_code_name, exit_code_text,
};

/// How often the supervision loop looks after its children while nothing happens.
const LOOK_EVERY: Duration = Duration::from_millis(500);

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
/// What the other threads tell the supervision loop. Each event carries the record of its process, so a late one cannot be
/// taken for one of another process.
pub enum Event {
    /// The child is ready.
    Ready(Arc<Record>),
    /// The process has ended. What it left can still be on its way.
    Exited(Arc<Record>),
    /// Everything that belongs to its end is here.
    Ended(Arc<Record>, Box<Ended>),
    /// The dump of the process, which hung, is over.
    Dumped(Arc<Record>),
}
#[derive(Default)]
pub struct State {
    pub ready: bool,
    pub ended: bool,
    pub active_sessions: usize,
    pub done: bool,
    /// The newest heartbeat since the last look.
    pub beat: Option<Beat>,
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
    /// Its end is being finished, or its start failed: no line of a late session about this process may follow.
    fn set_ended(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.ended = true;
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
    pub failed: AtomicBool,
    log_failed: AtomicBool,
    pub diag: bool,
}
impl Shared {
    pub fn new(log: Logger, diag: bool) -> Self {
        Self {
            log,
            records: Mutex::default(),
            events: OnceLock::new(),
            failed: AtomicBool::new(false),
            log_failed: AtomicBool::new(false),
            diag,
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
    supervise(&options, &shared, resolved, Hooks::default())?;
    // The threads of the pipe server have ended, and the child waiters write nothing into the log, so no line can follow
    // this one. Nor does a dump thread that was left to itself.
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
/// What a test can replace.
struct Hooks {
    start_waiter: StartWaiter,
    write_dump: WriteDump,
    /// How long the dump of a process that hangs may take.
    dump_limit: Duration,
}

impl Default for Hooks {
    fn default() -> Self {
        Self {
            start_waiter,
            write_dump: Arc::new(Process::write_dump),
            dump_limit: Duration::from_millis(DUMP_WAIT_MS.into()),
        }
    }
}

/// Starts the planned children and waits until each has ended. The pipe server and the job live only in here. When this
/// returns, every link is closed and counted, and the job is closed, which ends what the children left running.
fn supervise(
    options: &Options,
    shared: &Arc<Shared>,
    plan: Vec<(Entry, PathBuf)>,
    hooks: Hooks,
) -> Result<(), ()> {
    // Before the pipe server, whose threads already tell the loop something.
    let (sender, events) = mpsc::channel();
    // A second loop would get none of the events, which would all go to the first one.
    shared
        .events
        .set(sender)
        .expect("a guardian has one supervision loop");
    let job = Arc::new(Job::new().map_err(|e| shared.failed_call(call_error(e)))?);
    let _server = Server::start(&options.run, shared.clone(), job.clone())
        .map_err(|e| shared.failed_call(e))?;
    let temp = options.app_root.join("data").join("temp");
    let live = clear_sockets(&temp, shared);
    let folder = options.app_root.join("logs").join("crash");
    let crashes = Arc::new(Crashes::new(folder, live.is_empty()));
    crashes.tidy(&|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code));
    // The last one to come and so the first one to go, on every way out: before the pipe server and the job.
    let channel = Channel::start(&temp, &live, &crashes, &options.run, shared, &job);
    let outside = Outside::new(crashes.clone(), hooks.write_dump, hooks.dump_limit);
    let supervision = Supervision {
        options,
        shared,
        job: &job,
        channel: channel.as_ref(),
        crashes: &crashes,
        outside,
        instances: Instances::new(plan.len()),
        plan,
        children: Vec::new(),
        error_modes: Keeper::default(),
        start_waiter: hooks.start_waiter,
        begun: Instant::now(),
        looked: Duration::ZERO,
    };
    supervision.run(&events);
    Ok(())
}

/// A child whose end is not finished yet.
struct Running {
    /// Its place in the plan.
    place: usize,
    record: Arc<Record>,
    child: Arc<Child>,
    /// Its process has ended.
    exited: bool,
    /// Missing for a child without a link to the guardian, which sends no heartbeats.
    watched: Option<Watched>,
    /// The dumps of its hangs that get their records with its end.
    hangs: Vec<Hang>,
    /// Its end, which waits for its dump.
    ended: Option<Ended>,
}

/// The one loop that starts the children, looks after them and finishes their ends. It runs on the main thread. The waiter
/// of each child waits for its process and its output and tells the loop what it found. What the loop does itself holds up
/// everything else meanwhile: it names the dumps of hangs, writes the crash records and trims their folder, ends a start
/// that failed (up to five seconds), and checks the folder of the web engine before a shell starts. An end also waits while
/// the dump server trims the folder after the dump of a process that the guardian did not start.
struct Supervision<'a> {
    options: &'a Options,
    shared: &'a Arc<Shared>,
    job: &'a Job,
    channel: Option<&'a Channel>,
    crashes: &'a Crashes,
    outside: Outside,
    plan: Vec<(Entry, PathBuf)>,
    instances: Instances,
    children: Vec<Running>,
    error_modes: Keeper,
    start_waiter: StartWaiter,
    /// The times that `instances` gets count from here.
    begun: Instant,
    /// When the last look began.
    looked: Duration,
}

impl Supervision<'_> {
    /// No failure of one child ends this: it returns when nothing runs and nothing is left to start.
    fn run(mut self, events: &Receiver<Event>) {
        let mut next_look = LOOK_EVERY;
        loop {
            // One turn: everything that happened, then a look, then one start at most.
            while let Ok(event) = events.try_recv() {
                self.take(event);
            }
            if self.begun.elapsed() >= next_look {
                self.look();
                next_look = self.begun.elapsed() + LOOK_EVERY;
            }
            if let Some(place) = self.instances.overdue(self.begun.elapsed()) {
                self.not_ready_in_time(place);
            }
            if let Some(place) = self.instances.due() {
                self.start(place);
            }
            // Also right after the last end or a failed last start of this turn.
            let Some(left) = self.instances.wait(self.begun.elapsed(), next_look) else {
                return;
            };
            if let Ok(event) = events.recv_timeout(left) {
                self.take(event);
            }
        }
    }

    fn take(&mut self, event: Event) {
        let (Event::Ready(record)
        | Event::Exited(record)
        | Event::Ended(record, _)
        | Event::Dumped(record)) = &event;
        // A session can become ready while the end of its process is being finished.
        let Some(at) = self
            .children
            .iter()
            .position(|child| Arc::ptr_eq(&child.record, record))
        else {
            return;
        };
        match event {
            Event::Ready(_) => self.instances.released(self.children[at].place),
            Event::Exited(_) => {
                self.children[at].exited = true;
                self.instances.released(self.children[at].place);
            }
            Event::Ended(_, end) => {
                let child = &mut self.children[at];
                if child.watched.as_ref().is_some_and(Watched::is_being_dumped) {
                    child.ended = Some(*end);
                    return;
                }
                let child = self.children.remove(at);
                self.end(child, *end);
            }
            Event::Dumped(_) => self.dumped(at, Duration::ZERO),
        }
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
        self.error_modes
            .look(self.job, self.outside.is_dumping(), say);
        // Before a new dump begins, whose time begins with this look.
        for at in (0..self.children.len()).rev() {
            self.dumped(at, elapsed);
        }
        for Running {
            record,
            child,
            watched,
            ..
        } in self.children.iter_mut().filter(|child| !child.exited)
        {
            if let Some(watched) = watched
                && watched.look(record, elapsed, say)
            {
                let (shared, dumped) = (shared.clone(), record.clone());
                let over = move || shared.tell(Event::Dumped(dumped));
                watched.dump(self.outside.start(record, over));
            }
            for request in record.requests.outlived(Instant::now()) {
                let tail = child.last_log_lines();
                let wanted = Some((&request).into());
                self.crashes.record(&record.who(), wanted, None, &tail, say);
            }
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
        if child.exited || !child.record.process.is_running().unwrap_or(true) {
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

    fn not_ready_in_time(&self, place: usize) {
        if let Some(child) = self.children.iter().find(|child| child.place == place) {
            child.record.not_ready_in_time(self.shared);
        }
    }

    fn start(&mut self, place: usize) {
        let (entry, exe) = self.plan[place].clone();
        let (options, shared, begun) = (self.options, self.shared, self.begun);
        let parent = exe.parent().expect("checked before the first start");
        let folder = parent.join("webview2");
        if entry.role.0 == "shell" && folder.is_dir() {
            check_runtime_access(shared, &folder);
        }
        let channel = self
            .channel
            .and_then(|channel| Some((channel.socket()?, channel.uptime())));
        let (socket, uptime) = channel.unzip();
        let environment = child_environment(options, &entry, parent, shared.diag, socket);
        let mut registered = None;
        let mut started = begun.elapsed();
        let spawned = self.job.spawn_registered(
            &Spawn {
                args: entry.args.iter().map(Into::into).collect(),
                current_dir: options.app_root.clone(),
                environment,
                log_dir: options.app_root.join("logs"),
                events_on_stdout: entry.stdout == Stdout::JsonLines,
                role: entry.role.0.clone(),
                instance: entry.instance.clone(),
                run: options.run.to_string(),
                exe,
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
                started = begun.elapsed();
                registered = Some(record);
            },
        );
        let child = match spawned {
            Ok(child) => Arc::new(child),
            Err(error) => return self.not_started(place, &entry, registered, &error),
        };
        let record = registered.expect("successful start registered its identity");
        if let Err(error) = (self.start_waiter)(&child, &record, shared) {
            // Nobody would see its end.
            let error = record
                .process
                .undo_start(os_error("start waiter thread", &error));
            return self.not_started(place, &entry, Some(record), &error);
        }
        self.instances.started(
            place,
            started + Duration::from_millis(entry.ready_timeout_ms),
        );
        if !entry.connects {
            record.ready(shared);
        }
        self.children.push(Running {
            place,
            record,
            child,
            exited: false,
            watched: entry.connects.then(|| Watched::new(&entry)),
            hangs: Vec::new(),
            ended: None,
        });
    }

    fn not_started(
        &mut self,
        place: usize,
        entry: &Entry,
        registered: Option<Arc<Record>>,
        error: &utai_supervise::Error,
    ) {
        if let Some(record) = registered {
            record.set_ended();
            self.shared.forget(&record);
        }
        self.shared.log(Level::Error,"proc.startFailed","The child could not be started.",json!({"role":entry.role,"instance":entry.instance,"call":error.call,"os_error":error.os_error,"detail":error.to_string()}),Some(ErrorCode::ProcStartFailed.as_str()));
        self.instances.ended(place);
    }

    /// Finishes one end: its class, its records in the crash folder and its line in the log, in this order.
    fn end(&mut self, running: Running, end: Ended) {
        let Running {
            place,
            record,
            watched,
            hangs,
            ..
        } = running;
        let shared = self.shared;
        let Ended {
            report,
            served,
            requests,
        } = end;
        record.set_ended();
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
        if exit_code.is_none()
            && record.process.is_running().unwrap_or(true)
            && let Err(error) = record.process.terminate(1)
        {
            // Its waiter failed, which the line below says, and nobody else would see its end. Now it may run on unseen.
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
        shared.forget(&record);
        self.instances.ended(place);
    }
}

/// What the waiter of a child found out about its end.
pub struct Ended {
    report: Result<EndReport, Box<EndFailure>>,
    /// Whether the process could reach the dump server around its end.
    served: bool,
    requests: Vec<Request>,
}

/// Starts the thread that waits for one child. A test can take another one.
type StartWaiter = fn(&Arc<Child>, &Arc<Record>, &Arc<Shared>) -> io::Result<()>;

fn start_waiter(child: &Arc<Child>, record: &Arc<Record>, shared: &Arc<Shared>) -> io::Result<()> {
    start_waiter_with(wait_for_end, child, record, shared)
}

/// The loop hears of the end in any case, also when the waiter panics. Telling it is the last thing that the waiter does, so
/// nobody needs to wait for its thread.
fn start_waiter_with(
    wait: fn(&Child, &Arc<Record>, &Shared) -> Ended,
    child: &Arc<Child>,
    record: &Arc<Record>,
    shared: &Arc<Shared>,
) -> io::Result<()> {
    let (child, record, shared) = (child.clone(), record.clone(), shared.clone());
    let waiter = thread::Builder::new()
        .name("child waiter".into())
        .spawn(move || {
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
        });
    waiter.map(drop)
}

/// Waits for the end of one child and for what comes after it. It writes nothing into the log, so that the lines of an
/// end stand together.
fn wait_for_end(child: &Child, record: &Arc<Record>, shared: &Shared) -> Ended {
    let exit = child.wait_exit();
    let served = record
        .server
        .as_ref()
        .is_some_and(|server| server.served(Instant::now()));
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
    /// Asks until there is an answer.
    fn until<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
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
        let without_two: StartWaiter = |child, record, shared| {
            STARTED.lock().unwrap().push(record.clone());
            match record.entry.instance.as_str() {
                "refused" => Err(io::Error::from_raw_os_error(8)),
                "broken" => {
                    // The dump server has accepted a request of it, whose dump never came.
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
                    let wait = |_: &Child, _: &Arc<Record>, _: &Shared| panic!("the test panicked");
                    start_waiter_with(wait, child, record, shared)
                }
                _ => start_waiter(child, record, shared),
            }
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
            plan: folder.join("plan.json"),
            app_root: folder.clone(),
            run,
        };
        let supervising = thread::spawn({
            let shared = shared.clone();
            let hooks = Hooks {
                start_waiter: without_two,
                ..Hooks::default()
            };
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
        assert_eq!(about("proc.ended", "refused"), None);
        let broken = until("no end of the broken child", || {
            about("proc.ended", "broken")
        });
        assert_eq!(broken["lvl"], "error");
        assert_eq!(broken["f"]["error"]["params"]["call"], "child waiter");
        assert_eq!(broken["f"].get("exitCode"), None);
        // It crashed, and still an end without a code has no class.
        assert_eq!(broken["f"].get("endClass"), None);
        let started = std::mem::take(&mut *STARTED.lock().unwrap());
        assert_eq!(started.len(), 4);
        let unwatched = ["refused", "broken"];
        let unwatched = started
            .iter()
            .filter(|record| unwatched.contains(&record.entry.instance.as_str()));
        for record in unwatched {
            let deadline = Instant::now() + Duration::from_secs(20);
            assert!(record.process.wait_until(deadline).unwrap());
        }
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
        // What a late session says changes nothing once the start failed or the end is written: neither the one that never
        // started nor the broken one was ready, and the others were.
        for record in &started {
            record.ready(&shared);
            record.not_ready_in_time(&shared);
        }
        for instance in ["refused", "broken"] {
            assert_eq!(about("proc.ready", instance), None, "{instance}");
        }
        for instance in ["first", "refused", "broken", "last"] {
            assert_eq!(about("proc.readyTimeout", instance), None, "{instance}");
        }
        drop((started, shared));
        let _ = fs::remove_dir_all(folder);
    }

    const LONG: Duration = Duration::from_secs(60);

    /// A child of test-child that the loop supervises and that does what the test writes into its file of commands.
    struct Supervised {
        folder: PathBuf,
        shared: Arc<Shared>,
        commands: PathBuf,
        supervising: thread::JoinHandle<Result<(), ()>>,
    }
    impl Supervised {
        /// `commands` are there from the start.
        fn start(hooks: Hooks, commands: &str) -> Self {
            let (folder, run, shared) = shared(LOG_ROTATION_BYTES);
            fs::create_dir(folder.join("logs")).unwrap();
            fs::create_dir_all(folder.join("data").join("temp")).unwrap();
            let path = folder.join("child.commands");
            fs::write(&path, commands).unwrap();
            // In the folder of the profile: this test program is in deps, or in build/<package>/<hash>/out.
            let this = std::env::current_exe().unwrap();
            let folder_of = |name| {
                this.ancestors()
                    .find(|folder| folder.file_name() == Some(name))
            };
            let deps = folder_of("deps".as_ref()).and_then(std::path::Path::parent);
            let build = || folder_of("build".as_ref()).and_then(std::path::Path::parent);
            let profile = deps.or_else(build);
            let exe = profile.unwrap().join("test-child.exe");
            assert!(exe.is_file(), "run cargo build -p utai-test-child");
            let args = json!(["connect", "--commands", path]);
            let entry = json!({"role": "test", "instance": "child", "exe": exe, "args": args, "connects": true,
                "heartbeatTimeoutMs": 3000});
            let plan = vec![(serde_json::from_value(entry).unwrap(), exe)];
            let options = Options {
                plan: folder.join("plan.json"),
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

    #[test]
    fn a_dump_into_a_file_that_takes_nothing_is_interrupted_and_the_child_lives_on() {
        let _one = crate::crash::tests::DBGHELP
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (reader, writer) = io::pipe().unwrap();
        let writer = Mutex::new(fs::File::from(std::os::windows::io::OwnedHandle::from(
            writer,
        )));
        let hooks = Hooks {
            write_dump: Arc::new(
                move |process: &Process, _: &fs::File, is_stopped: &dyn Fn() -> bool| {
                    process.write_dump(&writer.lock().unwrap(), is_stopped)
                },
            ),
            dump_limit: Duration::from_millis(100),
            ..Hooks::default()
        };
        let child = Supervised::start(hooks, "silent\n");
        let failed = child.until("crash.dumpFailed");
        assert_eq!(failed["trigger"], "hangWatchdog");
        assert_eq!(failed["error"]["params"]["os_error"], 1460);
        let record = &child.first_record();
        assert_eq!(record["trigger"], "hangWatchdog");
        assert_eq!(record["noDumpReason"], "interrupted");
        assert_eq!(
            record["noDumpDetail"],
            "MiniDumpWriteDump failed: the dump took more than 100 ms"
        );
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

    #[test]
    fn an_end_waits_for_the_dump_of_its_hang_and_a_dump_that_never_returns_is_left_behind() {
        let (begins, begun) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let (returns, returned) = mpsc::channel();
        let (begins, released) = (Mutex::new(begins), Mutex::new(released));
        let hooks = Hooks {
            write_dump: Arc::new(move |_: &Process, _: &fs::File, _: &dyn Fn() -> bool| {
                begins.lock().unwrap().send(()).unwrap();
                // It does not listen.
                let _ = released.lock().unwrap().recv_timeout(LONG);
                returns.send(()).unwrap();
                Ok(utai_supervise::DumpSource::Snapshot)
            }),
            dump_limit: Duration::from_secs(3),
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
