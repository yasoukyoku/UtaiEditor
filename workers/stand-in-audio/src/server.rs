// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{DEFAULT_EXPORT_STEP_MS, DEFAULT_EXPORT_STEPS};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, File},
    io::{self, Write},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_errors::ErrorCode;
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, Id, RpcError, RunId, SendWait,
    Sender, envelope,
    pipe::{PipeCloser, PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{constants::*, methods::*, types::*};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        Performance::QueryPerformanceFrequency,
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

/// How long the stand-in waits for its core. No test is about this time, however busy the machine is.
const LONG: Duration = Duration::from_secs(90);

#[derive(Clone, Debug)]
pub struct Options {
    pub epoch: u32,
    pub refuse_exports: bool,
    pub fail_exports: bool,
    pub fail_load_project: bool,
    pub hold_transport: bool,
    /// A load, and every request behind it, waits as long as this is on.
    pub hold_loads: bool,
    /// An export stands before its last step as long as this is on, and tells its progress again and again.
    pub hold_exports: bool,
    pub export_steps: u64,
    pub export_interval: Duration,
    /// What `engine.describe` answers instead of the state of the stand-in.
    pub describe: Option<EngineDescription>,
    /// Requests of these methods are recorded, but they are not carried out and get no answer.
    pub unanswered: Vec<&'static str>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            epoch: 1,
            refuse_exports: false,
            fail_exports: false,
            fail_load_project: false,
            hold_transport: false,
            hold_loads: false,
            hold_exports: false,
            export_steps: DEFAULT_EXPORT_STEPS,
            export_interval: Duration::from_millis(DEFAULT_EXPORT_STEP_MS),
            describe: None,
            unanswered: vec![],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Received {
    Describe,
    LoadProject(LoadProject),
    Transport(TransportCommand),
    Export(ExportRun),
    Cancel(TaskCancel),
}

struct Shared {
    options: Mutex<Options>,
    received: Mutex<Vec<Received>>,
    current: Mutex<Option<Arc<Connection>>>,
    stopped: AtomicBool,
    arrivals: Mutex<Arrivals>,
    held_sent: AtomicU64,
}

#[derive(Default)]
struct Arrivals {
    received: u64,
    released: u64,
}

pub struct Handle {
    shared: Arc<Shared>,
    closer: PipeCloser,
    thread: Option<JoinHandle<()>>,
}
impl Handle {
    pub fn received(&self) -> Vec<Received> {
        self.shared.received.lock().unwrap().clone()
    }
    pub fn held_answers_sent(&self) -> u64 {
        self.shared.held_sent.load(Ordering::Acquire)
    }
    /// Changes switches for subsequent requests and exports. The epoch is fixed at start.
    pub fn set_options(&self, change: impl FnOnce(&mut Options)) -> Result<(), ErrorObject> {
        let mut options = self.shared.options.lock().unwrap();
        let mut next = options.clone();
        change(&mut next);
        next.epoch = options.epoch;
        validate_options(&next)?;
        *options = next;
        Ok(())
    }
    /// Releases transport commands received up to this call on the current connection.
    /// Later commands follow the hold switch; a release never carries to another connection.
    pub fn release_held_answers(&self) {
        let mut arrivals = self.shared.arrivals.lock().unwrap();
        arrivals.released = arrivals.received;
    }
    /// Sends core a notification that the state of the stand-in gives no reason for. There must be a connection.
    pub fn notify<M: Method>(&self, params: &M::Params) {
        let connection = self.shared.current.lock().unwrap().clone();
        let sender = connection.expect("a connection").sender();
        sender.send_notification::<M>(params, wait()).unwrap();
    }
    /// Returns only after the current connection's zero-drain close completes.
    pub fn end_connection(&self) {
        let connection = self.shared.current.lock().unwrap().clone();
        if let Some(connection) = connection {
            connection.close(Duration::ZERO);
        }
    }
    pub fn stop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        self.closer.close();
        self.end_connection();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn hello() -> Result<Hello, ErrorObject> {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: This process's pseudo-handle is always live and needs no close.
    let current = unsafe { GetCurrentProcess() };
    // SAFETY: All output pointers are aligned and live for the call.
    if unsafe { GetProcessTimes(current, &mut start, &mut end, &mut kernel, &mut user) } == 0 {
        return Err(os_error("GetProcessTimes"));
    }
    let mut frequency = 0;
    // SAFETY: The output is a live i64.
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
        return Err(os_error("QueryPerformanceFrequency"));
    }
    Ok(Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role("audio".into()),
        instance: "audio".into(),
        pid: std::process::id(),
        process_start_time: (u64::from(start.dwHighDateTime) << 32
            | u64::from(start.dwLowDateTime))
        .to_string(),
        capabilities: vec![],
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: frequency,
        build_id: "utai-stand-in-audio".into(),
    })
}
fn os_error(call: &str) -> ErrorObject {
    let number = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    utai_ipc::connection_failed("audio", number, format!("{call}: Win32 {number}"))
}

fn validate_options(options: &Options) -> Result<(), ErrorObject> {
    if options.export_steps == 0
        || Instant::now()
            .checked_add(options.export_interval)
            .is_none()
    {
        return Err(utai_ipc::malformed("audio", "invalid export timing"));
    }
    Ok(())
}

/// Creates the listener before returning. Connections are accepted and closed one at a time.
pub fn start(run: RunId, options: Options) -> Result<Handle, ErrorObject> {
    validate_options(&options)?;
    let local = hello()?;
    let mut listener = PipeListener::new(
        PipeName::new(&run, PipeSuffix::Audio),
        "audio",
        Some("core"),
    )?;
    let closer = listener.closer();
    let shared = Arc::new(Shared {
        options: Mutex::new(options),
        received: Mutex::new(vec![]),
        current: Mutex::new(None),
        stopped: AtomicBool::new(false),
        arrivals: Mutex::new(Arrivals::default()),
        held_sent: AtomicU64::new(0),
    });
    let serving = shared.clone();
    let thread = thread::Builder::new()
        .name("stand-in audio".into())
        .spawn(move || {
            let mut state = State::new(serving.options.lock().unwrap().epoch);
            while !serving.stopped.load(Ordering::Acquire) {
                let stream = match listener.accept(Some(Instant::now() + Duration::from_millis(50)))
                {
                    Ok(Some(stream)) => stream,
                    Ok(None) => continue,
                    Err(_) if serving.stopped.load(Ordering::Acquire) => break,
                    Err(_) => {
                        thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                };
                let check = |hello: &Hello, _: Option<u32>| {
                    if hello.role.0 == "core" {
                        Ok(())
                    } else {
                        Err(utai_ipc::malformed(
                            "audio",
                            format!("the stand-in serves core, not {}", hello.role.0),
                        ))
                    }
                };
                let Ok(connection) = Connection::server(
                    stream,
                    local.clone(),
                    [],
                    Some("core"),
                    run.clone(),
                    check,
                    ConnectionOptions::default(),
                ) else {
                    continue;
                };
                let connection = Arc::new(connection);
                *serving.current.lock().unwrap() = Some(connection.clone());
                if serving.stopped.load(Ordering::Acquire) {
                    connection.close(Duration::ZERO);
                    break;
                }
                *serving.arrivals.lock().unwrap() = Arrivals::default();
                state = serve(connection.clone(), serving.clone(), state);
                connection.close(Duration::from_secs(1));
                *serving.current.lock().unwrap() = None;
            }
            // Only `stop` ends the exports that still run.
            let workers = std::mem::take(&mut state.exports.lock().unwrap().workers);
            for worker in workers {
                let _ = worker.join();
            }
        })
        .map_err(|e| {
            utai_ipc::connection_failed(
                "audio",
                e.raw_os_error().unwrap_or(0) as u32,
                "start stand-in thread",
            )
        })?;
    Ok(Handle {
        shared,
        closer,
        thread: Some(thread),
    })
}

/// Serves one core until its connection ends, and returns the state for the next one.
fn serve(connection: Arc<Connection>, shared: Arc<Shared>, state: State) -> State {
    let (send, receive) = mpsc::channel();
    let live = Arc::new(AtomicBool::new(true));
    let answering = live.clone();
    let sender = connection.sender();
    let working = shared.clone();
    let worker = thread::spawn(move || answer_loop(sender, working, answering, receive, state));
    loop {
        match connection.next_event(Some(Instant::now() + Duration::from_millis(50))) {
            Some(ConnectionEvent::Event(Event::Message(request @ Envelope::Request { .. }))) => {
                let mut arrivals = shared.arrivals.lock().unwrap();
                // Before the request is recorded, so that a test that sees it there can change the switches at once.
                let options = shared.options.lock().unwrap().clone();
                record(&shared, &request);
                arrivals.received += 1;
                let stamp = arrivals.received;
                drop(arrivals);
                let unanswered = matches!(&request, Envelope::Request { method, .. }
                    if options.unanswered.contains(&method.as_str()));
                if !unanswered && send.send((stamp, request, options.hold_transport)).is_err() {
                    break;
                }
            }
            Some(ConnectionEvent::Ended(_)) => break,
            _ => {}
        }
        if !live.load(Ordering::Acquire) {
            break;
        }
    }
    live.store(false, Ordering::Release);
    drop(send);
    worker.join().expect("the stand-in answers")
}

#[derive(Clone)]
struct State {
    loaded: Option<LoadProject>,
    /// The error of the last load, if it failed.
    load_error: Option<ErrorObject>,
    transport: TransportChanged,
    loop_range: Option<Loop>,
    exports: Arc<Mutex<Exports>>,
}
impl State {
    fn new(epoch: u32) -> Self {
        Self {
            loaded: None,
            load_error: None,
            transport: TransportChanged {
                seq: 0,
                state: TransportState::Stopped,
                frame: 0,
                epoch,
                hold: None,
                stops: 0,
            },
            loop_range: None,
            exports: Arc::default(),
        }
    }
    fn describe(&self, exports: Vec<ExportState>) -> EngineDescription {
        EngineDescription {
            epoch: self.transport.epoch,
            loaded_revision: self.loaded.as_ref().map_or(0, |p| p.revision),
            transport: self.transport.clone(),
            exports,
            counters: Counters {
                underruns: 0,
                starvation: 0,
                clock_discontinuities: 0,
                rebuilds_by_reason: BTreeMap::new(),
                pool_bytes: 0,
                read_ahead_fill_frames: 0,
                callback_us: CallbackUs {
                    p50: 0.0,
                    p99: 0.0,
                    max: 0.0,
                },
            },
        }
    }
    fn transport(
        &mut self,
        sender: &Sender,
        id: Id,
        command: TransportCommand,
        held: Option<&AtomicU64>,
    ) -> bool {
        let mut next = self.clone();
        let accepted = match command.op {
            TransportOp::Play => {
                next.transport.state = TransportState::Playing;
                true
            }
            TransportOp::Pause => {
                next.transport.state = TransportState::Paused;
                true
            }
            TransportOp::Stop => {
                next.transport.state = TransportState::Stopped;
                true
            }
            TransportOp::Seek => {
                if let Some(frame) = command.frame {
                    next.transport.frame = frame;
                    true
                } else {
                    false
                }
            }
            TransportOp::SetLoop => {
                if let Some(range) = command.r#loop {
                    next.loop_range = Some(range);
                    true
                } else {
                    false
                }
            }
        };
        let result = TransportResult {
            seq: command.seq,
            accepted,
            state: next.transport.state.clone(),
        };
        let sent = sender
            .send_response::<TransportCommandMethod>(id, &result, wait())
            .is_ok();
        if sent && let Some(count) = held {
            count.fetch_add(1, Ordering::Release);
        }
        if accepted && sent {
            *self = next;
            self.transport.seq = command.seq;
            let _ =
                sender.send_notification::<TransportStateChangedMethod>(&self.transport, wait());
        }
        sent
    }
    /// Why an export of this revision fails, as in the real audio process.
    fn export_error(&self, revision: u64) -> Option<ErrorObject> {
        if self.load_error.is_some() {
            return self.load_error.clone();
        }
        let loaded = self.loaded.as_ref().map(|project| project.revision);
        (loaded != Some(revision)).then(|| ErrorObject {
            code: ErrorCode::AudioNoProject.as_str().into(),
            params: BTreeMap::new(),
            english_detail: format!("The stand-in has not loaded revision {revision}."),
        })
    }
}
fn wait() -> SendWait {
    SendWait::Until(Instant::now() + LONG)
}
#[derive(Default)]
struct Exports {
    running: BTreeMap<String, ExportEntry>,
    /// The oldest first.
    ended: Vec<ExportState>,
    workers: Vec<JoinHandle<()>>,
}
impl Exports {
    fn list(&self) -> Vec<ExportState> {
        let running = self.running.values().map(|entry| entry.state.clone());
        running.chain(self.ended.iter().cloned()).collect()
    }
}
struct ExportEntry {
    cancel: Arc<Cancel>,
    committing: bool,
    state: ExportState,
}
#[derive(Default)]
struct Cancel {
    cancelled: Mutex<bool>,
    changed: Condvar,
}
impl Cancel {
    fn stop(&self) {
        *self.cancelled.lock().unwrap() = true;
        self.changed.notify_all();
    }
    fn pause(&self, interval: Duration, stopped: &AtomicBool) -> bool {
        let until = Instant::now() + interval;
        let mut cancelled = self.cancelled.lock().unwrap();
        while !*cancelled && !stopped.load(Ordering::Acquire) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            cancelled = self
                .changed
                .wait_timeout(cancelled, left.min(Duration::from_millis(20)))
                .unwrap()
                .0;
        }
        true
    }
}

