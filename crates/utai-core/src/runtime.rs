// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    config::Config,
    crash,
    document::{
        self, Asker, Change, Closed, Early, Export, Open, Opening, Request, State, WAIT_LIMIT,
    },
    journal::{self, Job},
    links::{self, Control},
    logs, platform,
    settings::Settings,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_crash::StartReport;
use utai_doc::Document;
use utai_errors::ErrorCode;
use utai_ipc::{
    Connection, ConnectionEvent, Envelope, Event, Id, PeerHello, RpcError, SendError, SendWait,
    envelope,
    pipe::{PipeCloser, PipeListener, PipeName, PipeSuffix},
};
use utai_jobs::TaskTable;
use utai_log::{Level, Logger, files::ReadError};
use utai_protocol::{constants::*, methods::*, types::*};

pub const AUDIO_REQUEST_TIMEOUT_MS: u64 = 10000;
pub const FORWARD_LIMIT: usize = 1024;
const DISPATCH_TICK: Duration = Duration::from_millis(10);
const FANOUT_LOG_INTERVAL: Duration = Duration::from_secs(60);
const SHUTDOWN_AUDIO_DRAIN: Duration = Duration::from_millis(500);
const SHUTDOWN_SESSION_DRAIN: Duration = Duration::from_secs(1);
const SHUTDOWN_GUARDIAN_DRAIN: Duration = Duration::from_secs(1);
/// What the last messages get when the time of the shutdown is over already. An end without `session.done` counts as a
/// failure, so it must not depend on how long the disk took.
const SHUTDOWN_DRAIN_MIN: Duration = Duration::from_millis(200);

#[derive(Clone, Copy)]
pub(crate) enum Source {
    Guardian,
    Audio,
    Session(u64),
}
pub(crate) enum Input {
    Session(u64, Box<Session>),
    Audio(Arc<Connection>),
    Event(Source, Box<ConnectionEvent>),
    Failure(Box<ErrorObject>),
    /// The answer of the log thread to a request of a session.
    Log(u64, Id, Box<logs::Answer>),
    /// What the journal thread says to the job before.
    Journal(Box<journal::Answer>),
}
type Admission = Arc<Mutex<Option<(Hello, bool)>>>;
pub(crate) struct Session {
    pub connection: Arc<Connection>,
    pub metadata: Admission,
    pub ready: bool,
    pub role: String,
    pub pid: u32,
    pub dropped: u64,
    pub last_drop_log: Option<Instant>,
    pub last_error_log: Option<Instant>,
    pub send_errors: u64,
    pub requests: BTreeMap<Id, String>,
}
enum ForwardKind {
    Transport,
    Cancel,
}
enum PendingKind {
    Forward {
        session: u64,
        id: Id,
        kind: ForwardKind,
    },
    Load,
    Export(String),
}
struct Pending {
    kind: PendingKind,
    at: Instant,
}
/// The guardian asked core to end.
#[derive(Clone, Copy)]
struct Ending {
    deadline: Instant,
    /// How long core may still wait for the journal thread.
    until: Instant,
    journal: LastJob,
}
/// The journal thread gets a last job when nothing else waits for it.
#[derive(Clone, Copy, PartialEq)]
enum LastJob {
    NotSent,
    Sent,
    Done,
}

pub(crate) fn app_error(code: ErrorCode, params: Value, detail: &str) -> ErrorObject {
    ErrorObject {
        code: code.as_str().into(),
        params: serde_json::from_value(params).expect("error parameters"),
        english_detail: detail.into(),
    }
}
fn gone() -> ErrorObject {
    utai_ipc::peer_gone(
        "audio",
        "Audio is unavailable; it may have carried out a sent request.",
    )
}
fn timeout(milliseconds: u64) -> ErrorObject {
    utai_ipc::timeout(
        "audio",
        milliseconds,
        if milliseconds == 0 {
            "The request was not sent to audio: no forwarding capacity was available."
        } else {
            "The audio request timed out; audio may have carried it out."
        },
    )
}
/// What a change or an export gets that core does not begin any more.
fn ending() -> ErrorObject {
    utai_ipc::timeout("core", 0, "The request was not taken: core is ending.")
}
fn export_failed() -> ErrorObject {
    app_error(ErrorCode::ExportFailed, json!({}), "The export failed.")
}
fn timestamp() -> String {
    utai_log::timestamp().unwrap_or_else(|_| panic!("timestamp capture failed"))
}

struct Core {
    /// Whether core takes `doc.newTestProject`.
    #[cfg(any(test, feature = "diag"))]
    diag: bool,
    log: Arc<Logger>,
    guardian: Arc<Connection>,
    audio: Option<Arc<Connection>>,
    sessions: BTreeMap<u64, Session>,
    count: Arc<AtomicUsize>,
    document: State,
    journal: mpsc::Sender<Job>,
    ending: Option<Ending>,
    settings: Settings,
    jobs: TaskTable,
    pending: BTreeMap<Id, Pending>,
    forwarded: usize,
    /// The requests for the log thread.
    logs: mpsc::SyncSender<logs::Job>,
    /// The sessions whose log request is open.
    log_requests: BTreeSet<u64>,
    transport_seq: u64,
    engine: EngineStatus,
    /// Why audio stays off until UtaiEditor starts again, as the guardian said in an end. It stays for the rest of the run.
    audio_off: Option<ErrorObject>,
    audio_up_epoch: Option<Option<u32>>,
    /// The revision that audio loaded last or is loading; none after a load that failed or could not be sent.
    audio_revision: Option<u64>,
    last_transport: Option<TransportChanged>,
    started: Instant,
    accept_control: Arc<Control>,
    audio_control: Arc<Control>,
    listener_closer: PipeCloser,
}

/// Runs on the process's main thread, which is the single apply point. `capture` is what the start of crash capture did.
pub fn run(config: Config, capture: &StartReport) -> i32 {
    if fs::create_dir_all(&config.log_dir).is_err() {
        eprintln!("UTAI_LOG_DIR could not be created");
        return 1;
    }
    let log = match Logger::new(
        &config.log_dir,
        &config.instance,
        "core",
        config.run.as_str(),
    ) {
        Ok(log) => Arc::new(log),
        Err(_) => {
            eprintln!("UTAI_LOG_DIR could not be opened");
            return 1;
        }
    };
    crash::report_panics(log.clone());
    write_log(
        &log,
        Level::Info,
        "core.started",
        json!({"run":config.run.as_str(),"instance":config.instance,"guardianPipe":config.guardian_pipe,"corePipe":config.core_pipe,"audioPipe":config.audio_pipe,"diag":config.diag}),
        None,
    );
    crash::log_start(&log, capture);
    let store = journal::Files::new(config.data_root.clone());
    serve(config, log, store)
}

