// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    config::Config,
    crash,
    document::{
        self, Asker, Change, Closed, Early, Export, Open, Opening, Request, State, WAIT_LIMIT,
    },
    exports::{self, Act, By, Event as Happened},
    journal::{self, Job},
    line::{Line, Waiting},
    links::{self, Control},
    logs, platform,
    records::{self, Record, Records, Remains, Stage},
    settings::Settings,
    takeover::{self, LoadEnds, Ours, Resume, Step},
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
use utai_crash::{StartReport, shutdown::ShutdownLevel};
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
    /// A link to audio is ready, and this is the process at its other end.
    Audio(Arc<Connection>, Option<u32>),
    Event(Source, Box<ConnectionEvent>),
    Failure(Box<ErrorObject>),
    /// The answer of the log thread to a request of a session.
    Log(u64, Id, Box<logs::Answer>),
    /// What the journal thread says to the job before.
    Journal(Box<journal::Answer>),
    /// What the thread of the records has read or done.
    Record(Box<records::Answer>),
    /// What the log of the process that worked on the export with this task id has last.
    LastEvents(String, Vec<String>),
    /// What a look at the partial file of the export with this task id has found.
    Looked(String, Remains),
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
enum PendingKind {
    /// A page's request for transport.
    Forward(Asker),
    /// A `stop` or a `pause` whose page has its answer already.
    Kept(TransportCommand),
    /// What audio has and does.
    Describe,
    /// That a new audio process goes to the place where the sound ended.
    Resume,
    /// That audio lets go of a project that is not of the recorded document.
    Clear,
    /// The project of the document with this number.
    Load(u64),
    /// `export.run` and `task.cancel` of the export with this task id.
    Export(String),
    Cancel(String),
}
struct Pending {
    kind: PendingKind,
    at: Instant,
    /// Whether the windows have heard that it takes too long. Only a load is still waited for after that.
    late: bool,
}
/// An export that has not ended.
struct Exporting {
    run: ExportRun,
    state: exports::State,
    /// When the state began.
    since: Instant,
    /// Who asked for the export, until audio has taken or refused it.
    starter: Option<Asker>,
    /// What is exported, until audio is asked for it.
    document: Option<Arc<Document>>,
    /// Who waits for the answer to a cancel.
    cancels: Vec<Asker>,
    /// How the audio process ended that worked on it, if the export ends for that.
    ended: Option<Box<ProcEnded>>,
}
impl Exporting {
    fn new(run: ExportRun, state: exports::State) -> Self {
        Self {
            run,
            state,
            since: Instant::now(),
            starter: None,
            document: None,
            cancels: vec![],
            ended: None,
        }
    }
}
/// The guardian asked core to end.
#[derive(Clone, Copy)]
struct Ending {
    deadline: Instant,
    /// How long core may still wait for the journal thread.
    until: Instant,
    journal: LastJob,
    /// Whether audio has its `stop`.
    stopped: bool,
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
pub(crate) fn gone() -> ErrorObject {
    utai_ipc::peer_gone(
        "audio",
        "Audio is unavailable; it may have carried out a sent request.",
    )
}
pub(crate) fn timeout(milliseconds: u64) -> ErrorObject {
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
fn down(error: ErrorObject) -> EngineStatus {
    EngineStatus {
        state: EngineState::Down,
        epoch: None,
        error: Some(error),
    }
}
fn restarting() -> EngineStatus {
    let detail = "The audio process ended or its link broke, and it has not come back yet.";
    EngineStatus {
        state: EngineState::Restarting,
        epoch: None,
        error: Some(app_error(ErrorCode::AudioRestarting, json!({}), detail)),
    }
}
/// What a change, an export or a start of audio gets that core does not begin any more.
fn ending() -> ErrorObject {
    utai_ipc::timeout("core", 0, "The request was not taken: core is ending.")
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
    /// The process that has the link to audio, or had the last one.
    audio_pid: Option<u32>,
    /// Whether the guardian has said that this process ended.
    audio_ended: bool,
    /// How it ended, if the guardian has named it. With `audio_ended` alone audio stays off, and nobody knows whether it
    /// was this process.
    audio_end: Option<Box<ProcEnded>>,
    /// Whether audio has told over this link what it has and does. Before that core asks nothing else of it, and nothing
    /// more once audio is gone.
    described: bool,
    /// The epoch that audio named with that. Each audio process has another one.
    audio_epoch: Option<u32>,
    /// When audio went, or when the guardian started it last, as the time since the start of core.
    away_since: Duration,
    /// The newest project that audio can have: the number of its document, and its revision. Without a number it can be of
    /// any document. The revision is 0 if audio told of no project, and nothing if there is none that could be in it.
    audio_document: Option<u64>,
    audio_revision: Option<u64>,
    /// The number of the transport command before which audio had nothing and stood at the beginning. With a later one it
    /// can play or have a place, also without a project, and would go on like that with the one of another document.
    cleared_at: u64,
    /// Whether audio surely has a project of the recorded document, so that Play is heard.
    audio_plays: bool,
    load_ends: LoadEnds,
    sessions: BTreeMap<u64, Session>,
    count: Arc<AtomicUsize>,
    document: State,
    /// The number of the document. It is 0 for the one that the journal had, as a core before this one saw it, and rises
    /// with each other one that takes the place of the recorded one.
    document_number: u64,
    journal: mpsc::Sender<Job>,
    ending: Option<Ending>,
    settings: Settings,
    jobs: TaskTable,
    /// The exports that have not ended, by their task ids.
    exports: BTreeMap<String, Exporting>,
    records: Records,
    /// What an export may take on top of its limits.
    export_grace: Duration,
    line: Line,
    pending: BTreeMap<Id, Pending>,
    forwarded: usize,
    /// The requests for the log thread.
    logs: mpsc::SyncSender<logs::Job>,
    /// The sessions whose log request is open.
    log_requests: BTreeSet<u64>,
    transport_seq: u64,
    engine: EngineStatus,
    /// Why audio stays off until the guardian starts it again, as it said in an end.
    audio_off: Option<ErrorObject>,
    /// The name of audio in the launch plan, once one of its processes has ended.
    audio_instance: String,
    /// Who waits for what the guardian answers to such a start, by the ids of the requests, and since when.
    start_askers: BTreeMap<Id, (Asker, Duration)>,
    /// What audio told of the transport last, or what a `stop` or a `pause` has made of that since audio is gone.
    last_transport: Option<TransportChanged>,
    /// Where the sound was when audio told of it last: the frame of its last state, or the position that came after it.
    last_frame: i64,
    /// The highest count of the Stops of the report window that audio or the guardian has told of. It outlives the link, and
    /// is missing until the first one.
    stops: Option<u32>,
    started: Instant,
    accept_control: Arc<Control>,
    audio_control: Arc<Control>,
    listener_closer: PipeCloser,
}

/// Runs on the process's main thread, which is the single apply point. `capture` is what the start of crash capture did.
/// Both it and `shutdown` are only for the log.
pub fn run(config: Config, capture: &StartReport, shutdown: ShutdownLevel) -> i32 {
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
    let level = shutdown.os_error.map_or(Level::Info, |_| Level::Warn);
    write_log(&log, level, "shutdown.level", shutdown.fields(), None);
    let store = journal::Files::new(config.data_root.clone());
    let files = records::Files::new(
        config.data_root.clone(),
        config.log_dir.clone(),
        config.run.as_str(),
        log.clone(),
    );
    serve(config, log, store, files, Line::default(), Duration::ZERO)
}

/// All of core behind its log. A test calls it with disks of its own, and with more time for the requests in the line and for
/// the exports, because its machine can be busy.
fn serve(
    config: Config,
    log: Arc<Logger>,
    store: impl journal::Store,
    files: impl records::Disk,
    line: Line,
    export_grace: Duration,
) -> i32 {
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
        let records = Records::start(files, send.clone())?;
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
        Ok((logs, journal, records))
    })();
    let (logs, journal, records) = match threads {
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
        audio_pid: None,
        audio_ended: false,
        audio_end: None,
        described: false,
        audio_epoch: None,
        away_since: Duration::ZERO,
        audio_document: Some(0),
        audio_revision: None,
        cleared_at: 0,
        audio_plays: false,
        load_ends: LoadEnds::default(),
        sessions: BTreeMap::new(),
        count,
        document: State::Opening(Default::default()),
        document_number: 0,
        journal,
        ending: None,
        settings,
        jobs: TaskTable::default(),
        exports: BTreeMap::new(),
        records,
        export_grace,
        line,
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
        audio_instance: String::new(),
        start_askers: BTreeMap::new(),
        last_transport: None,
        last_frame: 0,
        stops: None,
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
            Ok(Input::Audio(connection, _)) if core.audio_off.is_some() => {
                connection.close(Duration::ZERO);
            }
            Ok(Input::Audio(connection, pid)) => core.audio_linked(connection, pid),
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
            Ok(Input::Record(answer)) => core.record_answer(*answer),
            Ok(Input::LastEvents(task, events)) => core.last_events(&task, events),
            Ok(Input::Looked(task, remains)) => core.looked(&task, remains),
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
        "core.transportRestored" => "A new audio process gets the place of the one before it.",
        "transport.stopAll" => {
            "The user stopped the playback in the report window, and no audio process has taken that."
        }
        "core.docOpened" => "Core has the document of the journal.",
        "core.noDocument" => "The journal gives no document.",
        "core.docCommitted" => "The command is recorded in the journal.",
        "core.docRefused" => "Changes were not made, because they could not be recorded.",
        "core.recover" => "The user chose what to do without a document.",
        "core.docNotBegun" => "What the user chose was not done. The old journal is as it was.",
        "core.journalNotDone" => {
            "Core ends before the journal is in order. It can have a refused change or lack a recorded one."
        }
        "core.exportFile" => {
            "A record or the partial file of an export, or the log of its audio process, could not be read, written or removed."
        }
        "core.exportDropped" => {
            "The session that asked for an export ended while the export waited for audio, so it was not started."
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
        "shutdown.level" => "When Windows ends core at a sign-out.",
        _ => "Core received a process lifecycle notification.",
    };
    let fields = fields.as_object().expect("log fields").clone();
    log.log_or_report(level, event, message, fields, code);
}
impl Core {
    fn log(&self, level: Level, event: &str, fields: Value, code: Option<&str>) {
        write_log(&self.log, level, event, fields, code);
    }
    fn now(&self) -> Duration {
        self.started.elapsed()
    }
    fn now_ms(&self) -> u64 {
        self.now().as_millis() as u64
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
    /// Once core is asked to end the windows hear nothing more of audio: it ends too, and that is no failure.
    fn engine_status(&mut self, status: EngineStatus) {
        if self.engine != status && self.ending.is_none() {
            self.engine = status.clone();
            self.fanout::<EngineStatusMethod>(&status);
        }
    }
    /// What a request for audio gets while there is no audio link: why audio stays off, once the guardian has said so, and
    /// otherwise that it is gone for now.
    fn unavailable(&self) -> ErrorObject {
        self.audio_off.clone().unwrap_or_else(gone)
    }
    /// The user wants the sound back, which stays off as `engine.status` says. If something else happens to audio, or it
    /// runs, there is nothing to do.
    fn start_again(&mut self, asker: Asker) {
        let Asker { session, id } = asker.clone();
        if self.ending.is_some() {
            return self.error(session, id, ending());
        }
        if self.audio_off.is_some() {
            if let Err(error) = self.ask_guardian(asker) {
                self.forward_failed(PROC_START_AGAIN, &error);
                self.error(session, id, error);
            }
            return;
        }
        if self.load_ends.too_often().is_some() {
            self.load_ends.try_once_more();
            if self.described {
                // As with a new audio process, a Play waits until this one has the project.
                self.engine_status(restarting());
                self.refresh(None);
            }
        }
        self.reply::<EngineStartAgainMethod>(session, id, &Empty {});
    }
    /// Only the guardian starts processes, and it knows whether the last one has ended.
    fn ask_guardian(&mut self, asker: Asker) -> Result<(), ErrorObject> {
        let sender = self.guardian.sender();
        let request = sender.allocate_request_id()?;
        let instance = self.audio_instance.clone();
        let params = ProcStartAgain { instance };
        let sent =
            sender.send_request::<ProcStartAgainMethod>(request.clone(), &params, SendWait::NoWait);
        sent.map_err(|error| match error {
            SendError::Error(error) => error,
            SendError::NoRoom | SendError::Closed => {
                let detail = "The request was not sent to the guardian.";
                utai_ipc::timeout("guardian", 0, detail)
            }
        })?;
        self.start_askers.insert(request, (asker, self.now()));
        Ok(())
    }
    /// The guardian starts audio once more, or says why it does not. What becomes of the start comes behind this.
    fn start_answered(&mut self, request: &Id, refused: Option<RpcError>) {
        let Some((Asker { session, id }, _)) = self.start_askers.remove(request) else {
            return;
        };
        if let Some(error) = refused {
            return self.rpc_error(session, id, error);
        }
        self.audio_comes();
        self.reply::<EngineStartAgainMethod>(session, id, &Empty {});
    }
    /// The guardian starts audio, so it does not stay off any more.
    fn audio_comes(&mut self) {
        self.away_since = self.now();
        if self.audio_off.take().is_some() {
            self.audio_control.rests.store(false, Ordering::Release);
            self.engine_status(restarting());
        }
    }
    /// The guardian tells what became of another process: `proc.started`, `proc.ended` or `proc.restarting`. The connection
    /// has checked the fields. An end with an error is one after which the process stays off until the user asks for it, or, if
    /// the guardian could not end it, until it has gone.
    fn heard(&mut self, message: &Envelope) {
        let Envelope::Notification { method, params } = message else {
            return;
        };
        // Only an end can say that the process stays off.
        let ended = (method == PROC_ENDED)
            .then(|| envelope::typed_params::<ProcEndedMethod>(message, "guardian").ok())
            .flatten();
        let error = ended.as_ref().and_then(|ended| ended.error.clone());
        match &error {
            Some(error) => self.log(Level::Warn, method, params.clone(), Some(&error.code)),
            None => self.log(Level::Info, method, params.clone(), None),
        }
        if params["role"] != Role::AUDIO {
            return;
        }
        if method == PROC_STARTED || method == PROC_RESTARTING {
            // Core can hear this without having asked: its request came too late for it, or was one of the core before, or a
            // process that the guardian could not end has gone.
            self.audio_comes();
        }
        let Some(ended) = ended else {
            return;
        };
        // Nobody starts audio again by itself after a clean exit either, and the guardian has no error for that.
        let is_clean = ended.end_class == Some(EndClass::CleanExit);
        let off = error.or_else(|| {
            let detail = "Audio ended cleanly, and it is not started again by itself.";
            let params = json!({"component": Role::AUDIO});
            is_clean.then(|| app_error(ErrorCode::ProcStaysOff, params, detail))
        });
        self.audio_instance.clone_from(&ended.instance);
        if ended.pid.is_some() && ended.pid == self.audio_pid {
            self.audio_ended = true;
            self.audio_end = Some(Box::new(ended));
        }
        if off.is_some() {
            self.audio_ended = true;
            self.audio_off = off;
        }
        match &self.audio {
            // A process that the guardian gave up because it did not end may still hold its link, which would keep
            // requests until they time out.
            Some(_) if self.audio_off.is_some() => self.link_again(),
            // What the process sent before its end may still be on its way. The end of the link comes behind it.
            Some(_) if self.audio_ended => self.audio_away(),
            Some(_) => {}
            None => self.audio_gone(),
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
                        if let Some(transport) = self.shown_transport() {
                            self.notice::<TransportStateChangedMethod>(id, &transport);
                        }
                        // The end of the first opening is told to every window, but that of a later one only if it is
                        // news.
                        if !matches!(&self.document, State::Opening(opening) if opening.before.is_none())
                        {
                            self.notice::<DocChangedMethod>(id, &self.fetch_again());
                        }
                    }
                }
            }
            (Source::Session(id), ConnectionEvent::Ended(_)) => {
                for Export { at, request, .. } in self.line.leave(id) {
                    // It has no task yet, so its file names it. Nobody else could tell the user what became of it.
                    let fields = json!({"kind":"export","path":request.output_path,
                        "waited_ms":at.elapsed().as_millis() as u64});
                    self.log(
                        Level::Warn,
                        "core.exportDropped",
                        fields,
                        Some(IPC_PEER_GONE),
                    );
                }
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
            // Unless core refused that link, because audio stays off.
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
                // Core asks the guardian for nothing but another start of audio.
                Envelope::Response { id, .. } => self.start_answered(id, None),
                Envelope::Error {
                    id: Some(id),
                    error,
                } => self.start_answered(id, Some(error.clone())),
                Envelope::Request { id, method, params } if method == TRANSPORT_STOP_ALL => {
                    let StopAll { stops } = decode(params.clone());
                    let stopped = self.stop_all(stops);
                    let answer = Stopped { stopped };
                    let guardian = self.guardian.sender();
                    let _ = guardian.send_response::<TransportStopAllMethod>(
                        id.clone(),
                        &answer,
                        SendWait::NoWait,
                    );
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
            ENGINE_START_AGAIN => self.start_again(Asker { session, id }),
            TRANSPORT_COMMAND => {
                let mut command: TransportCommand = decode(params);
                // Now and not when it is sent: a Stop of the report window that comes meanwhile is newer than it.
                command.stops = command.stops.or(self.stops);
                self.transport_request(Asker { session, id }, command)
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
                let TaskCancel { task_id } = decode(params);
                // An export whose audio is gone ends in a moment, or goes on when only the link is gone.
                let export = self.exports.get_mut(&task_id);
                let Some(export) = export.filter(|_| self.described) else {
                    let refused = TaskCancelResult { accepted: false };
                    return self.reply::<TaskCancelMethod>(session, id, &refused);
                };
                if export.cancels.len() >= FORWARD_LIMIT {
                    return self.error(session, id, timeout(0));
                }
                export.cancels.push(Asker { session, id });
                self.export_event(&task_id, Happened::Cancel);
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
                    Ok(Some(export)) => {
                        return self.ask_audio(Waiting::Export(export, document));
                    }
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
        if answer.locked {
            self.records.read_once();
        }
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
        let Opening {
            before,
            tried,
            again,
            early,
            ..
        } = std::mem::take(opening);
        let (state, result) = match opened {
            Ok(document) => {
                if new {
                    self.another_document();
                }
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
                let closed = Closed::new(why, Instant::now(), tried, again);
                (State::Closed(closed), Err(error))
            }
        };
        // Core tries a held file again and again, and that is no news.
        let news = match &state {
            State::Closed(closed) => before.as_ref() != Some(&closed.error),
            _ => true,
        };
        self.document = state;
        self.go_on();
        if news {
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
            self.document = State::Opening(closed.opening(&job));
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
        let mut sets_format = false;
        let replaced = match batch.change {
            Change::Commands(_, commands) => {
                for command in &commands {
                    sets_format |= command.resolved.op == "project.setFormat";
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
        if replaced || sets_format {
            self.rewind();
        }
        self.refresh(None);
        for export in batch.exports {
            if self.ending.is_some() {
                self.error(export.asker.session, export.asker.id, ending());
            } else {
                self.ask_audio(Waiting::Export(export, batch.document.clone()));
            }
        }
    }
    /// The changes that were on their way could not be recorded. They, and all that waited behind them, are not made.
    fn refused(&mut self, refused: journal::Refused, set_aside: Option<DocSetAside>) {
        let State::Open(open) = &mut self.document else {
            return;
        };
        let news = open.hear(set_aside);
        let replaced = refused.instead.is_some();
        let mut askers = open.refused(refused.instead);
        if replaced {
            // The document that these exports want is gone.
            let exports = self.line.take_exports().into_iter();
            askers.extend(exports.filter_map(Waiting::asker));
        }
        let revision = open.document().revision();
        let error = document::error(&refused.fault, true);
        let fields =
            json!({"revision":revision,"replaced":replaced,"requests":askers.len(),"error":error});
        self.log(Level::Warn, "core.docRefused", fields, Some(&error.code));
        for Asker { session, id } in askers {
            self.error(session, id, error.clone());
        }
        if replaced {
            self.end_recording(&error);
        }
        if replaced || news {
            self.refetch();
        }
        if replaced {
            self.another_document();
            self.refresh(None);
        }
    }
    /// The exports that audio was not asked for yet are not begun.
    fn end_recording(&mut self, error: &ErrorObject) {
        for (task, _) in self.exports_since() {
            self.export_event(&task, Happened::Recorded(Err(error.clone())));
        }
    }
    /// What `doc.getSnapshot` answers is another thing than before.
    fn refetch(&mut self) {
        self.fanout::<DocChangedMethod>(&self.fetch_again());
    }
    fn fetch_again(&self) -> DocChanged {
        DocChanged {
            revision: self.document().map_or(0, |document| document.revision()),
            changes: None,
            refetch: Some(true),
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
                if matches!(kind, PendingKind::Forward(_)) {
                    self.forwarded += 1;
                }
                self.pending.insert(
                    id,
                    Pending {
                        kind,
                        at: Instant::now(),
                        late: false,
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
    fn forward_failed(&self, method: &str, error: &ErrorObject) {
        let fields = json!({"method":method,"error":error});
        self.log(Level::Warn, "core.forwardFailed", fields, Some(&error.code));
    }
    /// A link to audio is ready. The process at its other end may have worked for another core, so before anything else it
    /// tells what it has and does.
    fn audio_linked(&mut self, connection: Arc<Connection>, pid: Option<u32>) {
        self.audio = Some(connection);
        self.audio_pid = pid;
        self.audio_ended = false;
        self.audio_end = None;
        self.demand::<EngineDescribeMethod>(&Empty {}, PendingKind::Describe);
    }
    /// Sends what core cannot work with audio without.
    fn demand<M: Method>(&mut self, params: &M::Params, kind: PendingKind) {
        if let Err(error) = self.send_audio::<M>(params, kind) {
            self.forward_failed(M::NAME, &error);
            self.link_again();
        }
    }
    /// Lets the link to audio go. The next one begins with `engine.describe` again.
    fn link_again(&mut self) {
        if let Some(audio) = &self.audio {
            audio.close(Duration::ZERO);
        }
        self.audio_away();
    }
    /// Core has no audio to work with any more. The end of the link and the word of the guardian both say so, in either
    /// order, and the windows hear it with the first.
    fn audio_away(&mut self) {
        if !std::mem::replace(&mut self.described, false) {
            return;
        }
        self.away_since = self.now();
        self.engine_status(match &self.audio_off {
            Some(error) => down(error.clone()),
            None => restarting(),
        });
        self.tell_transport();
    }
    /// Audio has told what it has and does. What it sent before that is in it.
    fn describe(&mut self, audio: EngineDescription) {
        let last = self.shown_transport();
        self.described = true;
        self.log(
            Level::Info,
            "core.audioUp",
            json!({"epoch":audio.epoch}),
            None,
        );
        // The windows never see the number go back when another core takes over.
        self.transport_seq = self.transport_seq.max(audio.transport.seq);
        let lived_on = self.audio_epoch.replace(audio.epoch) == Some(audio.epoch);
        self.load_ends.audio_came(!lived_on);
        // What this core has sent can still be on its way in an audio that lived on.
        let has_sent = lived_on && self.audio_revision.is_some();
        // So can the project of the core before. But without a command audio plays nothing.
        let untouched = audio.loaded_revision == 0 && audio.transport.seq == 0 && !has_sent;
        self.audio_revision = (!untouched).then_some(audio.loaded_revision);
        self.cleared_at = self.transport_seq;
        self.audio_plays =
            audio.loaded_revision != 0 && self.audio_document == Some(self.document_number);
        let is_new = last.as_ref().is_some_and(|last| last.epoch != audio.epoch);
        let resume = last
            .as_ref()
            .and_then(|last| Resume::of(last, &audio.transport));
        let stops = self.hear_stops(audio.transport.stops);
        self.line.know_stops(stops);
        if let Some(Resume { is_paused, frame }) = resume {
            // The windows see this until audio tells that it is there.
            self.last_transport = last;
            let state = if is_paused { "paused" } else { "stopped" };
            let fields = json!({"frame":frame,"state":state});
            self.log(Level::Info, "core.transportRestored", fields, None);
        }
        if !is_new {
            self.runs(self.kept_back());
        }
        if resume.is_none() {
            // This is what audio does now, whatever core has put there meanwhile.
            self.last_transport = None;
            self.transport_changed(audio.transport);
        }
        self.take_exports(audio.exports);
        if is_new {
            // First the place and the project. The windows hear that audio runs when it has them.
            self.refresh(resume);
            self.ask_again();
        } else {
            self.go_on();
        }
    }
    /// What core says of an audio that is there and has the project, or why it does not have it.
    fn runs(&mut self, error: Option<ErrorObject>) {
        self.engine_status(EngineStatus {
            state: EngineState::Running,
            epoch: self.audio_epoch,
            error,
        });
    }
    /// The exports that audio tells of are the ones that run or have ended. It tells nothing of one that it does not know.
    fn take_exports(&mut self, told: Vec<ExportState>) {
        let mut missing: BTreeSet<_> = self.exports.keys().cloned().collect();
        for export in told {
            let task = export.run.task_id.clone();
            if missing.remove(&task) {
                self.export_progress(ExportProgress {
                    rendered_frames: export.rendered_frames,
                    total_frames: exports::frames(&export.run),
                    task_id: task.clone(),
                });
                if let Some(finished) = export.finished {
                    // Only a page can have cancelled it without that core knows it now: before the link ended, or while
                    // another core was there.
                    self.export_event(&task, Happened::Finished(finished, By::Page));
                }
                continue;
            }
            // One that ended while this core was there is known already, or it belongs to a core before.
            let running = export.finished.is_none().then(|| export.run.clone());
            let taken = self.jobs.adopt(exports::task(export), self.now_ms());
            if let (Ok(update), Some(run)) = (taken, running) {
                let export = Exporting::new(run, exports::State::Running);
                self.exports.insert(task, export);
                self.fanout::<TaskUpdatedMethod>(&update);
            }
        }
        for task in missing {
            self.export_event(&task, Happened::Forgotten);
        }
    }
    fn record_answer(&mut self, answer: records::Answer) {
        self.records.answered(&answer);
        match answer {
            records::Answer::Read(records) => {
                for record in records {
                    self.take_record(record);
                }
            }
            records::Answer::Begun(task, written) => {
                self.export_event(&task, Happened::Recorded(written))
            }
            records::Answer::Settled(_) => {}
        }
    }
    /// The export of a core before this one, which did not hear of its end or could not clean up. Audio can have told of it
    /// already.
    fn take_record(&mut self, Record { run, stage, .. }: Record) {
        let task = run.task_id.clone();
        let state = match stage {
            Stage::Cancelled(by) => exports::State::Cancelled(by),
            Stage::Open | Stage::Ended => exports::State::Running,
        };
        if let Some(export) = self.exports.get_mut(&task) {
            // Audio says that it runs, but not that somebody has cancelled it.
            if export.state == exports::State::Running {
                export.state = state;
                export.since = Instant::now();
            }
            return;
        }
        if stage == Stage::Ended {
            return self.look(run, None);
        }
        if let Some(known) = self.jobs.get(&task) {
            // This core has told its end meanwhile, and has done with the record what follows from that.
            if known.ended_at.is_some() {
                return;
            }
            // Its end is news now: the core before had not heard of it, or could not remove the record any more.
            let update = TaskUpdated {
                task: known.clone(),
            };
            self.fanout::<TaskUpdatedMethod>(&update);
            return self.records.remove(&task);
        }
        let export = ExportState {
            run: run.clone(),
            rendered_frames: 0,
            finished: None,
        };
        if let Ok(update) = self.jobs.adopt(exports::task(export), self.now_ms()) {
            let export = Exporting::new(run, state);
            self.exports.insert(task.clone(), export);
            self.fanout::<TaskUpdatedMethod>(&update);
            if self.described || self.audio_ended {
                self.export_event(&task, Happened::Forgotten);
            }
        }
    }
    fn look(&mut self, run: ExportRun, worker: Option<(String, u32)>) {
        let task = run.task_id.clone();
        if let Err(error) = self.records.look(run, worker) {
            let fields = json!({"taskId":task,"error":error});
            self.log(Level::Warn, "core.exportFile", fields, Some(&error.code));
            self.looked(&task, Remains::Unknown);
        }
    }
    fn last_events(&mut self, task: &str, events: Vec<String>) {
        let export = self.exports.get_mut(task);
        if let Some(ended) = export.and_then(|export| export.ended.as_mut()) {
            ended.last_log_lines = events;
        }
    }
    fn looked(&mut self, task: &str, remains: Remains) {
        if self.exports.contains_key(task) {
            self.export_event(task, Happened::Settled(remains));
        } else if remains != Remains::Unknown {
            // Its task has ended before, and now nothing is left of it.
            self.records.remove(task);
        }
    }
    fn export_progress(&mut self, progress: ExportProgress) {
        let ExportProgress {
            task_id: task,
            rendered_frames: done,
            total_frames: total,
        } = progress;
        // Audio can go on with an export whose end core no longer waits for.
        if !self.exports.contains_key(&task) {
            return;
        }
        match self.jobs.progress(&task, done, Some(total), self.now_ms()) {
            Ok(Some(update)) => self.fanout::<TaskUpdatedMethod>(&update),
            Ok(None) => {}
            Err(error) => self.log(
                Level::Warn,
                "core.forwardFailed",
                json!({"taskId":task,"tableError":format!("{error:?}")}),
                None,
            ),
        }
    }
    /// Something happened to an export. One that has ended hears of nothing any more.
    fn export_event(&mut self, task: &str, event: Happened) {
        let quits = self.ending.is_some();
        let Some(export) = self.exports.get_mut(task) else {
            return;
        };
        let (next, acts) = exports::step(export.state, event, &export.run, quits);
        if let Some(next) = next
            && next != export.state
        {
            export.state = next;
            export.since = Instant::now();
        }
        let id = || TaskId {
            task_id: task.into(),
        };
        for act in acts {
            let Some(export) = self.exports.get_mut(task) else {
                return;
            };
            match act {
                Act::Run => self.run_export(task),
                Act::Look => {
                    let ended = export.ended.as_ref();
                    // Audio prints only while it has no log, so most ends come without a line.
                    let silent = ended.filter(|ended| ended.last_log_lines.is_empty());
                    let worker =
                        silent.and_then(|ended| Some((ended.instance.clone(), ended.pid?)));
                    let run = export.run.clone();
                    self.look(run, worker);
                }
                Act::Forget => self.records.remove(task),
                Act::Mark(stage) => self.records.mark(export.run.clone(), stage),
                Act::Answer(answer) => {
                    let starter = export.starter.take();
                    if let Err(error) = &answer {
                        self.forward_failed(EXPORT_RUN, error);
                    }
                    if let Some(Asker { session, id: asked }) = starter {
                        match answer {
                            Ok(()) => self.reply::<ExportStartMethod>(session, asked, &id()),
                            Err(error) => self.error(session, asked, error),
                        }
                    }
                }
                Act::Begin => {
                    let run = export.run.clone();
                    self.begin_task(&run);
                }
                Act::Cancel => {
                    let by_core = next == Some(exports::State::Cancelling(By::Core));
                    let cancel = TaskCancel {
                        task_id: task.into(),
                    };
                    let kind = PendingKind::Cancel(task.into());
                    if let Err(error) = self.send_audio::<TaskCancelMethod>(&cancel, kind) {
                        // Nobody could cancel this export any more. The next link says whether audio has it.
                        if by_core {
                            self.link_again();
                        }
                        self.export_event(task, Happened::Answered(Err(error)));
                    }
                }
                Act::AnswerCancel(answer) => {
                    let askers = std::mem::take(&mut export.cancels);
                    if let Err(error) = &answer {
                        self.forward_failed(TASK_CANCEL, error);
                    }
                    for Asker { session, id } in askers {
                        match answer.clone() {
                            Ok(accepted) => {
                                let answer = TaskCancelResult { accepted };
                                self.reply::<TaskCancelMethod>(session, id, &answer)
                            }
                            Err(error) => self.error(session, id, error),
                        }
                    }
                }
                Act::End(end) => {
                    let ended = export.ended.take();
                    let diagnostic = ended.and_then(|ended| exports::diagnostic(*ended));
                    self.finish_task(task, end, diagnostic);
                }
            }
        }
        if next.is_none() {
            self.exports.remove(task);
            // An answer that still comes says nothing any more.
            self.pending.retain(|_, pending| {
                let (PendingKind::Export(id) | PendingKind::Cancel(id)) = &pending.kind else {
                    return true;
                };
                id != task
            });
        }
    }
    fn transport_changed(&mut self, mut changed: TransportChanged) {
        changed.stops = self.hear_stops(changed.stops);
        let is_newer = |last: &TransportChanged| last.seq > changed.seq;
        if self.last_transport.as_ref().is_some_and(is_newer) {
            // Audio has said it before it could hear what core has put there since: a Stop of the report window, or, with
            // audio gone, a `stop`, a `pause` or another document.
            return;
        }
        self.last_frame = changed.frame;
        self.last_transport = Some(changed);
        self.tell_transport();
    }
    /// What the windows see of the transport.
    fn shown_transport(&self) -> Option<TransportChanged> {
        let last = self.last_transport.as_ref()?;
        Some(if self.described {
            last.clone()
        } else {
            takeover::at_rest(last, self.last_frame)
        })
    }
    /// Another document takes the place of the recorded one. The transport was of the one before, and so is what waits for
    /// audio: a Play of now must not sound another document in a moment.
    fn another_document(&mut self) {
        self.document_number += 1;
        if self.described && self.transport_seq > self.cleared_at {
            self.audio_revision.get_or_insert(0);
        }
        self.load_ends = LoadEnds::default();
        if self.engine.state == EngineState::Running {
            // An error was of the load of the one before.
            self.runs(None);
        }
        let waiting = self.line.take_commands();
        self.take_back(waiting, TransportState::Stopped);
        self.rewind();
    }
    /// The place where the sound ended means nothing any more: the document is another one, or its frames have another
    /// length. Audio that is there has its own place.
    fn rewind(&mut self) {
        if !self.described && self.last_transport.is_some() {
            self.transport_seq += 1;
            self.put(TransportState::Stopped);
        }
    }
    /// Core says where the transport is, and not audio. What audio said before that can still come, so this has the newest
    /// number, which the caller has raised.
    fn put(&mut self, state: TransportState) {
        let Some(last) = &mut self.last_transport else {
            return;
        };
        if state == TransportState::Stopped {
            self.last_frame = 0;
        }
        last.seq = self.transport_seq;
        last.state = state;
        last.frame = self.last_frame;
        last.hold = None;
        last.stops = self.stops.unwrap_or(last.stops);
        self.tell_transport();
    }
    /// Audio or the guardian tells how many Stops of the report window there were. Returns the highest count that core
    /// knows. An audio process that the guardian could not reach knows a lower one.
    fn hear_stops(&mut self, stops: u32) -> u32 {
        let stops = self.stops.map_or(stops, |known| known.max(stops));
        self.stops = Some(stops);
        stops
    }
    /// The user has pressed Stop in the report window, and no audio process has taken it. Returns whether that is news: if
    /// audio has told of this Stop already, the user may have pressed Play since.
    fn stop_all(&mut self, stops: u32) -> bool {
        // A core that ends stops audio itself.
        if self.ending.is_some() || self.stops.is_some_and(|known| known >= stops) {
            return false;
        }
        let mut fields = json!({"stops":stops});
        if let Some(ended) = self.shown_transport() {
            fields["state"] = json!(ended.state);
            fields["frame"] = json!(self.last_frame);
        }
        self.log(Level::Info, TRANSPORT_STOP_ALL, fields, None);
        self.hear_stops(stops);
        let plays = self.line.take_plays();
        self.take_back(plays, TransportState::Stopped);
        let stop = self.next(TransportOp::Stop, None);
        self.put(TransportState::Stopped);
        // The end of the process can still be on its way to core, or only the guardian could not send it anything.
        if self.described {
            self.keep_promise(stop);
        } else if self.audio_off.is_none() {
            self.line.keep(stop);
        }
        true
    }
    fn tell_transport(&mut self) {
        if let Some(transport) = self.shown_transport().filter(|_| self.ending.is_none()) {
            self.fanout::<TransportStateChangedMethod>(&transport);
        }
    }
    /// Audio tells where it plays. No window gets it: core keeps it for the time after the end of audio.
    fn transport_position(&mut self, TransportPosition { epoch, frame }: TransportPosition) {
        let is_of =
            |last: &TransportChanged| last.epoch == epoch && last.state == TransportState::Playing;
        if self.last_transport.as_ref().is_some_and(is_of) {
            self.last_frame = frame;
        }
    }
    /// Audio is described, or the opening of the journal has ended. What waited for that goes on: first the requests for
    /// transport, so that they act on what the user hears, and the exports when audio has the document.
    fn go_on(&mut self) {
        self.give_up_waiting();
        let waiting = self.line.take().into_iter();
        let is_transport = |(_, waiting): &(_, Waiting)| matches!(waiting, Waiting::Transport(..));
        let (transport, exports): (Vec<_>, Vec<_>) = waiting.partition(is_transport);
        for (until, request) in transport {
            self.ask_until(until, request);
        }
        self.refresh(None);
        for (until, request) in exports {
            self.ask_until(until, request);
        }
    }
    /// Audio is new, or has answered to its first project. What waits goes on in its order as far as audio can take it.
    fn ask_again(&mut self) {
        self.give_up_waiting();
        for (until, request) in self.line.take() {
            self.ask_until(until, request);
        }
    }
    /// A page asks for transport. A `stop` and a `pause` take back every Play before them that audio has not got, and never
    /// wait for audio: without one nothing sounds any more, or audio gets them before anything else that came after them.
    fn transport_request(&mut self, asker: Asker, command: TransportCommand) {
        let state = match command.op {
            TransportOp::Stop => TransportState::Stopped,
            TransportOp::Pause => TransportState::Paused,
            _ => return self.ask_audio(Waiting::Transport(Some(asker), command)),
        };
        let plays = self.line.take_plays();
        self.take_back(plays, state.clone());
        if self.described {
            return self.ask_audio(Waiting::Transport(Some(asker), command));
        }
        self.transport_seq += 1;
        let Asker { session, id } = asker;
        let accepted = TransportResult {
            seq: self.transport_seq,
            accepted: true,
            state: state.clone(),
        };
        self.reply::<TransportCommandMethod>(session, id, &accepted);
        self.put(state);
        if self.audio_off.is_none() && self.ending.is_none() {
            self.line.keep(command);
        }
    }
    /// Audio never gets these commands: what the user has done since took them back, and leaves the transport in this state.
    fn take_back(&mut self, commands: Vec<Waiting>, state: TransportState) {
        let refused = TransportResult {
            seq: self.transport_seq,
            accepted: false,
            state,
        };
        for Asker { session, id } in commands.into_iter().filter_map(Waiting::asker) {
            self.reply::<TransportCommandMethod>(session, id, &refused);
        }
    }
    /// Carries a request for audio out, or lets it wait until there is audio that can take it.
    fn ask_audio(&mut self, request: Waiting) {
        self.ask_until(self.line.until(self.now()), request);
    }
    fn ask_until(&mut self, until: Duration, request: Waiting) {
        let project = self.described.then_some(self.audio_plays);
        let opening = matches!(self.document, State::Opening(_));
        let runs = self.engine.state == EngineState::Running;
        if request.can_go(self.now(), project, opening, runs) {
            return match request {
                Waiting::Transport(Some(asker), command) => self.transport(asker, command),
                Waiting::Transport(None, command) => self.keep_promise(command),
                Waiting::Export(export, document) => self.start_export(export, document),
            };
        }
        let error = match self.ending {
            Some(_) => Some(ending()),
            None => self.audio_off.clone(),
        };
        if let Some(error) = error {
            self.turn_down(request, error);
        } else if let Err(request) = self.line.add(until, request) {
            self.turn_down(request, timeout(0));
        }
    }
    fn turn_down(&mut self, waiting: Waiting, error: ErrorObject) {
        if let Some(Asker { session, id }) = waiting.asker() {
            self.error(session, id, error);
        }
    }
    fn give_up_waiting(&mut self) {
        for request in self.line.take_late(self.now()) {
            // The windows know already why there is no audio. A new core can only say that there was none in time.
            let known = self.engine.state != EngineState::Running;
            let error = self.engine.error.clone().filter(|_| known);
            let error = error.unwrap_or_else(|| {
                let detail = "The request was not sent to audio: core was still starting.";
                utai_ipc::timeout("audio", CORE_AWAY_MS, detail)
            });
            self.turn_down(request, error);
        }
    }
    /// Audio gets a `stop` or a `pause` whose page has its answer. Until audio has taken it, no link is good without it.
    fn keep_promise(&mut self, mut command: TransportCommand) {
        self.transport_seq += 1;
        command.seq = self.transport_seq;
        let kind = PendingKind::Kept(command.clone());
        if let Err(error) = self.send_audio::<TransportCommandMethod>(&command, kind) {
            self.forward_failed(TRANSPORT_COMMAND, &error);
            self.line.keep_again(command);
            self.link_again();
        }
    }
    fn transport(&mut self, Asker { session, id }: Asker, mut command: TransportCommand) {
        if command.op == TransportOp::Play {
            if let Some(error) = self.silent() {
                return self.error(session, id, error);
            }
            // The user has pressed Stop in the report window since. Audio refuses it too, but only if it has heard of that.
            if command.stops < self.stops {
                let shown = self.shown_transport();
                let state = shown.map_or(TransportState::Stopped, |shown| shown.state);
                let play = Waiting::Transport(Some(Asker { session, id }), command);
                return self.take_back(vec![play], state);
            }
        }
        if self.forwarded >= FORWARD_LIMIT {
            return self.error(session, id, timeout(0));
        }
        self.transport_seq += 1;
        command.seq = self.transport_seq;
        let asker = Asker {
            session,
            id: id.clone(),
        };
        let kind = PendingKind::Forward(asker);
        if let Err(error) = self.send_audio::<TransportCommandMethod>(&command, kind) {
            self.forward_failed(TRANSPORT_COMMAND, &error);
            self.error(session, id, error);
        }
    }
    /// Why a Play must not go to audio: the user would hear nothing, another document, or this one long after the Play.
    /// Audio without a project plays all the same.
    fn silent(&self) -> Option<ErrorObject> {
        if self.ending.is_some() {
            return Some(ending());
        }
        // Loads take their time in audio, and Play does not wait for them.
        let another = self.plan(None).contains(&Step::Empty)
            || self.is_pending(|kind| matches!(kind, PendingKind::Clear));
        match &self.document {
            // Audio can still have the project of the core before, but nobody knows whether it is the document.
            State::Closed(Closed { error, .. })
            | State::Opening(Opening {
                before: Some(error),
                ..
            }) => Some(error.clone()),
            _ if self.audio_plays && !another => None,
            State::Opening(_) => {
                let detail =
                    "The request was not sent to audio: the journal is still being opened.";
                Some(utai_ipc::timeout("core", 0, detail))
            }
            State::Open(_) => {
                let known = self.kept_back().or_else(|| self.engine.error.clone());
                known.or_else(|| {
                    let detail =
                        "The request was not sent to audio: it still has another document.";
                    another.then(|| utai_ipc::timeout("audio", 0, detail))
                })
            }
        }
    }
    fn is_pending(&self, kind: impl Fn(&PendingKind) -> bool) -> bool {
        self.pending.values().any(|pending| kind(&pending.kind))
    }
    /// Compares what audio has with the recorded document. While the journal is being opened, or is only held for a moment,
    /// audio goes on with what it has.
    fn plan(&self, resume: Option<Resume>) -> Vec<Step> {
        let waits = match &self.document {
            State::Opening(_) => true,
            State::Closed(closed) => closed.is_brief(),
            State::Open(_) => false,
        };
        if !self.described {
            return vec![];
        }
        if waits {
            return takeover::plan(None, None, resume);
        }
        let document = self.document();
        let document = document.filter(|document| document.sample_rate_hz().is_some());
        let ours = document.map(|document| Ours {
            revision: document.revision(),
            same: self.audio_document == Some(self.document_number),
            ends_audio: self.load_ends.too_often().is_some(),
        });
        takeover::plan(ours, self.audio_revision, resume)
    }
    /// Gives audio the recorded document, and takes away what is not of it. A new audio process gets the place where the
    /// sound ended too.
    fn refresh(&mut self, resume: Option<Resume>) {
        if !self.described {
            return;
        }
        let project = self.document().and_then(|document| document.load_project());
        for step in self.plan(resume) {
            // What core could not send has cost the link.
            if !self.described {
                return;
            }
            match step {
                Step::Stop => {
                    let stop = self.next(TransportOp::Stop, None);
                    self.demand::<TransportCommandMethod>(&stop, PendingKind::Clear);
                }
                Step::Seek(frame) => {
                    let seek = self.next(TransportOp::Seek, Some(frame));
                    self.demand::<TransportCommandMethod>(&seek, PendingKind::Resume);
                }
                Step::Pause => {
                    let pause = self.next(TransportOp::Pause, None);
                    self.demand::<TransportCommandMethod>(&pause, PendingKind::Resume);
                }
                Step::Empty => {
                    let rate = project.as_ref().map(|project| project.sample_rate_hz);
                    let empty = empty_project(rate.unwrap_or(48000));
                    self.demand::<EngineLoadProjectMethod>(&empty, PendingKind::Clear);
                    self.audio_revision = None;
                    self.cleared_at = self.transport_seq;
                    self.audio_plays = false;
                }
                Step::Project => {
                    if let Some(project) = &project {
                        self.load(project);
                    }
                }
            }
        }
        let kept_back = self.kept_back();
        if self.described && (project.is_none() || kept_back.is_some()) {
            // No load will tell this. Without a project an error of one belongs to a document that is not there any more.
            self.runs(kept_back);
        }
    }
    /// Why core does not send the recorded project, although there is one.
    fn kept_back(&self) -> Option<ErrorObject> {
        self.document()?.sample_rate_hz()?;
        let times = self.load_ends.too_often()?;
        let detail = "Audio ended each time before it answered to a load of the project, so core keeps the project back.";
        let params = json!({"times":times});
        Some(app_error(ErrorCode::AudioLoadEnded, params, detail))
    }
    fn next(&mut self, op: TransportOp, frame: Option<i64>) -> TransportCommand {
        self.transport_seq += 1;
        TransportCommand {
            seq: self.transport_seq,
            op,
            frame,
            r#loop: None,
            stops: None,
        }
    }
    /// Sends the project to audio. Returns why it could not be sent.
    fn load(&mut self, project: &LoadProject) -> Option<ErrorObject> {
        let kind = PendingKind::Load(self.document_number);
        if let Err(error) = self.send_audio::<EngineLoadProjectMethod>(project, kind) {
            self.load_error(error.clone());
            return Some(error);
        }
        self.audio_document = Some(self.document_number);
        self.audio_revision = Some(project.revision);
        None
    }
    /// Whether what audio says of a load of this document is news for the windows: not of a document that was replaced, and
    /// not after the guardian has told that audio ended.
    fn is_current(&self, document: u64) -> bool {
        self.described && document == self.document_number
    }
    /// Audio has answered to a load of this document, whatever it says, so it did not end in it.
    fn load_answered(&mut self, document: u64) {
        if document == self.document_number {
            self.load_ends = LoadEnds::default();
        }
    }
    fn load_error(&mut self, error: ErrorObject) {
        self.forward_failed(ENGINE_LOAD_PROJECT, &error);
        self.runs(Some(error));
        self.ask_again();
    }
    /// Audio has not said that it let another document go, so it can still have that one, whatever was sent after it.
    fn not_cleared(&mut self) {
        self.audio_document = None;
    }
    fn take_pending(&mut self, id: &Id) -> Option<Pending> {
        let pending = self.pending.remove(id)?;
        if matches!(pending.kind, PendingKind::Forward(_)) {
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
            PendingKind::Forward(Asker { session, id }) => self.error(session, id, error),
            PendingKind::Kept(command) => {
                self.line.keep_again(command);
                self.link_again();
            }
            PendingKind::Describe | PendingKind::Resume => self.link_again(),
            PendingKind::Clear => {
                self.not_cleared();
                self.link_again();
            }
            PendingKind::Load(document) => {
                self.load_answered(document);
                if self.is_current(document) {
                    self.load_error(error);
                }
            }
            // What an export waits for is the matter of its state.
            PendingKind::Export(_) | PendingKind::Cancel(_) => {}
        }
    }
    fn audio_message(&mut self, message: Envelope) {
        match message {
            Envelope::Response { id, result } => {
                let Some(pending) = self.take_pending(&id) else {
                    return;
                };
                match pending.kind {
                    PendingKind::Forward(Asker { session, id }) => {
                        self.reply::<TransportCommandMethod>(session, id, &decode(result))
                    }
                    // Not from an audio that has ended, or whose link core has let go because it stays off.
                    PendingKind::Describe if !self.audio_ended => self.describe(decode(result)),
                    PendingKind::Load(document) => {
                        self.load_answered(document);
                        if self.is_current(document) {
                            self.audio_plays = true;
                            self.runs(None);
                            self.ask_again();
                        }
                    }
                    PendingKind::Kept(_)
                    | PendingKind::Resume
                    | PendingKind::Describe
                    | PendingKind::Clear => {}
                    PendingKind::Export(task) => {
                        let TaskCancelResult { accepted } = decode(result);
                        let taken = accepted.then_some(()).ok_or_else(exports::failed);
                        self.export_event(&task, Happened::Taken(taken));
                    }
                    PendingKind::Cancel(task) => {
                        let TaskCancelResult { accepted } = decode(result);
                        self.export_event(&task, Happened::Answered(Ok(accepted)));
                    }
                }
            }
            Envelope::Error {
                id: Some(id),
                error,
            } => {
                if let Some(pending) = self.take_pending(&id) {
                    match pending.kind {
                        PendingKind::Forward(Asker { session, id }) => {
                            self.rpc_error(session, id, error)
                        }
                        PendingKind::Export(task) => {
                            self.export_event(&task, Happened::Taken(Err(error.data)))
                        }
                        PendingKind::Cancel(task) => {
                            self.export_event(&task, Happened::Answered(Err(error.data)))
                        }
                        _ => self.pending_error(pending, error.data),
                    }
                }
            }
            // The answer to `engine.describe` tells all that came before it.
            Envelope::Notification { .. }
                if self.is_pending(|kind| matches!(kind, PendingKind::Describe)) => {}
            Envelope::Notification { method, params } => match method.as_str() {
                TRANSPORT_STATE_CHANGED => self.transport_changed(decode(params)),
                TRANSPORT_POSITION => self.transport_position(decode(params)),
                EXPORT_PROGRESS => self.export_progress(decode(params)),
                EXPORT_FINISHED => {
                    let finished: ExportFinished = decode(params);
                    let task = finished.task_id.clone();
                    // Audio cancels by itself only when it is asked to end.
                    self.export_event(&task, Happened::Finished(finished, By::Quit));
                }
                _ => {}
            },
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
        let mut fields = json!({"reason":reason});
        if let Some(last) = &self.last_transport {
            fields["state"] = json!(last.state);
            fields["frame"] = json!(self.last_frame);
        }
        self.audio = None;
        // Why audio stays off, if core let the link go for that, and otherwise that it is gone.
        let error = self.unavailable();
        self.log(Level::Warn, "core.audioDown", fields, Some(&error.code));
        self.audio_away();
        let pending = std::mem::take(&mut self.pending);
        self.forwarded = 0;
        let mut kept = vec![];
        for (_, pending) in pending {
            match pending.kind {
                // What was sent may have been carried out, so these keep that error.
                PendingKind::Forward(_) => self.pending_error(pending, gone()),
                PendingKind::Kept(command) => kept.push(command),
                PendingKind::Clear => self.not_cleared(),
                PendingKind::Load(document) if document == self.document_number => {
                    self.load_ends.link_ended();
                }
                _ => {}
            }
        }
        for command in kept.into_iter().rev() {
            self.line.keep_again(command);
        }
        // With the next link audio tells what became of them.
        for (task, _) in self.exports_since() {
            self.export_event(&task, Happened::LinkLost);
        }
        self.audio_gone();
    }
    /// The exports that have not ended, and how long the state of each has lasted.
    fn exports_since(&self) -> Vec<(String, Duration)> {
        let since = |(task, export): (&String, &Exporting)| (task.clone(), export.since.elapsed());
        self.exports.iter().map(since).collect()
    }
    /// There is no link to audio, and perhaps there will be none any more, or nobody who still knows the exports.
    fn audio_gone(&mut self) {
        if let Some(error) = self.audio_off.clone() {
            // No audio comes until the user asks for one, so core does not look for it.
            self.audio_control.rests.store(true, Ordering::Release);
            for (_, request) in self.line.take() {
                self.turn_down(request, error.clone());
            }
            self.engine_status(down(error));
        }
        if self.audio_ended {
            for (task, _) in self.exports_since() {
                // Audio has not heard of the one, and the other ends as it was cancelled.
                if let Some(export) = self.exports.get_mut(&task)
                    && !matches!(
                        export.state,
                        exports::State::Recording | exports::State::Cancelled(_)
                    )
                    && export.ended.is_none()
                {
                    export.ended = self.audio_end.clone();
                }
                self.export_event(&task, Happened::Forgotten);
            }
        }
    }
    fn tick(&mut self) {
        for (task, time) in self.exports_since() {
            let time = time.saturating_sub(self.export_grace);
            self.export_event(&task, Happened::Waited(time));
        }
        let of_an_export =
            |kind: &PendingKind| matches!(kind, PendingKind::Export(_) | PendingKind::Cancel(_));
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, p)| !of_an_export(&p.kind) && !p.late)
            .filter(|(_, p)| p.at.elapsed() >= Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            let Some(mut pending) = self.take_pending(&id) else {
                continue;
            };
            let error = timeout(AUDIO_REQUEST_TIMEOUT_MS);
            if let PendingKind::Load(document) = pending.kind {
                // Audio goes on with it. A long load is no failed one, and only its answer says that Play can be heard.
                pending.late = true;
                self.pending.insert(id, pending);
                if self.is_current(document) {
                    self.load_error(error);
                }
            } else {
                self.pending_error(pending, error);
            }
        }
        let now = self.now();
        let limit = Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS);
        let is_late = |_: &Id, (_, since): &mut (Asker, Duration)| now - *since >= limit;
        let late: Vec<_> = self.start_askers.extract_if(.., is_late).collect();
        for (_, (Asker { session, id }, _)) in late {
            let detail = "The guardian did not say in time whether it starts audio again.";
            let error = utai_ipc::timeout("guardian", AUDIO_REQUEST_TIMEOUT_MS, detail);
            self.error(session, id, error);
        }
        self.give_up_waiting();
        if !self.described
            && self.audio_off.is_none()
            && takeover::is_overdue(self.now(), self.away_since)
        {
            // The link thread goes on looking for audio, and with a new link it runs again.
            self.engine_status(down(gone()));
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
    /// Begins an export of this document, which was recorded when the export came.
    fn start_export(&mut self, export: Export, document: Arc<Document>) {
        let Export { asker, request, .. } = export;
        let Asker { session, id } = asker.clone();
        let path = &request.output_path;
        if let Err(detail) = exports::check_path(path) {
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
        let run = ExportRun {
            task_id: task.clone(),
            revision: document.revision(),
            temp_path: exports::partial_path(&request.output_path, &task),
            output_path: request.output_path,
            format: request.format,
            bit_depth: request.bit_depth,
            sample_format: request.sample_format,
            range_frames: range,
            include_metronome: request.include_metronome,
            started_at: timestamp(),
        };
        // First the record: from now on core can end at any moment, and the next one has to know of the export.
        let export = Exporting {
            starter: Some(asker),
            document: Some(document),
            ..Exporting::new(run.clone(), exports::State::Recording)
        };
        self.exports.insert(task, export);
        self.records.begin(run);
    }
    /// The record of the export is on the disk, so audio can be asked for it.
    fn run_export(&mut self, task: &str) {
        let Some(export) = self.exports.get_mut(task) else {
            return;
        };
        let (run, document) = (export.run.clone(), export.document.take());
        let revision = run.revision;
        if let Err(error) = self.ask_for_export(run, document) {
            self.export_event(task, Happened::Taken(Err(error)));
        }
        // The export can have waited while the user went on.
        if self.document().map(|document| document.revision()) != Some(revision) {
            self.refresh(None);
        }
    }
    fn ask_for_export(
        &mut self,
        run: ExportRun,
        document: Option<Arc<Document>>,
    ) -> Result<(), ErrorObject> {
        // The link can have ended meanwhile, and the next one tells first what audio has.
        if !self.described {
            return Err(self.unavailable());
        }
        if let Some(error) = self.kept_back() {
            return Err(error);
        }
        // Without an edit nothing else loads the project again, so every export after a failed load would fail.
        let loading = self.is_pending(|kind| matches!(kind, PendingKind::Load(_)));
        let loaded = loading || self.engine.error.is_none();
        if !(loaded && self.audio_revision == Some(run.revision))
            && let Some(project) = document.and_then(|document| document.load_project())
            && let Some(error) = self.load(&project)
        {
            return Err(error);
        }
        let kind = PendingKind::Export(run.task_id.clone());
        self.send_audio::<ExportRunMethod>(&run, kind)
    }
    fn begin_task(&mut self, run: &ExportRun) {
        let update = self
            .jobs
            .create(
                run.task_id.clone(),
                TaskKind::Export,
                run.started_at.clone(),
                Some(exports::frames(run)),
                ProgressUnit::Frames,
                self.now_ms(),
            )
            .expect("fresh task id");
        let fields = json!({"taskId":run.task_id,"kind":"export","state":"running"});
        self.log(Level::Info, "task.started", fields, None);
        self.fanout::<TaskUpdatedMethod>(&update);
    }
    fn finish_task(
        &mut self,
        task: &str,
        (state, error): exports::End,
        diagnostic: Option<WorkerDiagnostic>,
    ) {
        let ended = self
            .jobs
            .finish(task, state, timestamp(), error, diagnostic);
        match ended {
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
            stopped: false,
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
        for (_, request) in self.line.take() {
            self.turn_down(request, ending());
        }
        self.end_recording(&ending());
    }
    /// Audio lives on without core. A quit must not be heard while core still waits for something, nor for as long as audio
    /// waits for the next core. After this `stop` core takes no Play.
    fn silence(&mut self) {
        if self.described
            && let Some(ending) = &mut self.ending
            && !std::mem::replace(&mut ending.stopped, true)
        {
            let stop = self.next(TransportOp::Stop, None);
            let _ = self.send_audio::<TransportCommandMethod>(&stop, PendingKind::Clear);
        }
    }
    /// Whether the guardian asked core to end and nothing waits any more. The links are closed then.
    fn can_end(&mut self) -> bool {
        let Some(Ending {
            deadline,
            until,
            journal,
            ..
        }) = self.ending
        else {
            return false;
        };
        self.silence();
        let (last, waits) = match &self.document {
            State::Open(open) => (!open.waits(), journal != LastJob::Done),
            State::Opening(opening) => (false, opening.new),
            State::Closed(_) => (false, false),
        };
        if last && journal == LastJob::NotSent {
            self.record(Some(Job::End));
            self.last_job(LastJob::Sent);
        }
        let exports_wait = self.exports_wait();
        if (waits || exports_wait) && Instant::now() < until {
            return false;
        }
        if waits {
            self.log(Level::Warn, "core.journalNotDone", json!({}), None);
        }
        self.shutdown(deadline);
        true
    }
    /// Ends the exports of a core that is asked to end, and says whether one of them, or its record, is still on its way.
    /// Nothing is wrong when there is no time for that: the record stays, and the next core tells how the export ended.
    fn exports_wait(&mut self) -> bool {
        if self.described {
            for (task, _) in self.exports_since() {
                self.export_event(&task, Happened::Quit);
            }
        }
        let mut exports = self.exports.values();
        !self.records.is_idle()
            || exports
                .any(|export| self.audio.is_some() || export.state == exports::State::Settling)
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
/// Nothing that sounds, at the rate of the project that follows it, if one does.
fn empty_project(sample_rate_hz: u32) -> LoadProject {
    LoadProject {
        revision: 0,
        sample_rate_hz,
        tempo_map: vec![],
        meter_map: vec![],
        graph: Graph {
            tracks: vec![],
            buses: vec![],
            sends: vec![],
            inserts: vec![],
        },
        metronome: Metronome {
            enabled: false,
            include_in_export: false,
        },
    }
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