fn answer_loop(
    sender: Sender,
    shared: Arc<Shared>,
    live: Arc<AtomicBool>,
    receive: mpsc::Receiver<(u64, Envelope, bool)>,
    mut state: State,
) -> State {
    let epoch = state.transport.epoch;
    let exports = state.exports.clone();
    let mut held: VecDeque<(u64, Id, TransportCommand, bool)> = VecDeque::new();
    while live.load(Ordering::Acquire) {
        let options = shared.options.lock().unwrap().clone();
        let released = shared.arrivals.lock().unwrap().released;
        while held.front().is_some_and(|(stamp, _, _, hold)| {
            !hold || !options.hold_transport || *stamp <= released
        }) {
            let (_, id, command, hold) = held.pop_front().unwrap();
            if !live.load(Ordering::Acquire) || !sender.can_send() {
                break;
            }
            state.transport(&sender, id, command, hold.then_some(&shared.held_sent));
        }
        let (stamp, request, hold) = match receive.recv_timeout(Duration::from_millis(10)) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        let Envelope::Request { id, method, params } = request else {
            continue;
        };
        // Switches may have changed while the loop waited for this request.
        let mut options = shared.options.lock().unwrap().clone();
        while method == ENGINE_LOAD_PROJECT && options.hold_loads && live.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(5));
            options = shared.options.lock().unwrap().clone();
        }
        // The connection runner validated parameters before delivering this request.
        match method.as_str() {
            ENGINE_LOAD_PROJECT => {
                let project: LoadProject =
                    serde_json::from_value(params).expect("validated load project");
                if options.fail_load_project {
                    let error = utai_ipc::malformed("audio", "injected load-project error");
                    state.load_error = Some(error.clone());
                    let _ = sender.send_error(id, RpcError::application(error), wait());
                } else {
                    state.loaded = Some(project);
                    state.load_error = None;
                    let _ = sender.send_response::<EngineLoadProjectMethod>(
                        id,
                        &Epoch { epoch },
                        wait(),
                    );
                }
            }
            ENGINE_APPLY_EDITS => {
                let _ = sender.send_response::<EngineApplyEditsMethod>(
                    id,
                    &AppliedAtBlock {
                        applied_at_block: 0,
                    },
                    wait(),
                );
            }
            ENGINE_DESCRIBE => {
                let exports = exports.lock().unwrap();
                let own = || state.describe(exports.list());
                let description = options.describe.unwrap_or_else(own);
                let _ = sender.send_response::<EngineDescribeMethod>(id, &description, wait());
            }
            TRANSPORT_COMMAND => {
                let command: TransportCommand =
                    serde_json::from_value(params).expect("validated transport command");
                held.push_back((stamp, id, command, hold));
            }
            EXPORT_RUN => {
                let run: ExportRun = serde_json::from_value(params).expect("validated export run");
                let accepted = !options.refuse_exports
                    && !exports.lock().unwrap().running.contains_key(&run.task_id);
                let _ = sender.send_response::<ExportRunMethod>(
                    id,
                    &TaskCancelResult { accepted },
                    wait(),
                );
                if accepted && let Some(error) = state.export_error(run.revision) {
                    let finished = ExportFinished {
                        task_id: run.task_id.clone(),
                        outcome: Outcome::Failed,
                        error: Some(error),
                    };
                    let _ = sender.send_notification::<ExportFinishedMethod>(&finished, wait());
                    exports.lock().unwrap().ended.push(ExportState {
                        run,
                        rendered_frames: 0,
                        finished: Some(finished),
                    });
                } else if accepted {
                    let cancel = Arc::new(Cancel::default());
                    let entry = ExportEntry {
                        cancel: cancel.clone(),
                        committing: false,
                        state: ExportState {
                            run: run.clone(),
                            rendered_frames: 0,
                            finished: None,
                        },
                    };
                    let task = run.task_id.clone();
                    let (working, known) = (shared.clone(), exports.clone());
                    let mut exports = exports.lock().unwrap();
                    exports.running.insert(task, entry);
                    exports.workers.push(thread::spawn(move || {
                        export(&working, &run, &options, &cancel, &known);
                    }));
                }
            }
            TASK_CANCEL => {
                let cancel: TaskCancel = serde_json::from_value(params).expect("validated cancel");
                let exports = exports.lock().unwrap();
                let control = exports
                    .running
                    .get(&cancel.task_id)
                    .filter(|entry| !entry.committing)
                    .map(|entry| &entry.cancel);
                let accepted = control.is_some();
                let _ = sender.send_response::<TaskCancelMethod>(
                    id,
                    &TaskCancelResult { accepted },
                    wait(),
                );
                // Keep the exports lock until the answer is queued and cancellation is visible.
                if let Some(control) = control {
                    control.stop();
                }
            }
            _ => {
                if let Envelope::Error { error, .. } =
                    envelope::unknown_request(id.clone(), &method, "audio")
                {
                    let _ = sender.send_error(id, error, wait());
                }
            }
        }
    }
    state
}

