// SPDX-License-Identifier: GPL-3.0-or-later
//! Dispatcher: session lifecycle, ordered requests and asynchronous load/export completions.
use crate::{
    config::{Config, OutputKind},
    control, convert, export,
    links::{self, Control},
    loader, platform,
    project::Project,
    render, rt, unwind,
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_errors::ErrorCode;
use utai_ipc::{
    Connection, ConnectionEvent, Envelope, Event, Id, RpcError, SendError, SendWait, envelope,
    pipe::{PipeCloser, PipeListener, PipeName, PipeSuffix},
};
use utai_log::{Level, Logger};
use utai_protocol::{constants::*, methods::*, types::*};
use utai_storage::Waited;
const TICK: Duration = Duration::from_millis(5);
const COUNTER_LOG_INTERVAL: Duration = Duration::from_secs(10);
const DROP_LOG_INTERVAL: Duration = Duration::from_secs(60);
const TAP_FINISH_LIMIT: Duration = Duration::from_millis(500);
const SESSION_DRAIN_MIN: Duration = Duration::from_millis(200);
#[derive(Clone, Copy)]
pub(crate) enum Source {
    Guardian,
    Session(u64),
}
pub(crate) enum Input {
    Session(u64, Box<Session>),
    Event(Source, Box<ConnectionEvent>),
    Failure(Box<ErrorObject>),
    Loaded {
        session: u64,
        id: Id,
        result: Result<loader::Loaded, loader::LoadFailure>,
    },
    Snapshot {
        task: String,
        serial: u64,
        project: Option<Arc<Project>>,
    },
    Progress {
        serial: u64,
        progress: ExportProgress,
    },
    Finished {
        serial: u64,
        finished: ExportFinished,
    },
}
type Admission = Arc<Mutex<Option<(Hello, bool)>>>;
pub(crate) struct Session {
    pub connection: Arc<Connection>,
    pub metadata: Admission,
    pub ready: bool,
    pub drops: Drops,
}
/// `NoRoom` drops on one link, logged at most once per minute as core does.
#[derive(Default)]
pub(crate) struct Drops {
    count: Cell<u64>,
    logged: Cell<Option<Instant>>,
}
#[derive(Clone, Copy)]
enum Link<'a> {
    Guardian,
    Session(&'a Session),
}
pub(crate) fn app_error(code: ErrorCode, params: Value, detail: &str) -> ErrorObject {
    ErrorObject {
        code: code.as_str().into(),
        params: serde_json::from_value(params).expect("error parameters"),
        english_detail: detail.into(),
    }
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
        "audio.started" => "Audio started with the guardian environment.",
        "stream.open" => "An output stream opened.",
        "stream.deferred" => "The output opens at the first Play.",
        "stream.openFailed" => "An output stream could not be opened.",
        "stream.failed" => "The real-time output thread ended with a failure.",
        "stream.closed" => "An output stream was closed.",
        "stream.lost" => "The output failed; the transport holds if it was playing.",
        "stream.mmcssRefused" => "The device thread could not join an MMCSS task.",
        "render.converter" => "The render converter changed.",
        "render.ecoQos" => "The render thread's power throttling setting was applied.",
        "stream.unavailable" => "No output stream is available.",
        "audio.loaded" => "A project loaded.",
        "audio.loadRefused" => "A project load was refused.",
        "audio.sessionAccepted" => "Audio admitted a session.",
        "audio.sessionRefused" => "Audio refused the peer identity or session limit.",
        "audio.sessionEnded" => "The core session ended.",
        "export.started" => "An export was accepted.",
        "export.ended" => "An export reached a terminal state.",
        "audio.shutdown" => "Audio is shutting down.",
        "audio.exiting" => "Audio is exiting with the recorded code.",
        "audio.panic" => "Audio panicked.",
        "rt.counters" => "Real-time counters changed.",
        "tap.overflow" => "The tap ring overflowed.",
        "tap.failed" => "The tap could not write its file.",
        "audio.sendDropped" => "Messages to a peer were dropped because its queue was full.",
        "export.commitUnfinished" => "An export was still committing when audio stopped waiting.",
        "export.flushFailed" => "An export is in place, but its new name could not be flushed.",
        "storage.held" => "Another program held a file.",
        "storage.missing" => "A file of the project is not there.",
        _ => "An audio operation or link failed.",
    };
    let _ = log.log(
        level,
        event,
        message,
        fields.as_object().expect("log fields").clone(),
        code,
    );
}
/// How long files are held on the machines of users is only known from this line.
pub(crate) fn log_held(log: &Logger, path: &str, waited: Option<Waited>, ok: bool) {
    if let Some(Waited {
        tries,
        time,
        os_error,
    }) = waited
    {
        write_log(
            log,
            Level::Warn,
            "storage.held",
            json!({"path":path,"tries":tries,"waited_ms":time.as_millis() as u64,"os_error":os_error,"ok":ok}),
            None,
        );
    }
}
struct Audio {
    log: Arc<Logger>,
    guardian: Arc<Connection>,
    guardian_pid: u32,
    guardian_drops: Drops,
    sessions: BTreeMap<u64, Session>,
    count: Arc<AtomicUsize>,
    accept: Arc<Control>,
    closer: PipeCloser,
    epoch: u32,
    project: Option<Arc<Project>>,
    pending_loads: usize,
    state: TransportState,
    seq: u64,
    position: i64,
    play_start: i64,
    generation: u64,
    rate: u32,
    output_open: bool,
    output_kind: OutputKind,
    hold: Option<Hold>,
    shared: Arc<rt::Shared>,
    render: Arc<Mutex<render::RenderState>>,
    output: control::Control,
    loader: mpsc::Sender<loader::Work>,
    send: mpsc::SyncSender<Input>,
    exports: BTreeMap<String, export::Job>,
    next_export: u64,
    cleaned: bool,
}
pub fn run(config: Config) -> i32 {
    if fs::create_dir_all(&config.log_dir).is_err() {
        eprintln!("UTAI_LOG_DIR could not be created");
        return 1;
    }
    let log = match Logger::new(
        &config.log_dir,
        &config.instance,
        "audio",
        config.run.as_str(),
    ) {
        Ok(v) => Arc::new(v),
        Err(_) => {
            eprintln!("UTAI_LOG_DIR could not be opened");
            return 1;
        }
    };
    let started_fields = json!({"run":config.run.as_str(),"instance":config.instance,"guardianPipe":config.guardian_pipe,"corePipe":config.core_pipe,"audioPipe":config.audio_pipe,"diag":config.diag,"output":config.output.as_log()});
    #[cfg(feature = "leak-samples")]
    let started_fields = {
        let mut fields = started_fields;
        fields["leakSamples"] = true.into();
        fields
    };
    write_log(&log, Level::Info, "audio.started", started_fields, None);
    unwind::install_exit_log(log.clone());
    let panic_log = log.clone();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .map(str::to_owned)
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic without message".into());
        write_log(
            &panic_log,
            Level::Error,
            "audio.panic",
            json!({"message":message,"location":info.location().map(|l|l.to_string())}),
            None,
        );
    }));
    let registry = Arc::new(links::Registry::default());
    let code = unwind::outer(|| start(config, log.clone(), registry.clone()));
    // A last nonblocking look covers closes that outlived the existing shutdown wait.
    registry.report_closed(&log);
    write_log(
        &log,
        Level::Info,
        "audio.exiting",
        json!({"exitCode":code}),
        None,
    );
    code
}
fn start(config: Config, log: Arc<Logger>, registry: Arc<links::Registry>) -> i32 {
    let shared = Arc::new(rt::Shared::default());
    shared.publish_transport(1, false);
    let render = Arc::new(Mutex::new(render::RenderState::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::sync_channel(256);
    let (load_send, load_receive) = mpsc::channel();
    let setup = (|| -> Result<_, Box<ErrorObject>> {
        let listener =
            PipeListener::new(PipeName::new(&config.run, PipeSuffix::Audio), "audio", None)
                .map_err(Box::new)?;
        let hello = platform::hello(&config.instance).map_err(Box::new)?;
        let epoch = platform::epoch().map_err(Box::new)?;
        let (producer, consumer) = render::ring();
        let (output, open) = control::Control::start(
            config.output.clone(),
            consumer,
            shared.clone(),
            log.clone(),
            config.tap.clone(),
        )
        .map_err(thread_error)?;
        {
            let mut state = render.lock().unwrap();
            state.source_rate = control::NULL_INITIAL_RATE;
            state.output = open;
        }
        if let Some(spec) = open {
            log_converter(&log, control::NULL_INITIAL_RATE, spec);
        }
        let renderer = render::spawn(producer, render.clone(), shared.clone(), stop.clone())
            .map_err(thread_error)?;
        let loader =
            loader::spawn(load_receive, send.clone(), log.clone()).map_err(thread_error)?;
        let guardian = match links::guardian(&config, &hello, &registry) {
            Ok(g) => g,
            Err(e) => {
                stop.store(true, Ordering::Release);
                let _ = load_send.send(loader::Work::Stop);
                join_until(renderer, Instant::now() + Duration::from_millis(100));
                join_until(loader, Instant::now() + Duration::from_millis(100));
                drop(output);
                return Err(Box::new(e));
            }
        };
        Ok((
            listener, hello, epoch, output, open, renderer, loader, guardian,
        ))
    })();
    let (listener, hello, epoch, output, open, renderer, loader_thread, (guardian, guardian_pid)) =
        match setup {
            Ok(v) => v,
            Err(e) => {
                write_log(
                    &log,
                    Level::Error,
                    "audio.failed",
                    json!({"error":e}),
                    Some(&e.code),
                );
                for c in registry.seal() {
                    c.close(Duration::ZERO);
                }
                registry.report_closed(&log);
                return 1;
            }
        };
    let count = Arc::new(AtomicUsize::new(0));
    let accept = Arc::new(Control {
        registry,
        ..Control::default()
    });
    let closer = listener.closer();
    let threads = (|| -> Result<(), ErrorObject> {
        links::pump(guardian.clone(), Source::Guardian, send.clone())?;
        links::accept(
            listener,
            hello,
            config.run,
            links::Admission {
                diag: config.diag,
                count: count.clone(),
                log: log.clone(),
            },
            accept.clone(),
            send.clone(),
        )?;
        Ok(())
    })();
    let mut audio = Audio {
        log,
        guardian,
        guardian_pid,
        guardian_drops: Drops::default(),
        sessions: BTreeMap::new(),
        count,
        accept,
        closer,
        epoch,
        project: None,
        pending_loads: 0,
        state: TransportState::Stopped,
        seq: 0,
        position: 0,
        play_start: 0,
        generation: 1,
        rate: control::NULL_INITIAL_RATE,
        output_open: open.is_some(),
        output_kind: config.output,
        hold: None,
        shared,
        render,
        output,
        loader: load_send,
        send,
        exports: BTreeMap::new(),
        next_export: 0,
        cleaned: false,
    };
    let code = if let Err(error) = threads {
        audio.log(
            Level::Error,
            "audio.failed",
            json!({"error":error}),
            Some(&error.code),
        );
        1
    } else {
        audio.dispatch(receive)
    };
    audio.cleanup(code, Duration::from_secs(2), false);
    stop.store(true, Ordering::Release);
    join_until(renderer, Instant::now() + Duration::from_millis(100));
    let _ = audio.loader.send(loader::Work::Stop);
    join_until(loader_thread, Instant::now() + Duration::from_millis(100));
    code
}
fn thread_error(e: std::io::Error) -> Box<ErrorObject> {
    Box::new(utai_ipc::connection_failed(
        "audio",
        e.raw_os_error().unwrap_or(0) as u32,
        "could not start audio thread",
    ))
}
impl Audio {
    fn apply_loss(&mut self) {
        if self.output_kind.follows_rate() {
            return;
        }
        let failure =
            utai_audio_device::rt::hresult_from_win32(self.shared.failure.load(Ordering::Acquire));
        let Some(decision) = loss_decision(
            &self.state,
            self.current_position(),
            failure,
            self.output_open,
        ) else {
            return;
        };
        self.output_open = false;
        self.log(Level::Warn,"stream.lost",json!({"hresult":utai_audio_device::hresult_text(failure),"state":self.state,"frame":decision.frame}),Some("AUDIO_OUTPUT_LOST"));
        if let Some(hold) = decision.hold {
            self.position = decision.frame;
            self.state = TransportState::Held;
            self.hold = Some(hold);
            self.bump();
            #[cfg(not(feature = "leak-samples"))]
            self.notice::<TransportStateChangedMethod>(&self.changed());
            #[cfg(feature = "leak-samples")]
            self.notice::<TransportStateChangedMethod>(&crate::leak::with_samples(
                self.project.as_deref(),
                self.changed(),
            ));
            // The notice precedes the bounded tap finish, so it cannot delay the loss report.
            self.output.finish_tap_within(TAP_FINISH_LIMIT);
        }
    }
    fn log(&self, level: Level, event: &str, fields: Value, code: Option<&str>) {
        write_log(&self.log, level, event, fields, code);
    }
    fn current_position(&self) -> i64 {
        if self.state == TransportState::Playing {
            self.shared.position(self.generation, self.position)
        } else {
            self.position
        }
    }
    fn changed(&self) -> TransportChanged {
        TransportChanged {
            seq: self.seq,
            state: self.state.clone(),
            frame: self.current_position(),
            epoch: self.epoch,
            hold: if self.state == TransportState::Held {
                self.hold.clone()
            } else {
                None
            },
        }
    }
    fn bump(&mut self) {
        self.bump_loop(None);
    }
    fn bump_loop(&mut self, range: Option<Loop>) {
        let mut render = self.render.lock().unwrap();
        self.generation = next_generation(self.generation);
        self.shared
            .publish_transport(self.generation, self.state == TransportState::Playing);
        if let Some(range) = range {
            render.loop_range = Some(range);
        }
        render.generation = self.generation;
        render.playing = self.state == TransportState::Playing;
        render.start = self.position;
    }
    /// Counts and logs `NoRoom` drops. A failure from a link that can no longer send is the normal
    /// end of a session, handled with its Ended event; a message refused by a live link is logged.
    fn sent(&self, link: Link<'_>, result: Result<(), SendError>) {
        let Err(error) = result else {
            return;
        };
        let (connection, drops) = match link {
            Link::Guardian => (&self.guardian, &self.guardian_drops),
            Link::Session(s) => (&s.connection, &s.drops),
        };
        let identity = || match link {
            Link::Guardian => (json!("guardian"), json!(self.guardian_pid)),
            Link::Session(s) => s
                .metadata
                .lock()
                .unwrap()
                .as_ref()
                .map_or((Value::Null, Value::Null), |(hello, _)| {
                    (json!(hello.role), json!(hello.pid))
                }),
        };
        match error {
            SendError::NoRoom => {
                let dropped = drops.count.get() + 1;
                drops.count.set(dropped);
                let now = Instant::now();
                if drops
                    .logged
                    .get()
                    .is_none_or(|at| now.duration_since(at) >= DROP_LOG_INTERVAL)
                {
                    drops.logged.set(Some(now));
                    let (role, pid) = identity();
                    self.log(
                        Level::Warn,
                        "audio.sendDropped",
                        json!({"role":role,"pid":pid,"dropped":dropped}),
                        None,
                    );
                }
            }
            _ if !connection.sender().can_send() => {}
            SendError::Error(error) => {
                let (role, pid) = identity();
                self.log(
                    Level::Warn,
                    "audio.forwardFailed",
                    json!({"role":role,"pid":pid,"error":error}),
                    Some(&error.code),
                );
            }
            SendError::Closed => {}
        }
    }
    fn reply<M: Method>(&self, session: u64, id: Id, result: &M::Result) {
        if let Some(s) = self.sessions.get(&session) {
            self.sent(
                Link::Session(s),
                s.connection
                    .sender()
                    .send_response::<M>(id, result, SendWait::NoWait),
            );
        }
    }
    fn error(&self, session: u64, id: Id, error: ErrorObject) {
        if let Some(s) = self.sessions.get(&session) {
            self.sent(
                Link::Session(s),
                s.connection.sender().send_error(
                    id,
                    RpcError::application(error),
                    SendWait::NoWait,
                ),
            );
        }
    }
    fn notice<M: Method>(&self, value: &M::Params) {
        for s in self.sessions.values().filter(|s| s.ready) {
            self.sent(
                Link::Session(s),
                s.connection
                    .sender()
                    .send_notification::<M>(value, SendWait::NoWait),
            );
        }
    }
    fn dispatch(&mut self, receive: mpsc::Receiver<Input>) -> i32 {
        let mut heartbeat = Instant::now();
        let mut heartbeat_seq = 0;
        let mut counters_at = Instant::now();
        let mut counters = (0, 0, 0, 0, 0, 0, 0, 0);
        let mut eco_logged = false;
        loop {
            self.accept.registry.report_closed(&self.log);
            self.apply_loss();
            let eco = self.shared.render_ecoqos.load(Ordering::Acquire);
            if !eco_logged && eco != 0 {
                self.log(Level::Info,"render.ecoQos",json!({"result":if eco==1 { "off".into() } else { format!("unknown (HRESULT {})",utai_audio_device::hresult_text(eco)) }}),None);
                eco_logged = true;
            }
            let now = Instant::now();
            if now >= heartbeat {
                heartbeat_seq += 1;
                let sent = self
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
                if let Err(e) = sent
                    && !matches!(e, SendError::NoRoom)
                {
                    self.log(
                        Level::Error,
                        "audio.forwardFailed",
                        json!({"component":"guardian","reason":format!("{e:?}")}),
                        None,
                    );
                    return 1;
                }
                heartbeat = now + Duration::from_millis(HEARTBEAT_INTERVAL_MS);
            }
            let latest = (
                self.shared.blocks_written.load(Ordering::Relaxed),
                self.shared.stale_dropped.load(Ordering::Relaxed),
                self.shared.underruns.load(Ordering::Relaxed),
                self.shared.heartbeat.load(Ordering::Relaxed),
                self.shared.device.starvation.load(Ordering::Relaxed),
                self.shared.frames_written.load(Ordering::Relaxed),
                self.shared.device.padding.load(Ordering::Relaxed),
                self.shared.device.mmcss_refusals.load(Ordering::Relaxed),
            );
            if latest != counters && now.duration_since(counters_at) >= COUNTER_LOG_INTERVAL {
                self.log(Level::Info,"rt.counters",json!({"blocksWritten":latest.0,"staleBlocksDropped":latest.1,"underruns":latest.2,"heartbeat":latest.3,"starvation":latest.4,"framesWritten":latest.5,"paddingFrames":latest.6,"mmcssRefusals":latest.7}),None);
                counters = latest;
                counters_at = now;
            }
            match receive.recv_timeout(TICK) {
                Ok(Input::Session(id, s)) => {
                    self.sessions.insert(id, *s);
                }
                Ok(Input::Event(source, event)) => {
                    if let Some(code) = self.event(source, *event) {
                        return code;
                    }
                }
                Ok(Input::Failure(e)) => self.log(
                    Level::Warn,
                    "audio.failed",
                    json!({"error":e}),
                    Some(&e.code),
                ),
                Ok(Input::Loaded {
                    session,
                    id,
                    result,
                }) => {
                    self.pending_loads = self.pending_loads.saturating_sub(1);
                    match result {
                        Ok(loaded) => {
                            let project = loaded.project;
                            if self.rate != project.sample_rate {
                                if !self.output_kind.follows_rate() {
                                    self.output.finish_tap_within(TAP_FINISH_LIMIT);
                                }
                                let spec = {
                                    let mut render = self.render.lock().unwrap();
                                    self.position = self.current_position();
                                    self.generation = next_generation(self.generation);
                                    self.shared.publish_transport(
                                        self.generation,
                                        self.state == TransportState::Playing,
                                    );
                                    render.generation = self.generation;
                                    render.start = self.position;
                                    render.playing = self.state == TransportState::Playing;
                                    render.project = Some(project.clone());
                                    render.source_rate = project.sample_rate;
                                    if self.output_kind.follows_rate() {
                                        // Keep the snapshot locked until the old half has returned.
                                        render.output = self.output.rate(project.sample_rate);
                                        self.output_open = render.output.is_some();
                                    }
                                    render.output
                                };
                                self.rate = project.sample_rate;
                                if let Some(spec) = spec {
                                    log_converter(&self.log, self.rate, spec);
                                }
                            } else {
                                self.render.lock().unwrap().project = Some(project.clone());
                            }
                            self.log(Level::Debug,"audio.loaded",json!({"revision":project.revision,"clipCount":project.tracks.iter().map(|t|t.clips.len()).sum::<usize>(),"decodedFiles":loaded.decoded_files}),None);
                            self.project = Some(project);
                            self.reply::<EngineLoadProjectMethod>(
                                session,
                                id,
                                &Epoch { epoch: self.epoch },
                            );
                        }
                        Err(loader::LoadFailure::InvalidRate) => {
                            let error = utai_ipc::malformed(
                                "audio",
                                "sampleRateHz must be 8000 through 384000",
                            );
                            self.log(
                                Level::Warn,
                                "audio.loadRefused",
                                json!({}),
                                Some(&error.code),
                            );
                            if let Some(s) = self.sessions.get(&session) {
                                self.sent(
                                    Link::Session(s),
                                    s.connection.sender().send_error(
                                        id,
                                        RpcError::protocol(INVALID_PARAMS, error),
                                        SendWait::NoWait,
                                    ),
                                );
                            }
                        }
                        Err(loader::LoadFailure::Application(e)) => {
                            self.log(Level::Warn, "audio.loadRefused", json!({}), Some(&e.code));
                            self.error(session, id, *e);
                        }
                    }
                }
                Ok(Input::Snapshot {
                    task,
                    serial,
                    project,
                }) => {
                    if let Some(job) = self.exports.get_mut(&task)
                        && job.serial == serial
                        && job.thread.is_none()
                    {
                        match export::spawn(job, project, self.send.clone(), self.log.clone()) {
                            Ok(t) => job.thread = Some(t),
                            Err(e) => {
                                job.status.store(export::ENDED, Ordering::Release);
                                export::remove_temp(&job.request.temp_path, &self.log);
                                let finished = ExportFinished {
                                    task_id: task.clone(),
                                    outcome: Outcome::Failed,
                                    error: Some(export::thread_failed(&e)),
                                };
                                self.exports.remove(&task);
                                self.log(
                                    Level::Info,
                                    "export.ended",
                                    json!({"taskId":finished.task_id,"outcome":finished.outcome}),
                                    Some("EXPORT_FAILED"),
                                );
                                self.notice::<ExportFinishedMethod>(&finished);
                            }
                        }
                    }
                }
                Ok(Input::Progress {
                    serial,
                    progress: p,
                }) => {
                    if let Some(job) = self.exports.get_mut(&p.task_id)
                        && job.serial == serial
                    {
                        job.progress = p.rendered_frames;
                        self.notice::<ExportProgressMethod>(&p);
                    }
                }
                Ok(Input::Finished {
                    serial,
                    finished: f,
                }) => {
                    if self
                        .exports
                        .get(&f.task_id)
                        .is_some_and(|job| job.serial == serial)
                        && let Some(mut job) = self.exports.remove(&f.task_id)
                    {
                        if let Some(t) = job.thread.take() {
                            join_until(t, Instant::now() + Duration::from_millis(100));
                        }
                        if f.outcome == Outcome::Completed {
                            // Final progress belongs to the dispatcher: a full input
                            // queue must not hold a committed worker before terminal.
                            let total = (job.request.range_frames.end_frame
                                - job.request.range_frames.start_frame)
                                as u64;
                            self.notice::<ExportProgressMethod>(&ExportProgress {
                                task_id: f.task_id.clone(),
                                rendered_frames: total,
                                total_frames: total,
                            });
                        }
                        self.log(
                            Level::Info,
                            "export.ended",
                            json!({"taskId":f.task_id,"outcome":f.outcome}),
                            f.error.as_ref().map(|e| e.code.as_str()),
                        );
                        self.notice::<ExportFinishedMethod>(&f);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return 1,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    fn event(&mut self, source: Source, event: ConnectionEvent) -> Option<i32> {
        match (source, event) {
            (Source::Guardian, ConnectionEvent::Ended(_)) => {
                self.log(Level::Warn, "audio.guardianEnded", json!({}), None);
                self.cleanup(1, Duration::from_secs(2), false);
                Some(1)
            }
            (
                Source::Guardian,
                ConnectionEvent::Event(Event::Message(Envelope::Notification { method, params })),
            ) if method == SESSION_SHUTDOWN => {
                let shutdown: Shutdown = decode(params);
                self.log(
                    Level::Info,
                    "audio.shutdown",
                    json!({"reason":shutdown.reason,"deadlineMs":shutdown.deadline_ms}),
                    None,
                );
                self.cleanup(
                    0,
                    Duration::from_millis(u64::from(shutdown.deadline_ms)),
                    true,
                );
                Some(0)
            }
            (Source::Session(id), ConnectionEvent::Ready(_)) => {
                if let Some(s) = self.sessions.get_mut(&id) {
                    s.ready = true;
                    let metadata = s.metadata.lock().unwrap().clone();
                    if let Some((hello, _)) = metadata {
                        self.log(
                            Level::Info,
                            "audio.sessionAccepted",
                            json!({"role":hello.role,"pid":hello.pid}),
                            None,
                        );
                    }
                }
                None
            }
            (Source::Session(id), ConnectionEvent::Ended(_)) => {
                if let Some(s) = self.sessions.remove(&id) {
                    let admitted = s
                        .metadata
                        .lock()
                        .unwrap()
                        .as_ref()
                        .is_some_and(|(_, yes)| *yes);
                    if admitted {
                        self.count.fetch_sub(1, Ordering::AcqRel);
                        self.position = self.current_position();
                        self.state = TransportState::Stopped;
                        self.bump();
                        self.output.finish_tap();
                        self.cancel_exports(false, Instant::now() + Duration::from_secs(1));
                        self.log(Level::Info, "audio.sessionEnded", json!({}), None);
                    }
                }
                None
            }
            (
                Source::Session(session),
                ConnectionEvent::Event(Event::Message(request @ Envelope::Request { .. })),
            ) => {
                self.request(session, request);
                None
            }
            (
                Source::Guardian,
                ConnectionEvent::Event(Event::Message(Envelope::Request { id, method, .. })),
            ) => {
                if let Envelope::Error { error, .. } =
                    envelope::unknown_request(id.clone(), &method, "audio")
                {
                    self.sent(
                        Link::Guardian,
                        self.guardian
                            .sender()
                            .send_error(id, error, SendWait::NoWait),
                    );
                }
                None
            }
            _ => None,
        }
    }
    fn request(&mut self, session: u64, request: Envelope) {
        let Envelope::Request { id, method, params } = request else {
            return;
        };
        match method.as_str() {
            ENGINE_LOAD_PROJECT => {
                let load: LoadProject = decode(params);
                self.pending_loads += 1;
                let _ = self.loader.send(loader::Work::Load { session, id, load });
            }
            TRANSPORT_COMMAND => self.transport(session, id, decode(params)),
            EXPORT_RUN => self.export(session, id, decode(params)),
            TASK_CANCEL => {
                let cancel: TaskCancel = decode(params);
                let accepted = self.exports.get(&cancel.task_id).is_some_and(|j| {
                    j.status
                        .compare_exchange(
                            export::RUNNING,
                            export::CANCELLED,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                });
                self.reply::<TaskCancelMethod>(session, id, &TaskCancelResult { accepted });
                if accepted
                    && self
                        .exports
                        .get(&cancel.task_id)
                        .is_some_and(|j| j.thread.is_none())
                {
                    let job = self.exports.remove(&cancel.task_id).expect("waiting job");
                    export::remove_temp(&job.request.temp_path, &self.log);
                    self.log(
                        Level::Info,
                        "export.ended",
                        json!({"taskId":cancel.task_id,"outcome":"cancelled"}),
                        None,
                    );
                    self.notice::<ExportFinishedMethod>(&ExportFinished {
                        task_id: cancel.task_id,
                        outcome: Outcome::Cancelled,
                        error: None,
                    });
                }
            }
            ENGINE_COUNTERS => self.reply::<EngineCountersMethod>(session, id, &self.counters()),
            ENGINE_DESCRIBE => self.reply::<EngineDescribeMethod>(
                session,
                id,
                &EngineDescription {
                    epoch: self.epoch,
                    loaded_revision: self.project.as_ref().map_or(0, |p| p.revision),
                    transport: self.changed(),
                    exports: self
                        .exports
                        .values()
                        .map(|j| ExportProgress {
                            task_id: j.request.task_id.clone(),
                            rendered_frames: j.progress,
                            total_frames: (j.request.range_frames.end_frame
                                - j.request.range_frames.start_frame)
                                as u64,
                        })
                        .collect(),
                    counters: self.counters(),
                },
            ),
            _ => {
                if let Some(s) = self.sessions.get(&session)
                    && let Envelope::Error { error, .. } =
                        envelope::unknown_request(id.clone(), &method, "audio")
                {
                    self.sent(
                        Link::Session(s),
                        s.connection
                            .sender()
                            .send_error(id, error, SendWait::NoWait),
                    );
                }
            }
        }
    }
    fn transport(&mut self, session: u64, id: Id, command: TransportCommand) {
        if command.op == TransportOp::Play && self.output_kind.is_device() {
            self.apply_loss();
            if !self.output_open || self.shared.failure.load(Ordering::Acquire) != 0 {
                match self.output.open() {
                    control::Opening::Failed { step, hresult } => {
                        self.error(session,id,app_error(ErrorCode::AudioOutputOpenFailed,json!({"step":step,"hresult":utai_audio_device::hresult_text(hresult)}),"An output stream could not be opened."));
                        return;
                    }
                    control::Opening::Opened(spec) => {
                        self.position = self.current_position();
                        {
                            let mut render = self.render.lock().unwrap();
                            self.generation = next_generation(self.generation);
                            self.shared.publish_transport(
                                self.generation,
                                self.state == TransportState::Playing,
                            );
                            render.generation = self.generation;
                            render.start = self.position;
                            render.playing = self.state == TransportState::Playing;
                            render.output = Some(spec);
                            render.source_rate = self.rate;
                        }
                        self.output_open = true;
                        log_converter(&self.log, self.rate, spec);
                    }
                }
            }
        }
        let accepted = match command.op {
            TransportOp::Seek => command.frame.is_some_and(|f| f >= 0),
            TransportOp::SetLoop => command
                .r#loop
                .as_ref()
                .is_some_and(|r| !r.enabled || r.start_frame >= 0 && r.start_frame < r.end_frame),
            _ => true,
        };
        // A tap start relaunches the real-time thread; if that fails, the Play changes nothing.
        if accepted
            && command.op == TransportOp::Play
            && (!self.output_open
                || self.shared.failure.load(Ordering::Acquire) != 0
                || !self.output.start_tap(self.rate))
        {
            self.error(
                session,
                id,
                app_error(
                    ErrorCode::AudioOutputUnavailable,
                    json!({}),
                    "No output stream is available.",
                ),
            );
            return;
        }
        if accepted {
            self.position = self.current_position();
            match command.op {
                TransportOp::Play => {
                    self.play_start = self.position;
                    self.state = TransportState::Playing;
                    self.bump();
                }
                TransportOp::Pause => {
                    self.state = TransportState::Paused;
                    self.bump();
                    self.output.finish_tap();
                }
                TransportOp::Stop => {
                    self.state = TransportState::Stopped;
                    self.position = self.play_start;
                    self.bump();
                    self.output.finish_tap();
                }
                TransportOp::Seek => {
                    self.position = command.frame.expect("accepted seek");
                    self.bump();
                }
                TransportOp::SetLoop => {
                    if self.state == TransportState::Playing {
                        self.bump_loop(command.r#loop);
                    } else {
                        self.render.lock().unwrap().loop_range = command.r#loop;
                    }
                }
            }
            self.seq = command.seq;
        }
        self.reply::<TransportCommandMethod>(
            session,
            id,
            &TransportResult {
                seq: command.seq,
                accepted,
                state: self.state.clone(),
            },
        );
        if accepted {
            let mut changed = self.changed();
            changed.frame = self.position;
            #[cfg(feature = "leak-samples")]
            let changed = crate::leak::with_samples(self.project.as_deref(), changed);
            self.notice::<TransportStateChangedMethod>(&changed);
        }
    }
    fn export(&mut self, session: u64, id: Id, run: ExportRun) {
        if self.exports.contains_key(&run.task_id) {
            self.reply::<ExportRunMethod>(session, id, &TaskCancelResult { accepted: false });
            return;
        }
        let refusal = (|| -> Result<(), Box<ErrorObject>> {
            if self.project.is_none() && self.pending_loads == 0 {
                return Err(Box::new(export::no_project()));
            }
            let format = export::format(&run)?;
            let range = &run.range_frames;
            if range.start_frame < 0 || range.start_frame >= range.end_frame {
                return Err(Box::new(app_error(
                    ErrorCode::ExportRangeEmpty,
                    json!({}),
                    "The export range is empty.",
                )));
            }
            let spec = utai_audio_wav::Spec {
                sample_rate: self.rate,
                channels: rt::CHANNELS as u16,
                format,
            };
            if utai_audio_wav::file_size((range.end_frame - range.start_frame) as u64, spec)
                .is_err()
            {
                return Err(Box::new(app_error(
                    ErrorCode::ExportTooLarge,
                    json!({"limit_bytes":utai_audio_wav::RIFF_LIMIT}),
                    "The requested file exceeds the RIFF size limit.",
                )));
            }
            Ok(())
        })();
        if let Err(e) = refusal {
            self.error(session, id, *e);
            return;
        }
        let accepted = self.exports.len() < export::EXPORT_LIMIT;
        self.reply::<ExportRunMethod>(session, id, &TaskCancelResult { accepted });
        if !accepted {
            return;
        }
        self.log(
            Level::Info,
            "export.started",
            json!({"taskId":run.task_id}),
            None,
        );
        let task = run.task_id.clone();
        self.next_export += 1;
        let serial = self.next_export;
        self.exports.insert(
            task.clone(),
            export::Job {
                serial,
                request: run,
                status: Arc::new(AtomicU8::new(export::RUNNING)),
                progress: 0,
                terminal: Arc::new(Mutex::new(None)),
                thread: None,
            },
        );
        let _ = self.loader.send(loader::Work::Export { task, serial });
    }
    fn counters(&self) -> Counters {
        Counters {
            underruns: self.shared.underruns.load(Ordering::Relaxed),
            starvation: self.shared.device.starvation.load(Ordering::Relaxed),
            clock_discontinuities: 0,
            rebuilds_by_reason: BTreeMap::new(),
            pool_bytes: 0,
            read_ahead_fill_frames: 0,
            callback_us: CallbackUs {
                p50: 0.0,
                p99: 0.0,
                max: 0.0,
            },
        }
    }
    fn cancel_exports(&mut self, notify: bool, deadline: Instant) {
        // Every job is marked before any wait.
        let jobs: Vec<_> = std::mem::take(&mut self.exports)
            .into_iter()
            .map(|(task, job)| {
                let cancelled = export::cancel_for_cleanup(&job.status);
                (task, job, cancelled)
            })
            .collect();
        for (task, mut job, cancelled) in jobs {
            let finished = if cancelled {
                export::remove_temp_until(&job.request.temp_path, &self.log, deadline);
                // Cancellation won, so the worker never commits: cancelled is the outcome
                // even when the worker is still running at the deadline.
                terminal_until(&mut job, deadline).unwrap_or(ExportFinished {
                    task_id: task,
                    outcome: Outcome::Cancelled,
                    error: None,
                })
            } else {
                // A committing worker may still rename for up to its retry bound: never call it
                // cancelled; wait past the deadline, then call it failed if it is still running.
                terminal_until(&mut job, deadline + export::COMMIT_GRACE).unwrap_or_else(|| {
                    let error = export::commit_unfinished();
                    self.log(
                        Level::Warn,
                        "export.commitUnfinished",
                        json!({"taskId":task,"graceMs":export::COMMIT_GRACE.as_millis() as u64}),
                        Some(&error.code),
                    );
                    ExportFinished {
                        task_id: task,
                        outcome: Outcome::Failed,
                        error: Some(error),
                    }
                })
            };
            self.log(
                Level::Info,
                "export.ended",
                json!({"taskId":finished.task_id,"outcome":finished.outcome}),
                finished.error.as_ref().map(|e| e.code.as_str()),
            );
            if notify {
                if finished.outcome == Outcome::Completed {
                    let total = (job.request.range_frames.end_frame
                        - job.request.range_frames.start_frame)
                        as u64;
                    self.notice::<ExportProgressMethod>(&ExportProgress {
                        task_id: finished.task_id.clone(),
                        rendered_frames: total,
                        total_frames: total,
                    });
                }
                self.notice::<ExportFinishedMethod>(&finished);
            }
        }
    }
    fn cleanup(&mut self, _code: i32, limit: Duration, done: bool) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        let deadline = Instant::now() + limit;
        self.accept.stop.store(true, Ordering::Release);
        self.closer.close();
        self.position = self.current_position();
        self.state = TransportState::Stopped;
        self.bump();
        // Before the exports, under its own limit; control's shutdown finishes it as a fallback.
        self.output.finish_tap_within(TAP_FINISH_LIMIT);
        self.cancel_exports(true, deadline);
        self.output.shutdown_until(deadline);
        self.accept.registry.seal();
        let connections = self.accept.registry.sessions();
        for c in connections {
            let fallback = c.clone();
            // A short drain even past the deadline, as session.done gets one: the terminal
            // notice of a committing export may have been queued after the deadline.
            let drain = Duration::from_millis(500)
                .min(deadline.saturating_duration_since(Instant::now()))
                .max(SESSION_DRAIN_MIN);
            let until = deadline.max(Instant::now() + drain);
            if let Ok(t) = thread::Builder::new()
                .name("audio close".into())
                .spawn(move || unwind::outer(|| c.close(drain)))
            {
                join_until(t, until);
            } else {
                fallback.close(drain);
            }
        }
        self.sessions.clear();
        if done {
            self.sent(
                Link::Guardian,
                self.guardian
                    .sender()
                    .send_notification::<SessionDoneMethod>(&Empty {}, SendWait::NoWait),
            );
        }
        self.guardian.close(
            Duration::from_secs(1)
                .min(deadline.saturating_duration_since(Instant::now()))
                .max(if done {
                    Duration::from_millis(200)
                } else {
                    Duration::ZERO
                }),
        );
    }
}
struct LossDecision {
    frame: i64,
    hold: Option<Hold>,
}
fn loss_decision(
    state: &TransportState,
    published: i64,
    failure: u32,
    output_open: bool,
) -> Option<LossDecision> {
    if failure == 0 || !output_open {
        return None;
    }
    Some(LossDecision {
        frame: published,
        hold: (*state == TransportState::Playing).then(|| Hold {
            error: app_error(
                ErrorCode::AudioOutputLost,
                json!({"hresult":utai_audio_device::hresult_text(failure)}),
                "The output stream failed while it was in use.",
            ),
            progress: None,
        }),
    })
}
fn log_converter(log: &Logger, source_rate: u32, output: render::StreamSpec) {
    let (fe, fd) = convert::ratio(source_rate, output.rate);
    let bypass = fe == fd;
    let length = if bypass { 0 } else { convert::sinc_len(fe, fd) };
    let trim = if bypass {
        0
    } else {
        convert::trim(fe, fd, length)
    };
    let (fill, clamped) = convert::fill_target(output.buffer_frames, output.rate);
    write_log(
        log,
        Level::Info,
        "render.converter",
        json!({"sourceRateHz":source_rate,"outputRateHz":output.rate,"channels":output.channels,"channelMask":format!("0x{:08X}",output.mask),"kind":if bypass { "bypass" } else { "sinc" },"sincLength":length,"trimFrames":trim,"fillTargetFrames":fill,"fillTargetClamped":clamped}),
        None,
    );
}
fn decode<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("connection-validated parameters")
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

fn next_generation(current: u64) -> u64 {
    (current.wrapping_add(1) & (u64::MAX >> 1)).max(1)
}

/// Waits until a worker has recorded its terminal or ended, or until `until`, then joins a finished
/// worker and detaches any other. The terminal is recorded before the worker's last send, which
/// may still wait for room in the dispatcher input.
fn terminal_until(job: &mut export::Job, until: Instant) -> Option<ExportFinished> {
    loop {
        let terminal = job.terminal.lock().unwrap().clone();
        let ended = job.thread.as_ref().is_none_or(|t| t.is_finished());
        if terminal.is_some() || ended || Instant::now() >= until {
            if let Some(t) = job.thread.take()
                && t.is_finished()
            {
                let _ = t.join();
            }
            return terminal.or_else(|| job.terminal.lock().unwrap().clone());
        }
        thread::sleep(Duration::from_millis(2));
    }
}

pub(crate) fn join_until<T>(thread: thread::JoinHandle<T>, deadline: Instant) {
    while !thread.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    if thread.is_finished() {
        let _ = thread.join();
    }
}