/// All of core behind its log. A test calls it with a disk of its own.
fn serve(config: Config, log: Arc<Logger>, store: impl journal::Store) -> i32 {
    let registry = Arc::new(links::Registry::default());
    let start = (|| -> Result<_, ErrorObject> {
        let listener =
            PipeListener::new(PipeName::new(&config.run, PipeSuffix::Core), "core", None)?;
        let hello = platform::hello(&config.instance)?;
        let guardian = links::guardian(&config, &hello, &registry)?;
        Ok((listener, hello, guardian))
    })();
    let (listener, hello, guardian) = match start {
        Ok(value) => value,
        Err(error) => {
            write_log(
                &log,
                Level::Error,
                "core.forwardFailed",
                json!({"error":error}),
                Some(&error.code),
            );
            for c in registry.seal() {
                c.close(Duration::ZERO);
            }
            registry.report_closed(&log);
            return exiting(&log, 1);
        }
    };
    write_log(&log, Level::Info, "core.guardianReady", json!({}), None);
    let (send, receive) = mpsc::sync_channel(256);
    let count = Arc::new(AtomicUsize::new(0));
    let accept_control = Arc::new(Control {
        registry: registry.clone(),
        ..Control::default()
    });
    let audio_control = Arc::new(Control {
        registry: registry.clone(),
        ..Control::default()
    });
    let listener_closer = listener.closer();
    let threads = (|| -> Result<_, ErrorObject> {
        let logs = logs::start(
            config.log_dir.clone(),
            config.run.as_str()[..8].to_owned(),
            send.clone(),
        )?;
        let answers = send.clone();
        let journal = journal::start(
            store,
            config.run.as_str().to_owned(),
            log.clone(),
            // This can wait for room, because the dispatcher takes inputs until it ends.
            move |answer| answers.send(Input::Journal(Box::new(answer))).is_ok(),
        )?;
        let _ = journal.send(Job::Open { again: false });
        links::pump(guardian.clone(), Source::Guardian, send.clone())?;
        links::accept(
            listener,
            hello.clone(),
            config.run.clone(),
            links::Admission {
                diag: config.diag,
                count: count.clone(),
                log: log.clone(),
            },
            accept_control.clone(),
            send.clone(),
        )?;
        links::audio(
            config.run.clone(),
            hello,
            audio_control.clone(),
            send.clone(),
            log.clone(),
        )?;
        Ok((logs, journal))
    })();
    let (logs, journal) = match threads {
        Ok(threads) => threads,
        Err(error) => {
            accept_control.stop.store(true, Ordering::Release);
            listener_closer.close();
            audio_control.stop.store(true, Ordering::Release);
            for c in registry.seal() {
                c.close(Duration::ZERO);
            }
            registry.report_closed(&log);
            write_log(
                &log,
                Level::Error,
                "core.forwardFailed",
                json!({"error":error}),
                Some(&error.code),
            );
            return exiting(&log, 1);
        }
    };
    let settings = Settings::new(config.app_root.clone(), log.clone());
    let mut core = Core {
        #[cfg(any(test, feature = "diag"))]
        diag: config.diag,
        log,
        guardian,
        audio: None,
        sessions: BTreeMap::new(),
        count,
        document: State::Opening(Default::default()),
        journal,
        ending: None,
        settings,
        jobs: TaskTable::default(),
        pending: BTreeMap::new(),
        forwarded: 0,
        logs,
        log_requests: BTreeSet::new(),
        transport_seq: 0,
        engine: EngineStatus {
            state: EngineState::Down,
            epoch: None,
            error: None,
        },
        audio_off: None,
        audio_up_epoch: None,
        audio_revision: None,
        last_transport: None,
        started: Instant::now(),
        accept_control,
        audio_control,
        listener_closer,
    };
    let mut heartbeat = Instant::now();
    let mut heartbeat_seq = 0;
    let exit = loop {
        let now = Instant::now();
        if now >= heartbeat {
            heartbeat_seq += 1;
            let sent = core
                .guardian
                .sender()
                .send_notification::<SessionHeartbeatMethod>(
                    &Heartbeat {
                        seq: heartbeat_seq,
                        sent_qpc: platform::qpc(),
                        busy: None,
                    },
                    SendWait::NoWait,
                );
            if let Err(error) = sent
                && !matches!(error, SendError::NoRoom)
            {
                core.log(
                    Level::Error,
                    "core.forwardFailed",
                    json!({"component":"guardian","reason":format!("{error:?}")}),
                    None,
                );
                break 1;
            }
            heartbeat = now + Duration::from_millis(HEARTBEAT_INTERVAL_MS);
        }
        registry.report_closed(&core.log);
        if core.can_end() {
            break 0;
        }
        core.tick();
        match receive.recv_timeout(DISPATCH_TICK) {
            Ok(Input::Session(id, session)) => {
                core.sessions.insert(id, *session);
            }
            // A link that was made just before core heard that audio stays off.
            Ok(Input::Audio(connection)) if core.audio_off.is_some() => {
                connection.close(Duration::ZERO);
            }
            Ok(Input::Audio(connection)) => {
                core.audio = Some(connection);
                core.audio_up_epoch = None;
                let format = core
                    .document()
                    .and_then(|document| document.sample_rate_hz());
                if format.is_some() {
                    core.refresh();
                } else {
                    core.audio_up(None);
                    core.engine_status(EngineStatus {
                        state: EngineState::Running,
                        epoch: None,
                        error: None,
                    });
                }
            }
            Ok(Input::Failure(error)) => core.log(
                Level::Warn,
                "core.forwardFailed",
                json!({"error":error}),
                Some(&error.code),
            ),
            Ok(Input::Event(source, event)) => {
                if let Some(exit) = core.event(source, *event) {
                    break exit;
                }
            }
            Ok(Input::Log(session, id, answer)) => core.log_answer(session, id, *answer),
            Ok(Input::Journal(answer)) => core.journal_answer(*answer),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break 1,
        }
    };
    core.accept_control.stop.store(true, Ordering::Release);
    core.listener_closer.close();
    core.audio_control.stop.store(true, Ordering::Release);
    for connection in registry.seal() {
        connection.close(Duration::ZERO);
    }
    registry.report_closed(&core.log);
    exiting(&core.log, exit)
}

/// The last line of a core that ends by itself, and its exit code.
fn exiting(log: &Logger, code: i32) -> i32 {
    let code = crash::exit_code(code);
    write_log(
        log,
        Level::Info,
        "core.exiting",
        json!({"exitCode":code}),
        None,
    );
    code
}

