// SPDX-License-Identifier: GPL-3.0-or-later
//! Core without its loop: the test hands it each event, reads all that core sends, and sets its clock. So no test waits
//! for a time, and each order of events is the one that the test wants.
use super::*;
use utai_ipc::{ConnectionOptions, EndReason, MemoryTransport};

const WINDOW: u64 = 1;
/// The process that the audio of the test is.
pub(super) const AUDIO_PID: u32 = 4711;

/// A connection of core and its other end.
struct Wire {
    core: Arc<Connection>,
    peer: Connection,
    /// How many frames of core the test has seen.
    seen: u64,
}
impl Wire {
    /// A link that is ready. On a busy machine a handshake can take longer than its two ends allow. No test here is about
    /// that, so the next link has to do then.
    fn new(run: &RunId, role: &str) -> Self {
        let until = Instant::now() + DEADLINE;
        'link: loop {
            let mut wire = Self::begin(run, role);
            for end in [&*wire.core, &wire.peer] {
                let event = end.next_event(Some(until)).unwrap();
                if !matches!(event, ConnectionEvent::Ready(_)) {
                    assert!(Instant::now() < until, "{event:?}");
                    continue 'link;
                }
            }
            wire.seen = wire.core.counters().queued_frames;
            return wire;
        }
    }
    fn begin(run: &RunId, role: &str) -> Self {
        let hello = |role: &str| Hello {
            role: Role(role.into()),
            ..platform::hello(role).unwrap()
        };
        let (near, far) = MemoryTransport::pair();
        let options = ConnectionOptions::default;
        let accept = |_: &Hello, _| Ok(());
        let run = run.clone();
        let peer = Connection::server(
            far,
            hello(role),
            [],
            Some("core"),
            run.clone(),
            accept,
            options(),
        )
        .unwrap();
        let core = Connection::client(near, hello("core"), [], Some(role), Some(run), options());
        let core = Arc::new(core.unwrap());
        Self {
            core,
            peer,
            seen: 0,
        }
    }
    /// What core has sent since the last call.
    fn sent(&mut self) -> Vec<Envelope> {
        let all = self.core.counters().queued_frames;
        let next = || match self.peer.next_event(Some(Instant::now() + DEADLINE)) {
            Some(ConnectionEvent::Event(Event::Message(message))) => message,
            other => panic!("{other:?}"),
        };
        let sent = (self.seen..all).map(|_| next()).collect();
        self.seen = all;
        sent
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        self.core.close(Duration::ZERO);
        self.peer.close(Duration::ZERO);
    }
}

fn event(message: Envelope) -> ConnectionEvent {
    ConnectionEvent::Event(Event::Message(message))
}
fn notification<M: Method>(params: &M::Params) -> ConnectionEvent {
    event(Envelope::Notification {
        method: M::NAME.into(),
        params: json!(params),
    })
}

/// A core that has just started.
fn begun(
    guardian: Arc<Connection>,
    journal: mpsc::Sender<Job>,
    settings: Settings,
    records: Records,
    listener_closer: PipeCloser,
    log: Arc<Logger>,
) -> Core {
    Core {
        diag: false,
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
        count: Arc::default(),
        document: State::Opening(Default::default()),
        document_number: 0,
        journal,
        ending: None,
        settings,
        jobs: TaskTable::default(),
        exports: BTreeMap::new(),
        records,
        line: Line::default(),
        pending: BTreeMap::new(),
        forwarded: 0,
        logs: mpsc::sync_channel(1).0,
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
        accept_control: Arc::default(),
        audio_control: Arc::default(),
        listener_closer,
        log,
    }
}

/// What audio gets from core, in the words of [`Running::asked_of_audio`], with the id of the request.
pub(super) type Asked = (Id, String);

