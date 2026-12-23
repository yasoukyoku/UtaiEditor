// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    config::Config,
    crash,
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
fn export_failed() -> ErrorObject {
    app_error(ErrorCode::ExportFailed, json!({}), "The export failed.")
}
fn timestamp() -> String {
    utai_log::timestamp().unwrap_or_else(|_| panic!("timestamp capture failed"))
}

struct Core {
    #[cfg(feature = "diag")]
    config: Config,
    log: Arc<Logger>,
    guardian: Arc<Connection>,
    audio: Option<Arc<Connection>>,
    sessions: BTreeMap<u64, Session>,
    count: Arc<AtomicUsize>,
    document: Document,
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
        Ok(logs)
    })();
    let logs = match threads {
        Ok(logs) => logs,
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
        #[cfg(feature = "diag")]
        config,
        log,
        guardian,
        audio: None,
        sessions: BTreeMap::new(),
        count,
        document: Document::default(),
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
                if core.document.sample_rate_hz().is_some() {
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
        "core.docCommitted" => "The command changed the in-memory document.",
        "task.started" => "The export task started.",
        "task.ended" => "The export task reached a terminal state.",
        "settings.changed" => "A setting was written.",
        "settings.setAside" => "The settings file was bad and is kept under another name.",
        "settings.refused" => "A request for the settings was refused.",
        "storage.held" => "Another program held a file.",
        "journal.damaged" => "The journal is damaged or lacks something that was recorded.",
        "journal.notStartedAnew" => "Starting the journal anew failed. Nothing is lost.",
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
                    self.shutdown(shutdown);
                    return Some(0);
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
            DOC_GET_SNAPSHOT => {
                self.reply::<DocGetSnapshotMethod>(session, id, &self.document.snapshot())
            }
            DOC_GET_RANGE => {
                let range: DocRange = decode(params);
                let error = if range.tick_start > range.tick_end {
                    Some(utai_doc::invalid_command(
                        DOC_GET_RANGE,
                        "tickStart exceeds tickEnd",
                    ))
                } else if !utai_doc::valid_uuid(&range.track_id) {
                    Some(utai_doc::invalid_command(
                        DOC_GET_RANGE,
                        "trackId must be a lowercase UUID",
                    ))
                } else if !self
                    .document
                    .tracks()
                    .iter()
                    .any(|t| t.track_id == range.track_id)
                {
                    Some(app_error(
                        ErrorCode::DocTargetNotFound,
                        json!({"target":range.track_id}),
                        "The document track does not exist.",
                    ))
                } else {
                    None
                };
                if let Some(error) = error {
                    self.error(session, id, error);
                } else {
                    self.reply::<DocGetRangeMethod>(
                        session,
                        id,
                        &DocRangeResult {
                            items: vec![],
                            next_cursor: None,
                        },
                    );
                }
            }
            DOC_APPLY => {
                let request: DocApply = decode(params);
                match self.document.apply(&request.command, &mut platform::uuid) {
                    Ok(resolved) => {
                        let revision = self.document.revision();
                        self.log(Level::Debug,"core.docCommitted",json!({"revision":revision,"op":resolved.op,"clientSeq":request.client_seq}),None);
                        self.reply::<DocApplyMethod>(
                            session,
                            id,
                            &DocApplied {
                                revision,
                                committed: true,
                            },
                        );
                        self.fanout::<DocChangedMethod>(&DocChanged {
                            revision,
                            changes: Some(vec![resolved]),
                            refetch: None,
                        });
                        self.refresh();
                    }
                    Err(error) => self.error(session, id, error),
                }
            }
            #[cfg(feature = "diag")]
            DOC_NEW_TEST_PROJECT if self.config.diag => {
                let request: TestProject = decode(params);
                match self.document.new_test_project(&request) {
                    Ok(()) => {
                        let revision = self.document.revision();
                        self.reply::<DocNewTestProjectMethod>(session, id, &Revision { revision });
                        self.fanout::<DocChangedMethod>(&DocChanged {
                            revision,
                            changes: None,
                            refetch: Some(true),
                        });
                        self.refresh();
                    }
                    Err(error) => self.error(session, id, error),
                }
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
            EXPORT_START => self.start_export(session, id, decode(params)),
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
                ReadError::Request(detail) => {
                    let role = self
                        .sessions
                        .get(&session)
                        .map(|peer| peer.role.clone())
                        .unwrap_or_default();
                    let error = utai_ipc::malformed(&role, detail);
                    self.rpc_error(session, id, RpcError::protocol(INVALID_PARAMS, error));
                }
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
    /// Sends the project to audio, if there are both. Returns why it could not be sent.
    fn refresh(&mut self) -> Option<ErrorObject> {
        self.audio.as_ref()?;
        let project = self.document.load_project()?;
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
        for update in self.jobs.due_updates(self.now_ms()) {
            self.fanout::<TaskUpdatedMethod>(&update);
        }
    }
    fn start_export(&mut self, session: u64, id: Id, request: ExportStart) {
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
            end_frame: self.document.content_end(),
        });
        if self.document.sample_rate_hz().is_none()
            || self.document.content_end() == 0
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
            revision: self.document.revision(),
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
    fn shutdown(&mut self, shutdown: Shutdown) {
        let deadline = Instant::now() + Duration::from_millis(u64::from(shutdown.deadline_ms));
        self.log(
            Level::Info,
            "core.shutdown",
            json!({"reason":shutdown.reason,"deadlineMs":shutdown.deadline_ms}),
            None,
        );
        self.accept_control.stop.store(true, Ordering::Release);
        self.listener_closer.close();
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
        let drain =
            SHUTDOWN_SESSION_DRAIN.min(deadline.saturating_duration_since(Instant::now()) / 2);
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
        self.guardian
            .close(SHUTDOWN_GUARDIAN_DRAIN.min(deadline.saturating_duration_since(Instant::now())));
    }
}
fn decode<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("connection-validated message")
}
fn temporary_path(output: &str, task: &str) -> String {
    format!("{output}.{}.utai-partial", &task[..8])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporary_export_name_is_a_sibling_with_a_short_task_id() {
        assert_eq!(
            temporary_path("folder/file.wav", "12345678-0000-4000-8000-000000000000"),
            "folder/file.wav.12345678.utai-partial"
        );
    }
    #[test]
    fn random_ids_have_the_uuid_version_and_variant() {
        let a = platform::uuid();
        let b = platform::uuid();
        assert!(utai_doc::valid_uuid(&a));
        assert_ne!(a, b);
        assert_eq!(&a[14..15], "4");
        assert!("89ab".contains(&a[19..20]));
    }
}