/// Goes on when the connection ends, as in the real audio process.
fn export(
    shared: &Shared,
    run: &ExportRun,
    options: &Options,
    cancel: &Cancel,
    exports: &Mutex<Exports>,
) {
    let mut outcome = Outcome::Completed;
    let work = (|| -> io::Result<()> {
        let mut file = File::create(&run.temp_path)?;
        let total = run
            .range_frames
            .end_frame
            .saturating_sub(run.range_frames.start_frame)
            .max(0) as u64;
        let mut step = 0;
        while step < options.export_steps {
            if cancel.pause(options.export_interval, &shared.stopped) {
                outcome = Outcome::Cancelled;
                return Ok(());
            }
            if step + 1 < options.export_steps || !shared.options.lock().unwrap().hold_exports {
                step += 1;
            }
            let progress = ExportProgress {
                task_id: run.task_id.clone(),
                rendered_frames: (u128::from(total) * u128::from(step)
                    / u128::from(options.export_steps)) as u64,
                total_frames: total,
            };
            if let Some(entry) = exports.lock().unwrap().running.get_mut(&run.task_id) {
                entry.state.rendered_frames = progress.rendered_frames;
            }
            tell::<ExportProgressMethod>(shared, &progress);
            if options.fail_exports {
                outcome = Outcome::Failed;
                return Ok(());
            }
        }
        let mut entries = exports.lock().unwrap();
        if let Some(entry) = entries.running.get_mut(&run.task_id) {
            entry.committing = true;
        }
        let cancelled = *cancel.cancelled.lock().unwrap();
        drop(entries);
        if cancelled || shared.stopped.load(Ordering::Acquire) {
            outcome = Outcome::Cancelled;
            return Ok(());
        }
        writeln!(file, "utai stand-in export")?;
        serde_json::to_writer(&mut file, run)?;
        writeln!(file)?;
        drop(file);
        // std's Windows rename replaces a file at the destination.
        fs::rename(&run.temp_path, &run.output_path)?;
        Ok(())
    })();
    // Terminal failures and early cancellation also stop accepting cancellation before notification.
    let cancelled = {
        let mut entries = exports.lock().unwrap();
        if let Some(entry) = entries.running.get_mut(&run.task_id) {
            entry.committing = true;
        }
        *cancel.cancelled.lock().unwrap()
    };
    if cancelled {
        outcome = Outcome::Cancelled;
    }
    let error = work.err().filter(|_| !cancelled).map(|_| ErrorObject {
        code: ErrorCode::ExportFailed.as_str().into(),
        params: BTreeMap::new(),
        english_detail: "The stand-in export could not write its output.".into(),
    });
    if error.is_some() {
        outcome = Outcome::Failed;
    }
    if outcome != Outcome::Completed {
        let _ = fs::remove_file(&run.temp_path);
    }
    let finished = ExportFinished {
        task_id: run.task_id.clone(),
        outcome,
        error,
    };
    // Under the same lock as the answer to `engine.describe`, so that an answer that says less never comes after this.
    let mut exports = exports.lock().unwrap();
    tell::<ExportFinishedMethod>(shared, &finished);
    if let Some(mut entry) = exports.running.remove(&run.task_id) {
        entry.state.finished = Some(finished);
        exports.ended.push(entry.state);
    }
}

/// Tells the core that is there now. It need not be the one that asked for the export.
fn tell<M: Method>(shared: &Shared, params: &M::Params) {
    let connection = shared.current.lock().unwrap().clone();
    if let Some(connection) = connection {
        let _ = connection.sender().send_notification::<M>(params, wait());
    }
}

fn record(shared: &Shared, request: &Envelope) {
    let Envelope::Request { method, params, .. } = request else {
        return;
    };
    let received = match method.as_str() {
        ENGINE_DESCRIBE => Some(Received::Describe),
        ENGINE_LOAD_PROJECT => Some(Received::LoadProject(
            serde_json::from_value(params.clone()).expect("validated load project"),
        )),
        TRANSPORT_COMMAND => Some(Received::Transport(
            serde_json::from_value(params.clone()).expect("validated transport"),
        )),
        EXPORT_RUN => Some(Received::Export(
            serde_json::from_value(params.clone()).expect("validated export"),
        )),
        TASK_CANCEL => Some(Received::Cancel(
            serde_json::from_value(params.clone()).expect("validated cancel"),
        )),
        _ => None,
    };
    if let Some(received) = received {
        shared.received.lock().unwrap().push(received);
    }
}