pub(crate) fn write_log(
    log: &Logger,
    level: Level,
    event: &str,
    fields: Value,
    code: Option<&str>,
) {
    let message = match event {
        "link.stats" => "The link ended with its final traffic counts.",
        "core.started" => "Core started with the guardian environment.",
        "core.guardianReady" => "Core completed the guardian handshake.",
        "core.sessionAccepted" => "Core admitted a session.",
        "core.sessionRefused" => "Core refused the peer identity or session limit.",
        "core.sessionEnded" => "The session ended.",
        "core.audioUp" => "The audio link is ready.",
        "core.audioDown" => "The audio link ended.",
        "core.docOpened" => "Core has the document of the journal.",
        "core.noDocument" => "The journal gives no document.",
        "core.docCommitted" => "The command is recorded in the journal.",
        "core.docRefused" => "Changes were not made, because they could not be recorded.",
        "core.recover" => "The user chose what to do without a document.",
        "core.docNotBegun" => "What the user chose was not done. The old journal is as it was.",
        "core.journalNotDone" => {
            "Core ends before the journal is in order. It can have a refused change or lack a recorded one."
        }
        "task.started" => "The export task started.",
        "task.ended" => "The export task reached a terminal state.",
        "settings.changed" => "A setting was written.",
        "settings.setAside" => "The settings file was bad and is kept under another name.",
        "settings.refused" => "A request for the settings was refused.",
        "storage.held" => "Another program held a file.",
        "journal.damaged" => "The journal is damaged or lacks something that was recorded.",
        "journal.markFailed" => {
            "The mark that counts the openings of the journal could not be written or removed."
        }
        "journal.notReplayed" => {
            "The last openings of the journal ended core, so core does not open it by itself."
        }
        "journal.notStartedAnew" => {
            "Starting the journal anew failed. Core reads the file again before it goes on."
        }
        "journal.replaced" => {
            "The journal does not have the document of core, which is kept under another name."
        }
        "journal.tailCut" => "The journal ended with an unfinished append, which was cut off.",
        "journal.waited" => "It took long to record a group of commands.",
        "core.forwardFailed" => "An operation or forwarded message failed.",
        "listener.acceptFailed" => "The pipe listener could not accept a connection.",
        "core.fanoutDropped" => "A session send had no queue room.",
        "core.shutdown" => "Core received a shutdown notification.",
        "core.exiting" => "Core is exiting with the recorded code.",
        "core.panic" => "Core panicked.",
        "crash.capture" => "Core prepared for a crash.",
        "crash.channelFailed" => "Core could not connect to the dump server and runs without it.",
        "crash.panicDump" => "The request for the dump of a panic ended.",
        _ => "Core received a process lifecycle notification.",
    };
    let fields = fields.as_object().expect("log fields").clone();
    log.log_or_report(level, event, message, fields, code);
}
impl Core {
    fn log(&self, level: Level, event: &str, fields: Value, code: Option<&str>) {
        write_log(&self.log, level, event, fields, code);
    }
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    fn sent(&mut self, session: u64, result: Result<(), SendError>) {
        if matches!(result, Err(SendError::NoRoom)) {
            let Some(peer) = self.sessions.get_mut(&session) else {
                return;
            };
            peer.dropped += 1;
            let now = Instant::now();
            if peer
                .last_drop_log
                .is_none_or(|at| now.duration_since(at) >= FANOUT_LOG_INTERVAL)
            {
                peer.last_drop_log = Some(now);
                let fields = json!({"role":peer.role,"pid":peer.pid,"dropped":peer.dropped});
                self.log(Level::Warn, "core.fanoutDropped", fields, None);
            }
        }
    }
    fn reply_sent(&mut self, session: u64, id: Id, result: Result<(), SendError>) {
        let method = self
            .sessions
            .get_mut(&session)
            .and_then(|peer| peer.requests.remove(&id))
            .unwrap_or_else(|| "unknown".into());
        let ended = self
            .sessions
            .get(&session)
            .is_none_or(|peer| !peer.connection.sender().can_send());
        if let (Err(SendError::Error(_)), true) = (&result, ended) {
            // The session's connection has ended; its Ended event is logged when it is handled.
        } else if let Err(SendError::Error(error)) = result {
            self.log(
                Level::Warn,
                "core.forwardFailed",
                json!({"method":method,"error":error}),
                Some(&error.code),
            );
            if let Some(peer) = self.sessions.get(&session) {
                let replacement = peer.connection.sender().send_error(
                    id,
                    RpcError::protocol(INTERNAL_ERROR, error),
                    SendWait::NoWait,
                );
                self.sent(session, replacement);
            }
        } else {
            self.sent(session, result);
        }
    }
    fn reply<M: Method>(&mut self, session: u64, id: Id, result: &M::Result) {
        if let Some(peer) = self.sessions.get(&session) {
            let sent =
                peer.connection
                    .sender()
                    .send_response::<M>(id.clone(), result, SendWait::NoWait);
            self.reply_sent(session, id, sent);
        }
    }
    fn rpc_error(&mut self, session: u64, id: Id, error: RpcError) {
        if let Some(peer) = self.sessions.get(&session) {
            let sent = peer
                .connection
                .sender()
                .send_error(id.clone(), error, SendWait::NoWait);
            self.reply_sent(session, id, sent);
        }
    }
    fn error(&mut self, session: u64, id: Id, error: ErrorObject) {
        self.rpc_error(session, id, RpcError::application(error));
    }
    /// For parameters that have the form of the contract and cannot be used all the same.
    fn invalid(&mut self, session: u64, id: Id, detail: &str) {
        let role = self.sessions.get(&session).map(|peer| peer.role.clone());
        let error = utai_ipc::malformed(&role.unwrap_or_default(), detail);
        self.rpc_error(session, id, RpcError::protocol(INVALID_PARAMS, error));
    }
    fn notice<M: Method>(&mut self, session: u64, params: &M::Params) {
        if let Some(peer) = self.sessions.get(&session) {
            let sent = peer
                .connection
                .sender()
                .send_notification::<M>(params, SendWait::NoWait);
            if let Err(SendError::Error(error)) = sent {
                if let Some(peer) = self.sessions.get_mut(&session) {
                    peer.send_errors += 1;
                    let now = Instant::now();
                    if peer
                        .last_error_log
                        .is_none_or(|at| now.duration_since(at) >= FANOUT_LOG_INTERVAL)
                    {
                        peer.last_error_log = Some(now);
                        let fields = json!({"method":M::NAME,"error":error,"role":peer.role,"pid":peer.pid,"repeats":peer.send_errors});
                        self.log(Level::Warn, "core.forwardFailed", fields, Some(&error.code));
                    }
                }
            } else {
                self.sent(session, sent);
            }
        }
    }
    fn fanout<M: Method>(&mut self, params: &M::Params) {
        let ids: Vec<_> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.ready && (s.role == "shell" || s.role == "test"))
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.notice::<M>(id, params);
        }
    }
    fn audio_up(&mut self, epoch: Option<u32>) {
        if self.audio_up_epoch != Some(epoch) {
            self.audio_up_epoch = Some(epoch);
            self.log(
                Level::Info,
                "core.audioUp",
                epoch.map_or_else(|| json!({}), |epoch| json!({"epoch":epoch})),
                None,
            );
        }
    }
    fn engine_status(&mut self, status: EngineStatus) {
        if self.engine != status {
            self.engine = status.clone();
            self.fanout::<EngineStatusMethod>(&status);
        }
    }
    /// What a request for audio gets while there is no audio link: why audio stays off, once the guardian has said so, and
    /// otherwise that it is gone for now.
    fn unavailable(&self) -> ErrorObject {
        self.audio_off.clone().unwrap_or_else(gone)
    }
    /// The guardian tells what became of another process: `proc.started`, `proc.ended` or `proc.restarting`. The connection
    /// has checked the fields. An end with an error is one after which the process stays off until UtaiEditor starts again.
    fn heard(&mut self, message: &Envelope) {
        let Envelope::Notification { method, params } = message else {
            return;
        };
        // Only an end can say that the process stays off.
        let error = if method == PROC_ENDED {
            let ended = envelope::typed_params::<ProcEndedMethod>(message, "guardian").ok();
            ended.and_then(|ended| ended.error)
        } else {
            None
        };
        match &error {
            Some(error) => self.log(Level::Warn, method, params.clone(), Some(&error.code)),
            None => self.log(Level::Info, method, params.clone(), None),
        }
        if params["role"] != Role::AUDIO {
            return;
        }
        let Some(error) = error else {
            return;
        };
        let reason = format!("audio stays off ({})", error.code);
        self.audio_off = Some(error);
        // No audio comes any more in this run, so core no longer looks for one. A process that the guardian gave up
        // because it did not end may still hold its link, which would keep requests until they time out.
        self.audio_control.stop.store(true, Ordering::Release);
        match self.audio.clone() {
            Some(audio) => {
                audio.close(Duration::ZERO);
                self.audio_lost(reason);
            }
            None => self.engine_status(EngineStatus {
                state: EngineState::Down,
                epoch: None,
                error: self.audio_off.clone(),
            }),
        }
    }
    fn event(&mut self, source: Source, event: ConnectionEvent) -> Option<i32> {
        match (source, event) {
            (Source::Session(id), ConnectionEvent::Ready(ready)) => {
                if let PeerHello::Client(hello) = ready.peer {
                    if let Some(session) = self.sessions.get_mut(&id) {
                        session.ready = true;
                        session.role = hello.role.0.clone();
                        session.pid = hello.pid;
                    }
                    self.log(
                        Level::Info,
                        "core.sessionAccepted",
                        json!({"role":hello.role,"pid":hello.pid}),
                        None,
                    );
                    if hello.role.0 == "shell" || hello.role.0 == "test" {
                        self.notice::<EngineStatusMethod>(id, &self.engine.clone());
                        if let Some(last) = self.last_transport.clone() {
                            self.notice::<TransportStateChangedMethod>(id, &last);
                        }
                    }
                }
            }
            (Source::Session(id), ConnectionEvent::Ended(_)) => {
                if let Some(session) = self.sessions.remove(&id)
                    && let Some((hello, true)) = session.metadata.lock().unwrap().as_ref()
                {
                    self.count.fetch_sub(1, Ordering::AcqRel);
                    self.log(
                        Level::Info,
                        "core.sessionEnded",
                        json!({"role":hello.role,"pid":hello.pid}),
                        None,
                    );
                }
            }
            (Source::Guardian, ConnectionEvent::Ended(reason)) => {
                self.log(
                    Level::Error,
                    "core.forwardFailed",
                    json!({"component":"guardian","reason":format!("{reason:?}")}),
                    None,
                );
                return Some(1);
            }
            // Unless core has let that link go already, because audio stays off.
            (Source::Audio, ConnectionEvent::Ended(reason)) if self.audio.is_some() => {
                self.audio_lost(format!("{reason:?}"))
            }
            (Source::Guardian, ConnectionEvent::Event(Event::Message(message))) => match &message {
                Envelope::Notification { method, .. } if method == SESSION_SHUTDOWN => {
                    let shutdown =
                        envelope::typed_params::<SessionShutdownMethod>(&message, "guardian")
                            .expect("validated shutdown");
                    self.begin_ending(shutdown);
                }
                Envelope::Notification { method, .. }
                    if [PROC_STARTED, PROC_ENDED, PROC_RESTARTING].contains(&method.as_str()) =>
                {
                    self.heard(&message)
                }
                Envelope::Request { id, method, .. } => {
                    if let Envelope::Error { error, .. } =
                        envelope::unknown_request(id.clone(), method, "core")
                    {
                        let _ =
                            self.guardian
                                .sender()
                                .send_error(id.clone(), error, SendWait::NoWait);
                    }
                }
                _ => {}
            },
            (
                Source::Session(session),
                ConnectionEvent::Event(Event::Message(message @ Envelope::Request { .. })),
            ) => self.request(session, message),
            (Source::Audio, ConnectionEvent::Event(Event::Message(message)))
                if self.audio.is_some() =>
            {
                self.audio_message(message)
            }
            _ => {}
        }
        None
    }
    fn request(&mut self, session: u64, message: Envelope) {
        let Envelope::Request { id, method, params } = message else {
            return;
        };
        if let Some(peer) = self.sessions.get_mut(&session) {
            peer.requests.insert(id.clone(), method.clone());
        }
        match method.as_str() {
            DOC_GET_SNAPSHOT | DOC_GET_RANGE | DOC_APPLY | DOC_RECOVER | EXPORT_START => {
                self.document_request(Request::new(session, id, method, params))
            }
            #[cfg(any(test, feature = "diag"))]
            DOC_NEW_TEST_PROJECT if self.diag => {
                self.document_request(Request::new(session, id, method, params))
            }
            TRANSPORT_COMMAND => {
                if self.audio.is_none() {
                    self.error(session, id, self.unavailable());
                } else if self.forwarded >= FORWARD_LIMIT {
                    self.error(session, id, timeout(0));
                } else {
                    let mut command: TransportCommand = decode(params);
                    self.transport_seq += 1;
                    command.seq = self.transport_seq;
                    self.forward::<TransportCommandMethod>(
                        session,
                        id,
                        &command,
                        ForwardKind::Transport,
                    );
                }
            }
            SETTINGS_GET => {
                let request: SettingsGet = decode(params);
                match self.settings.get(request.key.as_deref()) {
                    Ok(result) => self.reply::<SettingsGetMethod>(session, id, &result),
                    Err(error) => self.error(session, id, error),
                }
            }
            SETTINGS_SET => {
                let SettingsSet { key, value } = decode(params);
                let written = match self.settings.set(&key, &value) {
                    Ok(()) => {
                        self.reply::<SettingsSetMethod>(session, id, &Empty {});
                        true
                    }
                    Err(refused) => {
                        self.error(session, id, refused.error);
                        refused.written
                    }
                };
                if written {
                    self.fanout::<SettingsChangedMethod>(&SettingsChanged { key, value });
                }
            }
            LOG_SOURCES => self.log_request(session, id, logs::Work::Sources),
            LOG_READ => self.log_request(session, id, logs::Work::Read(decode(params))),
            TASK_LIST => self.reply::<TaskListMethod>(session, id, &self.jobs.list()),
            TASK_CANCEL => {
                let cancel: TaskCancel = decode(params);
                if self.audio.is_some()
                    && self.jobs.get(&cancel.task_id).is_some_and(|t| {
                        t.state == TaskState::Running && t.kind == TaskKind::Export
                    })
                {
                    if self.forwarded >= FORWARD_LIMIT {
                        self.error(session, id, timeout(0));
                    } else {
                        self.forward::<TaskCancelMethod>(session, id, &cancel, ForwardKind::Cancel);
                    }
                } else {
                    self.reply::<TaskCancelMethod>(
                        session,
                        id,
                        &TaskCancelResult { accepted: false },
                    );
                }
            }
            _ => {
                if let Envelope::Error { error, .. } =
                    envelope::unknown_request(id.clone(), &method, "core")
                {
                    self.rpc_error(session, id, error);
                }
            }
        }
    }

    /// The document that the journal has, if there is one.
    fn document(&self) -> Option<&Arc<Document>> {
        match &self.document {
            State::Open(open) => Some(open.document()),
            State::Opening(_) | State::Closed(_) => None,
        }
    }
    /// A request that needs the document. It waits for the opening of the journal, and without a document it gets the
    /// error that says why there is none.
    fn document_request(&mut self, request: Request) {
        let Asker { session, id } = request.asker.clone();
        let reads = request.method == DOC_GET_SNAPSHOT || request.method == DOC_GET_RANGE;
        if self.ending.is_some() && !reads {
            return self.error(session, id, ending());
        }
        let open = match &mut self.document {
            State::Open(open) => open,
            State::Closed(_) if request.method == DOC_RECOVER => {
                return self.recover(request.asker, decode(request.params));
            }
            State::Closed(closed) => {
                let error = closed.error.clone();
                return self.error(session, id, error);
            }
            State::Opening(opening) => {
                if let Err(error) = opening.early.add(request) {
                    self.error(session, id, error);
                }
                return;
            }
        };
        let Request {
            asker,
            at,
            method,
            params,
        } = request;
        let document = open.document().clone();
        let taken = match method.as_str() {
            DOC_GET_SNAPSHOT => {
                let snapshot = open.snapshot();
                return self.reply::<DocGetSnapshotMethod>(session, id, &snapshot);
            }
            DOC_GET_RANGE => {
                if let Some(error) = range_error(&document, &decode(params)) {
                    return self.error(session, id, error);
                }
                let nothing = DocRangeResult {
                    items: vec![],
                    next_cursor: None,
                };
                return self.reply::<DocGetRangeMethod>(session, id, &nothing);
            }
            DOC_APPLY => open.apply(asker, decode(params), &mut platform::uuid),
            // Not even for a new document: what the user sees never goes away by this.
            DOC_RECOVER => return self.invalid(session, id, "There is a document."),
            #[cfg(any(test, feature = "diag"))]
            DOC_NEW_TEST_PROJECT => open.new_test_project(asker, &decode(params)),
            _ => {
                let request = decode(params);
                match open.export(Export { asker, at, request }) {
                    Ok(Some(export)) => return self.start_export(export),
                    Ok(None) => return,
                    Err(error) => Err(error),
                }
            }
        };
        match taken {
            Ok(job) => self.record(job),
            Err(error) => self.error(session, id, error),
        }
    }
    fn record(&mut self, job: Option<Job>) {
        if let Some(job) = job {
            // The thread ends only after the dispatcher, or with a panic, which ends core.
            let _ = self.journal.send(job);
        }
    }
    fn journal_answer(&mut self, answer: journal::Answer) {
        let set_aside = answer.set_aside;
        match answer.outcome {
            journal::Outcome::Opened(opened) => self.opened(opened, set_aside, false),
            journal::Outcome::New(begun) => self.opened(begun, set_aside, true),
            journal::Outcome::Recorded(Ok(())) => self.recorded(set_aside),
            journal::Outcome::Recorded(Err(refused)) => self.refused(refused, set_aside),
            journal::Outcome::Settled => {}
            journal::Outcome::Ended(ended) => self.journal_ended(ended),
        }
    }
    /// The journal was opened, or a `new` one begun, or that failed.
    fn opened(
        &mut self,
        opened: Result<Arc<Document>, journal::Fault>,
        set_aside: Option<DocSetAside>,
        new: bool,
    ) {
        let State::Opening(opening) = &mut self.document else {
            return;
        };
        let Opening { before, early, .. } = std::mem::take(opening);
        let (state, result) = match opened {
            Ok(document) => {
                let revision = document.revision();
                let fields = json!({"revision":revision,"setAside":set_aside});
                self.log(Level::Info, "core.docOpened", fields, None);
                let mut open = if new {
                    Open::new(document)
                } else {
                    Open::marked(document, Instant::now())
                };
                open.hear(set_aside);
                (State::Open(open), Ok(revision))
            }
            Err(fault) => {
                let error = document::error(&fault, false);
                // Without a new one the old file is still the journal, and gives no document for the same reason. But a
                // `before` can find that it has nothing to leave out, and then the user must not have that choice again.
                let not_kept = new && !matches!(fault, journal::Fault::NotReplayed { .. });
                let why = before.clone().filter(|_| not_kept);
                let why = why.unwrap_or_else(|| error.clone());
                let fields = json!({"error":error});
                if new {
                    self.log(Level::Warn, "core.docNotBegun", fields, Some(&error.code));
                } else if before.as_ref() != Some(&error) {
                    self.log(Level::Error, "core.noDocument", fields, Some(&error.code));
                }
                (State::Closed(Closed::new(why, Instant::now())), Err(error))
            }
        };
        // Core tries a held file again and again, and that is no news.
        let news = match &state {
            State::Closed(closed) => before.as_ref() != Some(&closed.error),
            _ => true,
        };
        self.document = state;
        if news {
            self.refresh();
            self.refetch();
        }
        self.carry_out(early, result);
    }
    /// Carries out what waited for the end of an opening. `result` is what it gave.
    fn carry_out(&mut self, early: Early, result: Result<u64, ErrorObject>) {
        for request in early.into_requests() {
            if !request.is_again() {
                self.document_request(request);
                continue;
            }
            let Asker { session, id } = request.asker;
            match result.clone() {
                Ok(revision) => self.reply::<DocRecoverMethod>(session, id, &Revision { revision }),
                Err(error) => self.error(session, id, error),
            }
        }
    }
    /// What the user chose while there is no document.
    fn recover(&mut self, asker: Asker, DocRecover { choice }: DocRecover) {
        if choice == DocRecoverChoice::Before
            && !matches!(&self.document, State::Closed(closed) if closed.has_before())
        {
            let detail = "There is no document without the last changes.";
            return self.invalid(asker.session, asker.id, detail);
        }
        self.log(Level::Info, "core.recover", json!({"choice":choice}), None);
        self.open_again(match choice {
            DocRecoverChoice::Again => Job::Open { again: true },
            DocRecoverChoice::Before => Job::Before,
            DocRecoverChoice::New => Job::New,
        });
        // Now it waits like an `again` that comes during an opening: the result is its answer.
        let params = json!({"choice":DocRecoverChoice::Again});
        let Asker { session, id } = asker;
        self.document_request(Request::new(session, id, DOC_RECOVER.into(), params));
    }
    fn open_again(&mut self, job: Job) {
        if let State::Closed(closed) = &self.document {
            self.document = State::Opening(Opening {
                before: Some(closed.error.clone()),
                new: matches!(job, Job::New | Job::Before),
                early: Early::default(),
            });
            self.record(Some(job));
        }
    }
    /// The changes that were on their way are on the disk. Only now anybody hears of them.
    fn recorded(&mut self, set_aside: Option<DocSetAside>) {
        let State::Open(open) = &mut self.document else {
            return;
        };
        let (batch, next) = open.recorded();
        let news = open.hear(set_aside);
        self.record(next);
        let replaced = match batch.change {
            Change::Commands(_, commands) => {
                for command in &commands {
                    let Asker { session, id } = command.asker.clone();
                    let revision = command.revision;
                    let fields = json!({"revision":revision,"op":command.resolved.op,"clientSeq":command.client_seq});
                    self.log(Level::Debug, "core.docCommitted", fields, None);
                    let applied = DocApplied {
                        revision,
                        committed: true,
                    };
                    self.reply::<DocApplyMethod>(session, id, &applied);
                }
                for command in commands {
                    self.fanout::<DocChangedMethod>(&DocChanged {
                        revision: command.revision,
                        changes: Some(vec![command.resolved]),
                        refetch: None,
                    });
                }
                false
            }
            #[cfg(any(test, feature = "diag"))]
            Change::TestProject(Asker { session, id }) => {
                let revision = batch.document.revision();
                self.reply::<DocNewTestProjectMethod>(session, id, &Revision { revision });
                true
            }
        };
        if replaced || news {
            self.refetch();
        }
        self.refresh();
        for export in batch.exports {
            if self.ending.is_some() {
                self.error(export.asker.session, export.asker.id, ending());
            } else {
                self.start_export(export);
            }
        }
    }
    /// The changes that were on their way could not be recorded. They, and all that waited behind them, are not made.
    fn refused(&mut self, refused: journal::Refused, set_aside: Option<DocSetAside>) {
        let State::Open(open) = &mut self.document else {
            return;
        };
        let news = open.hear(set_aside);
        let before = open.document().clone();
        let replaced = refused.instead.is_some();
        let askers = open.refused(refused.instead);
        let revision = open.document().revision();
        let error = document::error(&refused.fault, true);
        let fields =
            json!({"revision":revision,"replaced":replaced,"requests":askers.len(),"error":error});
        self.log(Level::Warn, "core.docRefused", fields, Some(&error.code));
        for Asker { session, id } in askers {
            self.error(session, id, error.clone());
        }
        if replaced || news {
            self.refetch();
        }
        if replaced {
            // Audio plays what it has until it gets something else, also when it cannot load the new project, or when the
            // new document has no format yet. No export asks for revision 0, so none can be silent because of this.
            self.load(before.load_project().map(|mut project| {
                project.revision = 0;
                project.graph.tracks.clear();
                project
            }));
            self.refresh();
        }
    }
    /// What `doc.getSnapshot` answers is another thing than before.
    fn refetch(&mut self) {
        self.fanout::<DocChangedMethod>(&DocChanged {
            revision: self.document().map_or(0, |document| document.revision()),
            changes: None,
            refetch: Some(true),
        });
    }

    /// Hands a log request to the log thread. A session has at most one open; a second one, and one that finds the queue
    /// full, gets `IPC_TIMEOUT` at once.
    fn log_request(&mut self, session: u64, id: Id, work: logs::Work) {
        if self.log_requests.contains(&session) {
            let detail = "Another log request of this session is still open.";
            return self.error(session, id, utai_ipc::timeout("core", 0, detail));
        }
        match self.logs.try_send(logs::Job { session, id, work }) {
            Ok(()) => {
                self.log_requests.insert(session);
            }
            // The thread ends only after the dispatcher, or with a panic, which ends core; were it gone all the same, the
            // page would ask again later, as when the queue is full.
            Err(mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job)) => {
                let detail = "The log thread has no room for another request.";
                self.error(session, job.id, utai_ipc::timeout("core", 0, detail));
            }
        }
    }
    /// The answer of the log thread. One for a session that has ended is dropped by `reply`.
    fn log_answer(&mut self, session: u64, id: Id, answer: logs::Answer) {
        self.log_requests.remove(&session);
        match answer {
            logs::Answer::Sources(Ok(sources)) => {
                self.reply::<LogSourcesMethod>(session, id, &sources)
            }
            logs::Answer::Read(Ok(lines)) => self.reply::<LogReadMethod>(session, id, &lines),
            logs::Answer::Sources(Err(error)) | logs::Answer::Read(Err(error)) => match error {
                ReadError::Request(detail) => self.invalid(session, id, detail),
                ReadError::Absent(path) => {
                    // ERROR_FILE_NOT_FOUND, by which a page knows a file that is gone.
                    let params = json!({"path":path,"os_error":2});
                    let detail = "A log file could not be read.";
                    self.error(
                        session,
                        id,
                        app_error(ErrorCode::StorageCannotRead, params, detail),
                    );
                }
                ReadError::Unreadable(failure) => {
                    // How long files are held on the machines of users is only known from this line, as for the settings.
                    if let Some(waited) = failure.waited {
                        let fields = json!({"path":failure.path,"tries":waited.tries,
                            "waited_ms":waited.time.as_millis() as u64,"os_error":waited.os_error,"ok":false});
                        self.log(Level::Warn, "storage.held", fields, None);
                    }
                    let params = json!({"path":failure.path,"os_error":failure.os_error as u32});
                    let detail = "A log file could not be read.";
                    self.error(
                        session,
                        id,
                        app_error(ErrorCode::StorageCannotRead, params, detail),
                    );
                }
            },
        }
    }

    fn send_audio<M: Method>(
        &mut self,
        params: &M::Params,
        kind: PendingKind,
    ) -> Result<(), ErrorObject> {
        let Some(audio) = self.audio.as_ref() else {
            return Err(self.unavailable());
        };
        let sender = audio.sender();
        let id = sender.allocate_request_id()?;
        match sender.send_request::<M>(id.clone(), params, SendWait::NoWait) {
            Ok(()) => {
                if matches!(kind, PendingKind::Forward { .. }) {
                    self.forwarded += 1;
                }
                self.pending.insert(
                    id,
                    Pending {
                        kind,
                        at: Instant::now(),
                    },
                );
                Ok(())
            }
            Err(SendError::NoRoom) => Err(timeout(0)),
            Err(SendError::Error(_)) if !sender.can_send() => Err(gone()),
            Err(SendError::Error(error)) => Err(error),
            Err(SendError::Closed) => Err(gone()),
        }
    }
    fn forward<M: Method>(&mut self, session: u64, id: Id, params: &M::Params, kind: ForwardKind) {
        if let Err(error) = self.send_audio::<M>(
            params,
            PendingKind::Forward {
                session,
                id: id.clone(),
                kind,
            },
        ) {
            self.log(
                Level::Warn,
                "core.forwardFailed",
                json!({"method":M::NAME,"error":error}),
                Some(&error.code),
            );
            self.error(session, id, error);
        }
    }
    /// Loads the recorded document in audio.
    fn refresh(&mut self) -> Option<ErrorObject> {
        self.load(self.document().and_then(|document| document.load_project()))
    }
    /// Sends the project to audio, if there are both. Returns why it could not be sent.
    fn load(&mut self, project: Option<LoadProject>) -> Option<ErrorObject> {
        self.audio.as_ref()?;
        let project = project?;
        if let Err(error) = self.send_audio::<EngineLoadProjectMethod>(&project, PendingKind::Load)
        {
            self.load_error(error.clone());
            return Some(error);
        }
        self.audio_revision = Some(project.revision);
        None
    }
    fn load_error(&mut self, error: ErrorObject) {
        self.audio_revision = None;
        // A load still in flight logs the link-up when it answers.
        if !self
            .pending
            .values()
            .any(|pending| matches!(pending.kind, PendingKind::Load))
        {
            self.audio_up(self.engine.epoch);
        }
        self.log(
            Level::Warn,
            "core.forwardFailed",
            json!({"method":ENGINE_LOAD_PROJECT,"error":error}),
            Some(&error.code),
        );
        self.engine_status(EngineStatus {
            state: EngineState::Running,
            epoch: self.engine.epoch,
            error: Some(error),
        });
    }
    fn take_pending(&mut self, id: &Id) -> Option<Pending> {
        let pending = self.pending.remove(id)?;
        if matches!(pending.kind, PendingKind::Forward { .. }) {
            self.forwarded -= 1;
        }
        Some(pending)
    }
    fn pending_error(&mut self, pending: Pending, error: ErrorObject) {
        self.log(
            Level::Warn,
            "core.forwardFailed",
            json!({"error":error}),
            Some(&error.code),
        );
        match pending.kind {
            PendingKind::Forward { session, id, .. } => self.error(session, id, error),
            PendingKind::Load => self.load_error(error),
            PendingKind::Export(task) => self.finish_task(&task, TaskState::Failed, Some(error)),
        }
    }
    fn audio_message(&mut self, message: Envelope) {
        match message {
            Envelope::Response { id, result } => {
                let Some(pending) = self.take_pending(&id) else {
                    return;
                };
                match pending.kind {
                    PendingKind::Forward {
                        session,
                        id,
                        kind: ForwardKind::Transport,
                    } => self.reply::<TransportCommandMethod>(session, id, &decode(result)),
                    PendingKind::Forward {
                        session,
                        id,
                        kind: ForwardKind::Cancel,
                    } => self.reply::<TaskCancelMethod>(session, id, &decode(result)),
                    PendingKind::Load => {
                        let epoch: Epoch = decode(result);
                        self.audio_up(Some(epoch.epoch));
                        self.engine_status(EngineStatus {
                            state: EngineState::Running,
                            epoch: Some(epoch.epoch),
                            error: None,
                        });
                    }
                    PendingKind::Export(task) => {
                        let answer: TaskCancelResult = decode(result);
                        if !answer.accepted {
                            self.finish_task(&task, TaskState::Failed, Some(export_failed()));
                        }
                    }
                }
            }
            Envelope::Error {
                id: Some(id),
                error,
            } => {
                if let Some(pending) = self.take_pending(&id) {
                    match pending.kind {
                        PendingKind::Forward { session, id, .. } => {
                            self.rpc_error(session, id, error)
                        }
                        _ => self.pending_error(pending, error.data),
                    }
                }
            }
            Envelope::Notification { method, params } => {
                match method.as_str() {
                    TRANSPORT_STATE_CHANGED => {
                        let changed: TransportChanged = decode(params);
                        self.last_transport = Some(changed.clone());
                        self.fanout::<TransportStateChangedMethod>(&changed);
                    }
                    EXPORT_PROGRESS => {
                        let progress: ExportProgress = decode(params);
                        match self.jobs.progress(&progress.task_id,progress.rendered_frames,Some(progress.total_frames),self.now_ms()) {
                        Ok(Some(update))=>self.fanout::<TaskUpdatedMethod>(&update),Ok(None)=>{},
                        Err(error)=>self.log(Level::Warn,"core.forwardFailed",json!({"taskId":progress.task_id,"tableError":format!("{error:?}")}),None),
                    }
                    }
                    EXPORT_FINISHED => {
                        let finished: ExportFinished = decode(params);
                        let state = match finished.outcome {
                            Outcome::Completed => TaskState::Completed,
                            Outcome::Failed => TaskState::Failed,
                            Outcome::Cancelled => TaskState::Cancelled,
                            Outcome::Lost => TaskState::Lost,
                        };
                        let error = finished
                            .error
                            .or_else(|| (state == TaskState::Failed).then(export_failed));
                        // A terminal notification also completes an export.run still waiting for its answer.
                        let ids:Vec<_>=self.pending.iter().filter(|(_,p)|matches!(&p.kind,PendingKind::Export(task) if task==&finished.task_id)).map(|(id,_)|id.clone()).collect();
                        for id in ids {
                            self.take_pending(&id);
                        }
                        self.finish_task(&finished.task_id, state, error);
                    }
                    _ => {}
                }
            }
            Envelope::Request { id, method, .. } => {
                if let Some(audio) = &self.audio
                    && let Envelope::Error { error, .. } =
                        envelope::unknown_request(id.clone(), &method, "core")
                {
                    let _ = audio.sender().send_error(id, error, SendWait::NoWait);
                }
            }
            _ => {}
        }
    }
    fn audio_lost(&mut self, reason: String) {
        self.last_transport = None;
        // A link that ends before its first load answer still logs its link-up, without an epoch.
        if self.audio_up_epoch.is_none() {
            self.audio_up(None);
        }
        self.audio = None;
        // Why audio stays off, if core let the link go for that, and otherwise that it is gone.
        let error = self.unavailable();
        self.log(
            Level::Warn,
            "core.audioDown",
            json!({"reason":reason}),
            Some(&error.code),
        );
        self.engine_status(EngineStatus {
            state: EngineState::Down,
            epoch: None,
            error: Some(error),
        });
        // What was sent may have been carried out, so these keep that error.
        let pending = std::mem::take(&mut self.pending);
        self.forwarded = 0;
        for (_, pending) in pending {
            // A lost link stays down; a pending load must not advertise running.
            if !matches!(pending.kind, PendingKind::Load) {
                self.pending_error(pending, gone());
            }
        }
        let running: Vec<_> = self
            .jobs
            .list()
            .tasks
            .into_iter()
            .filter(|t| t.state == TaskState::Running && t.kind == TaskKind::Export)
            .map(|t| t.task_id)
            .collect();
        for task in running {
            self.finish_task(&task, TaskState::Failed, Some(gone()));
        }
    }
    fn tick(&mut self) {
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, p)| p.at.elapsed() >= Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            if let Some(pending) = self.take_pending(&id) {
                self.pending_error(pending, timeout(AUDIO_REQUEST_TIMEOUT_MS));
            }
        }
        let now = Instant::now();
        match self.document.due(now) {
            Some(Job::Settled) => self.record(Some(Job::Settled)),
            Some(open) => self.open_again(open),
            None => {}
        }
        let (late, detail) = match &mut self.document {
            State::Opening(opening) => (
                opening.early.expired(now),
                "The journal is still being opened.",
            ),
            State::Open(open) => (
                open.expired(now),
                "The export was not begun: the changes before it are still being recorded.",
            ),
            State::Closed(_) => Default::default(),
        };
        for Asker { session, id } in late {
            let error = utai_ipc::timeout("core", WAIT_LIMIT.as_millis() as u64, detail);
            self.error(session, id, error);
        }
        for update in self.jobs.due_updates(self.now_ms()) {
            self.fanout::<TaskUpdatedMethod>(&update);
        }
    }
    /// Begins an export of the recorded document.
    fn start_export(&mut self, export: Export) {
        let Export {
            asker: Asker { session, id },
            request,
            ..
        } = export;
        let Some(document) = self.document().cloned() else {
            return;
        };
        if self.audio.is_none() {
            self.error(session, id, self.unavailable());
            return;
        }
        let path = &request.output_path;
        let checked = if utai_doc::absolute_windows_path(path)
            && std::path::Path::new(path).file_name().is_some()
        {
            // An empty name after a final separator, "." and ".." are refused here as well.
            utai_storage::check_name(path.rsplit(['\\', '/']).next().unwrap_or_default())
        } else {
            Err("outputPath must be an absolute file path.")
        };
        if let Err(detail) = checked {
            self.error(
                session,
                id,
                app_error(ErrorCode::ExportPathInvalid, json!({"path":path}), detail),
            );
            return;
        }
        let range = request.range_frames.unwrap_or(FrameRange {
            start_frame: 0,
            end_frame: document.content_end(),
        });
        if document.sample_rate_hz().is_none()
            || document.content_end() == 0
            || range.start_frame < 0
            || range.start_frame >= range.end_frame
        {
            self.error(
                session,
                id,
                app_error(
                    ErrorCode::ExportRangeEmpty,
                    json!({}),
                    "The export range is empty.",
                ),
            );
            return;
        }
        let task = platform::uuid();
        let temp_path = temporary_path(&request.output_path, &task);
        let total = (range.end_frame - range.start_frame) as u64;
        let update = self
            .jobs
            .create(
                task.clone(),
                TaskKind::Export,
                timestamp(),
                Some(total),
                ProgressUnit::Frames,
                self.now_ms(),
            )
            .expect("fresh task id");
        self.log(
            Level::Info,
            "task.started",
            json!({"taskId":task,"kind":"export","state":"running"}),
            None,
        );
        self.reply::<ExportStartMethod>(
            session,
            id,
            &TaskId {
                task_id: task.clone(),
            },
        );
        self.fanout::<TaskUpdatedMethod>(&update);
        let run = ExportRun {
            task_id: task.clone(),
            revision: document.revision(),
            output_path: request.output_path,
            temp_path,
            format: request.format,
            bit_depth: request.bit_depth,
            sample_format: request.sample_format,
            range_frames: range,
            include_metronome: request.include_metronome,
        };
        // Without an edit nothing else loads the project again, so every export after a failed load would fail.
        if self.audio_revision != Some(run.revision)
            && let Some(error) = self.refresh()
        {
            self.finish_task(&task, TaskState::Failed, Some(error));
            return;
        }
        if let Err(error) =
            self.send_audio::<ExportRunMethod>(&run, PendingKind::Export(task.clone()))
        {
            self.finish_task(&task, TaskState::Failed, Some(error));
        }
    }
    fn finish_task(&mut self, task: &str, state: TaskState, error: Option<ErrorObject>) {
        match self.jobs.finish(task, state, timestamp(), error) {
            Ok(update) => {
                self.log(
                    Level::Info,
                    "task.ended",
                    json!({"taskId":task,"kind":update.task.kind,"state":update.task.state}),
                    update.task.error.as_ref().map(|e| e.code.as_str()),
                );
                self.fanout::<TaskUpdatedMethod>(&update);
            }
            Err(error) => self.log(
                Level::Warn,
                "core.forwardFailed",
                json!({"taskId":task,"tableError":format!("{error:?}")}),
                None,
            ),
        }
    }
    /// From now on core takes no change and no export. The changes that it has taken get their answers before it ends, as
    /// long as the journal does not need more than half of the time.
    fn begin_ending(&mut self, shutdown: Shutdown) {
        if self.ending.is_some() {
            return;
        }
        let time = Duration::from_millis(u64::from(shutdown.deadline_ms));
        let now = Instant::now();
        self.ending = Some(Ending {
            deadline: now + time,
            until: now + time / 2,
            journal: LastJob::NotSent,
        });
        self.log(
            Level::Info,
            "core.shutdown",
            json!({"reason":shutdown.reason,"deadlineMs":shutdown.deadline_ms}),
            None,
        );
        self.accept_control.stop.store(true, Ordering::Release);
        self.listener_closer.close();
        if let State::Opening(opening) = &mut self.document {
            // The early requests get this error too. But a new document that is on its way comes, so who waits for that
            // must not hear that it does not.
            let new = opening.new;
            let refused = opening.early.take(|request| !(new && request.is_again()));
            for Asker { session, id } in refused {
                self.error(session, id, ending());
            }
        }
    }
    /// Whether the guardian asked core to end and nothing waits any more. The links are closed then.
    fn can_end(&mut self) -> bool {
        let Some(Ending {
            deadline,
            until,
            journal,
        }) = self.ending
        else {
            return false;
        };
        let (last, waits) = match &self.document {
            State::Open(open) => (!open.waits(), journal != LastJob::Done),
            State::Opening(opening) => (false, opening.new),
            State::Closed(_) => (false, false),
        };
        if last && journal == LastJob::NotSent {
            self.record(Some(Job::End));
            self.last_job(LastJob::Sent);
        }
        if waits {
            if Instant::now() < until {
                return false;
            }
            self.log(Level::Warn, "core.journalNotDone", json!({}), None);
        }
        self.shutdown(deadline);
        true
    }
    fn last_job(&mut self, state: LastJob) {
        if let Some(ending) = &mut self.ending {
            ending.journal = state;
        }
    }
    fn journal_ended(&mut self, ended: Result<(), journal::Fault>) {
        self.last_job(LastJob::Done);
        if let Err(fault) = ended {
            // No change was refused now, so the words for one would be wrong.
            let error = ErrorObject {
                english_detail: "The journal could not be put in order.".into(),
                ..document::error(&fault, true)
            };
            let fields = json!({"error":error});
            self.log(
                Level::Warn,
                "core.journalNotDone",
                fields,
                Some(&error.code),
            );
        }
    }
    fn shutdown(&mut self, deadline: Instant) {
        if let Some(audio) = self.audio.take() {
            let sender = audio.sender();
            for task in self
                .jobs
                .list()
                .tasks
                .into_iter()
                .filter(|t| t.state == TaskState::Running && t.kind == TaskKind::Export)
            {
                if let Ok(id) = sender.allocate_request_id() {
                    let _ = sender.send_request::<TaskCancelMethod>(
                        id,
                        &TaskCancel {
                            task_id: task.task_id,
                        },
                        SendWait::NoWait,
                    );
                }
            }
            audio.close(
                SHUTDOWN_AUDIO_DRAIN.min(deadline.saturating_duration_since(Instant::now()) / 3),
            );
        }
        self.audio_control.stop.store(true, Ordering::Release);
        if let Some(connection) = self.audio_control.current.lock().unwrap().as_ref() {
            connection.close(Duration::ZERO);
        }
        let drain = SHUTDOWN_SESSION_DRAIN
            .min(deadline.saturating_duration_since(Instant::now()) / 2)
            .max(SHUTDOWN_DRAIN_MIN);
        let session_deadline = Instant::now() + drain;
        let connections = self.accept_control.registry.sessions();
        thread::scope(|scope| {
            for connection in connections {
                let closing = connection.clone();
                if thread::Builder::new()
                    .name("core close".into())
                    .spawn_scoped(scope, move || {
                        closing.close(session_deadline.saturating_duration_since(Instant::now()));
                    })
                    .is_err()
                {
                    connection.close(session_deadline.saturating_duration_since(Instant::now()));
                }
            }
        });
        let _ = self
            .guardian
            .sender()
            .send_notification::<SessionDoneMethod>(&Empty {}, SendWait::NoWait);
        self.guardian.close(
            SHUTDOWN_GUARDIAN_DRAIN
                .min(deadline.saturating_duration_since(Instant::now()))
                .max(SHUTDOWN_DRAIN_MIN),
        );
    }
}
fn decode<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("connection-validated message")
}
fn temporary_path(output: &str, task: &str) -> String {
    format!("{output}.{}.utai-partial", &task[..8])
}
fn range_error(document: &Document, range: &DocRange) -> Option<ErrorObject> {
    let invalid = |why| Some(utai_doc::invalid_command(DOC_GET_RANGE, why));
    if range.tick_start > range.tick_end {
        return invalid("tickStart exceeds tickEnd");
    }
    if !utai_doc::valid_uuid(&range.track_id) {
        return invalid("trackId must be a lowercase UUID");
    }
    let mut tracks = document.tracks().iter();
    if tracks.any(|track| track.track_id == range.track_id) {
        return None;
    }
    Some(app_error(
        ErrorCode::DocTargetNotFound,
        json!({"target":range.track_id}),
        "The document track does not exist.",
    ))
}

#[cfg(test)]
mod tests;