pub(super) struct Alone {
    pub core: Core,
    /// The time since the start of core.
    time: Duration,
    audio: Wire,
    window: Wire,
    guardian: Wire,
    /// The requests of the window, by their ids.
    ops: Vec<TransportOp>,
    /// How many ids of requests its connection knows.
    ids: usize,
    run: RunId,
    inputs: mpsc::Receiver<Input>,
    _jobs: mpsc::Receiver<Job>,
    root: Root,
}
impl Alone {
    /// A core that has just started. It has opened the document that these commands made, and a window.
    pub fn new(commands: &[DocCommand]) -> Self {
        let run = RunId::generate().unwrap();
        let root = Root::new();
        let log_dir = root.0.join("logs");
        let log = Logger::new(&log_dir, "core", "core", run.as_str());
        let log = Arc::new(log.unwrap());
        let (send, inputs) = mpsc::sync_channel(256);
        let (journal, jobs) = mpsc::channel();
        let files = records::Files::new(root.0.clone(), log_dir, run.as_str(), log.clone());
        let listener = PipeListener::new(PipeName::new(&run, PipeSuffix::Core), "core", None);
        let wire = |role| Wire::new(&run, role);
        let (guardian, audio, window) = (wire("guardian"), wire("audio"), wire("shell"));
        let core = begun(
            guardian.core.clone(),
            journal,
            Settings::new(root.0.clone(), log.clone()),
            Records::start(files, send).unwrap(),
            listener.unwrap().closer(),
            log,
        );
        let mut alone = Self {
            core,
            time: Duration::ZERO,
            audio,
            window,
            guardian,
            ops: vec![],
            ids: 0,
            run,
            inputs,
            _jobs: jobs,
            root,
        };
        alone.begins(Arc::new(made_by(commands)));
        assert_eq!(alone.told()[0], "down");
        alone
    }
    /// Another core with this document takes the place of this one, with the same links and files.
    pub fn again(self, document: Arc<Document>) -> Self {
        let Core {
            guardian,
            journal,
            settings,
            records,
            listener_closer,
            log,
            ..
        } = self.core;
        let core = begun(guardian, journal, settings, records, listener_closer, log);
        let time = Duration::ZERO;
        let mut alone = Self { core, time, ..self };
        alone.begins(document);
        alone
    }
    fn begins(&mut self, document: Arc<Document>) {
        self.core.opened(Ok(document), None, false);
        self.begins_a_session();
    }
    /// The clock of core stands between two events.
    fn event(&mut self, source: Source, event: ConnectionEvent) {
        self.core.started = Instant::now() - self.time;
        assert_eq!(self.core.event(source, event), None);
    }
    /// So much time goes by, and core looks at what is due.
    pub fn pass(&mut self, time: Duration) {
        self.time += time;
        self.core.started = Instant::now() - self.time;
        for pending in self.core.pending.values_mut() {
            pending.at -= time;
        }
        self.core.tick();
    }
    /// Returns what the new window hears. It takes the place of the one before.
    pub fn opens_a_window(&mut self) -> Vec<String> {
        if self.core.sessions.contains_key(&WINDOW) {
            self.window_ends();
        }
        if self.window.core.is_closed() {
            self.window = Wire::new(&self.run, "shell");
            self.ids = self.ops.len();
        }
        self.begins_a_session();
        self.told()
    }
    fn begins_a_session(&mut self) {
        let hello = Hello {
            role: Role("shell".into()),
            ..platform::hello("shell").unwrap()
        };
        let session = Session {
            connection: self.window.core.clone(),
            metadata: Arc::new(Mutex::new(Some((hello.clone(), true)))),
            ready: false,
            role: String::new(),
            pid: 0,
            dropped: 0,
            last_drop_log: None,
            last_error_log: None,
            send_errors: 0,
            requests: BTreeMap::new(),
        };
        self.core.sessions.insert(WINDOW, session);
        let ready = utai_ipc::Ready {
            peer: PeerHello::Client(hello),
            negotiated: self.window.core.wait_ready(None).unwrap().negotiated,
            peer_process_id: None,
        };
        self.event(Source::Session(WINDOW), ConnectionEvent::Ready(ready));
    }
    pub fn window_ends(&mut self) {
        let reason = ConnectionEvent::Ended(EndReason::LocalClose);
        self.event(Source::Session(WINDOW), reason);
    }
    /// The journal gives this document after an opening, in the place of the one before if it is `new`.
    pub fn opens(&mut self, document: Arc<Document>, new: bool) {
        self.begins_to_open();
        self.core.opened(Ok(document), None, new);
    }
    pub fn begins_to_open(&mut self) {
        self.core.document = State::Opening(Default::default());
    }
    /// Somebody who does not wait for the answer asks for an export.
    pub fn exports(&mut self) {
        self.exports_for(0, Duration::ZERO);
    }
    /// The window does, and has waited so long already.
    pub fn window_exports(&mut self, waited: Duration) {
        self.exports_for(WINDOW, waited);
    }
    fn exports_for(&mut self, session: u64, waited: Duration) {
        let State::Open(open) = &self.core.document else {
            panic!("no document");
        };
        let document = open.document().clone();
        let asker = Asker {
            session,
            id: Id::Number(0),
        };
        let request = ExportStart {
            output_path: self.root.0.join("out.wav").to_string_lossy().into(),
            format: ExportFormat::Wav,
            bit_depth: 24,
            sample_format: SampleFormat::Int,
            range_frames: None,
            include_metronome: false,
        };
        let export = Export {
            asker,
            at: Instant::now().checked_sub(waited).unwrap(),
            request,
        };
        self.core.ask_audio(Waiting::Export(export, document));
    }
    /// What a thread of core says next. The test hands it to core.
    pub fn next_input(&self) -> Input {
        self.inputs.recv_timeout(DEADLINE).unwrap()
    }
    /// The record of the export is on the disk.
    pub fn export_is_recorded(&mut self) {
        let Input::Record(answer) = self.next_input() else {
            panic!("not of the records");
        };
        assert!(matches!(*answer, records::Answer::Begun(_, Ok(()))));
        self.core.record_answer(*answer);
    }
    /// A command that nobody waits for is on the disk.
    pub fn records(&mut self, command: DocCommand) {
        let State::Open(open) = &mut self.core.document else {
            panic!("no document");
        };
        let asker = Asker {
            session: 0,
            id: Id::Number(0),
        };
        let request = DocApply {
            client_seq: 0,
            command,
        };
        let job = open.apply(asker, request, &mut platform::uuid).unwrap();
        assert!(job.is_some());
        self.core.recorded(None);
    }
    /// The window asks for this. What it hears then names the op.
    pub fn asks(&mut self, op: TransportOp) {
        let frame = (op == TransportOp::Seek).then_some(5);
        self.asks_with(op, frame, None);
    }
    pub fn asks_with(&mut self, op: TransportOp, frame: Option<i64>, stops: Option<u32>) {
        let command = TransportCommand {
            seq: 0,
            frame,
            op: op.clone(),
            r#loop: None,
            stops,
        };
        if self.ops.len() == self.ids {
            // The connection of core answers only what came through it. The way takes time, so many go it at once.
            let ids = self.ids..self.ids + 64;
            for id in ids.clone() {
                let id = Id::Number(id as i64);
                let sender = self.window.peer.sender();
                sender
                    .send_request::<TransportCommandMethod>(id, &command, SendWait::NoWait)
                    .unwrap();
            }
            for _ in ids {
                let until = Some(Instant::now() + DEADLINE);
                self.window.core.next_event(until).unwrap();
            }
            self.ids += 64;
        }
        let request = Envelope::Request {
            id: Id::Number(self.ops.len() as i64),
            method: TRANSPORT_COMMAND.into(),
            params: json!(command),
        };
        self.ops.push(op);
        self.event(Source::Session(WINDOW), event(request));
    }
    /// The window asks for the sound that stays off. The answer has an id that is no number, and `StartAgain` names it.
    pub fn asks_to_start_again(&mut self) {
        let id = Id::String(platform::uuid());
        let sender = self.window.peer.sender();
        sender
            .send_request::<EngineStartAgainMethod>(id, &Empty {}, SendWait::NoWait)
            .unwrap();
        let until = Some(Instant::now() + DEADLINE);
        let request = self.window.core.next_event(until).unwrap();
        self.event(Source::Session(WINDOW), request);
    }
    /// The guardian answers the first request of core for another start of audio, and has got no other since.
    pub fn guardian_starts_audio(&mut self, answer: Result<(), ErrorObject>) {
        let sent = self.guardian.sent();
        let [Envelope::Request { id, method, params }] = &sent[..] else {
            panic!("{sent:?}");
        };
        let start = json!({"instance":"audio"});
        assert_eq!((method.as_str(), params), (PROC_START_AGAIN, &start));
        let id = id.clone();
        let answer = match answer {
            Ok(()) => Envelope::Response {
                id,
                result: json!({}),
            },
            Err(error) => Envelope::Error {
                id: Some(id),
                error: RpcError::application(error),
            },
        };
        self.event(Source::Guardian, event(answer));
    }
    /// The guardian tells core so many Stops of the report window, because no audio process took the last one. Returns
    /// whether that was news to core.
    pub fn guardian_counts_a_stop(&mut self, stops: u32) -> bool {
        let sender = self.guardian.peer.sender();
        let id = sender.allocate_request_id().unwrap();
        let request = StopAll { stops };
        sender
            .send_request::<TransportStopAllMethod>(id, &request, SendWait::NoWait)
            .unwrap();
        let until = Some(Instant::now() + DEADLINE);
        let request = self.guardian.core.next_event(until).unwrap();
        self.event(Source::Guardian, request);
        let sent = self.guardian.sent();
        let [answer @ Envelope::Response { .. }] = &sent[..] else {
            panic!("{sent:?}");
        };
        let said = envelope::typed_result::<TransportStopAllMethod>(answer, "guardian");
        said.unwrap().stopped
    }
    /// The fields of the lines that core has written of this event.
    pub fn logged(&self, event: &str) -> Vec<Value> {
        self.root.logged(event)
    }
    /// The whole lines.
    pub fn lines_of(&self, event: &str) -> Vec<Value> {
        self.root.lines_of(event)
    }
    /// What the window has heard since the last call, without news of the document.
    pub fn told(&mut self) -> Vec<String> {
        let code = |error: Option<ErrorObject>| error.map_or(String::new(), |error| error.code);
        let op = |id: &Id| match id {
            Id::Number(id) => format!("{:?}", self.ops[*id as usize]),
            Id::String(_) => "StartAgain".into(),
        };
        let word = |message| match message {
            Envelope::Notification { method, params } => match method.as_str() {
                ENGINE_STATUS => {
                    let status: EngineStatus = decode(params);
                    let state = json!(status.state);
                    format!("{} {}", state.as_str().unwrap(), code(status.error))
                }
                TRANSPORT_STATE_CHANGED => {
                    let changed: TransportChanged = decode(params);
                    let state = json!(changed.state);
                    format!("{} at {}", state.as_str().unwrap(), changed.frame)
                }
                DOC_CHANGED => String::new(),
                other => panic!("{other}"),
            },
            Envelope::Response {
                id: id @ Id::String(_),
                ..
            } => format!("{}: accepted", op(&id)),
            Envelope::Response { id, result } => {
                let result: TransportResult = decode(result);
                let answer = if result.accepted {
                    "accepted"
                } else {
                    "refused"
                };
                format!("{}: {answer} {:?}", op(&id), result.state)
            }
            Envelope::Error {
                id: Some(id),
                error,
            } => format!("{}: {}", op(&id), error.data.code),
            other => panic!("{other:?}"),
        };
        let words = self.window.sent().into_iter().map(word);
        let words = words.map(|word| word.trim_end().to_owned());
        words.filter(|word| !word.is_empty()).collect()
    }
    /// What audio has got since the last call.
    pub fn asked(&mut self) -> Vec<Asked> {
        let word = |message| {
            let Envelope::Request { id, method, params } = message else {
                panic!("{message:?}");
            };
            let word = match method.as_str() {
                ENGINE_DESCRIBE => "describe".to_owned(),
                ENGINE_LOAD_PROJECT => format!("load {}", params["revision"]),
                EXPORT_RUN => format!("export {}", params["revision"]),
                TRANSPORT_COMMAND => {
                    let command: TransportCommand = decode(params);
                    let frame = command.frame.map(|frame| format!(" {frame}"));
                    format!("{:?}{}", command.op, frame.unwrap_or_default())
                }
                other => panic!("{other}"),
            };
            (id, word)
        };
        self.audio.sent().into_iter().map(word).collect()
    }
    /// The same without the ids.
    pub fn asked_for(&mut self) -> Vec<String> {
        self.asked().into_iter().map(|(_, word)| word).collect()
    }
    /// A link to audio is there, and audio says this of itself.
    pub fn links(&mut self, state: TransportState, frame: i64, epoch: u32) {
        let mut said = audio::told(0, state, json!([])).unwrap();
        said.epoch = epoch;
        said.transport.epoch = epoch;
        said.transport.frame = frame;
        said.transport.seq = self.core.transport_seq;
        self.links_and_says(said);
    }
    pub fn links_and_says(&mut self, said: EngineDescription) {
        self.links_in_silence();
        let asked = self.asked();
        let [(id, word)] = &asked[..] else {
            panic!("{asked:?}");
        };
        assert_eq!(word, "describe");
        self.answers::<EngineDescribeMethod>(id.clone(), &said);
    }
    pub fn links_in_silence(&mut self) {
        if self.audio.core.is_closed() {
            self.audio = Wire::new(&self.run, "audio");
        }
        self.core.started = Instant::now() - self.time;
        let link = self.audio.core.clone();
        self.core.audio_linked(link, Some(AUDIO_PID));
    }
    pub fn answers<M: Method>(&mut self, id: Id, result: &M::Result) {
        let result = json!(result);
        self.event(Source::Audio, event(Envelope::Response { id, result }));
    }
    pub fn audio_says<M: Method>(&mut self, params: &M::Params) {
        self.event(Source::Audio, notification::<M>(params));
    }
    /// These are for a test that reads the messages itself.
    pub fn hears_audio(&mut self, message: Envelope) {
        self.event(Source::Audio, event(message));
    }
    pub fn asks_audio(&mut self) -> Vec<Envelope> {
        self.audio.sent()
    }
    /// What the window has got since the last call, each with its number.
    pub fn window_hears(&mut self) -> impl Iterator<Item = (u64, Envelope)> {
        let first = self.window.seen;
        (first..).zip(self.window.sent())
    }
    /// The number that the next message to the window gets.
    pub fn next_to_window(&self) -> u64 {
        self.window.core.counters().queued_frames
    }
    pub fn has_let_audio_go(&self) -> bool {
        self.audio.core.is_closed()
    }
    pub fn link_ends(&mut self) {
        let reason = EndReason::PeerClosed(gone());
        self.event(Source::Audio, ConnectionEvent::Ended(reason));
    }
    pub fn guardian_says<M: Method>(&mut self, params: Value) {
        let params: M::Params = decode(params);
        self.event(Source::Guardian, notification::<M>(&params));
        self.guardian_has_heard_nothing();
    }
    pub fn guardian_has_heard_nothing(&mut self) {
        assert!(self.guardian.sent().is_empty());
    }
    /// The guardian tells the end of the process that had the link.
    pub fn audio_ended(&mut self, more: Value) {
        let mut ended =
            json!({"role":"audio","instance":"audio","pid":AUDIO_PID,"lastLogLines":[]});
        for (name, value) in more.as_object().unwrap() {
            ended[name] = value.clone();
        }
        self.guardian_says::<ProcEndedMethod>(ended);
    }
}
