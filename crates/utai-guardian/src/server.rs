// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    crash::Say,
    hang::{beat, between},
    interface::no_windows,
    report,
    runtime::{self, Record, Shared, call_error, error, io_error},
};
use serde_json::json;
use std::{
    io, mem,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_errors::ErrorCode;
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, PeerHello, RunId, SendWait,
    Sender, envelope,
    pipe::{PipeCloser, PipeListener, PipeName, PipeSuffix},
};
use utai_log::Level;
use utai_protocol::{constants::*, methods::*, types::*};
#[cfg(feature = "diag")]
use utai_supervise::TargetError;
use utai_supervise::{Beat, Job};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{
        Performance::QueryPerformanceFrequency,
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

pub struct Server {
    stop: Arc<AtomicBool>,
    closer: PipeCloser,
    listener: Option<JoinHandle<()>>,
    connections: Arc<Mutex<Vec<Arc<Link>>>>,
    shared: Arc<Shared>,
}
struct Link {
    connection: Arc<Connection>,
    reported: AtomicBool,
}
impl Link {
    fn report(&self, shared: &Shared) {
        if !self.connection.is_closed() || self.reported.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(ready) = self.connection.wait_ready(Some(Instant::now())) {
            let (role, pid) = match &ready.peer {
                PeerHello::Client(h) => (&h.role, h.pid),
                PeerHello::Server(h) => (&h.role, h.pid),
            };
            let mut fields = self.connection.link_report();
            fields["peer"] = json!(role);
            fields["peerPid"] = json!(pid);
            shared.log(
                Level::Info,
                "link.stats",
                "The link ended with its final traffic counts.",
                fields,
                None,
            );
        }
    }
}
/// The listener retries a failed accept after this delay, doubled on every further failure up to the maximum.
const ACCEPT_BACKOFF_MIN: Duration = Duration::from_millis(50);
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_secs(2);
/// A failure that repeats is logged when it starts and then at most this often, with its count.
const ACCEPT_REPORT_EVERY: Duration = Duration::from_secs(60);
/// The hello of this process, which is the guardian or its report window.
pub fn hello(role: &str, instance: &str) -> Result<Hello, ErrorObject> {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: This process's pseudo-handle requires no close.
    let current = unsafe { GetCurrentProcess() };
    // SAFETY: All outputs are live and the pseudo-handle refers to this process.
    if unsafe { GetProcessTimes(current, &mut start, &mut end, &mut kernel, &mut user) } == 0 {
        return Err(io_error("GetProcessTimes", io::Error::last_os_error()));
    }
    let mut frequency = 0;
    // SAFETY: Output points to a live i64. Supported Windows systems provide this counter.
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
        return Err(io_error(
            "QueryPerformanceFrequency",
            io::Error::last_os_error(),
        ));
    }
    Ok(Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role(role.into()),
        instance: instance.into(),
        pid: std::process::id(),
        process_start_time: (u64::from(start.dwHighDateTime) << 32
            | u64::from(start.dwLowDateTime))
        .to_string(),
        build_id: "guardian".into(),
        capabilities: vec![],
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: frequency,
    })
}

impl Server {
    pub fn start(run: &RunId, shared: Arc<Shared>, job: Arc<Job>) -> Result<Self, ErrorObject> {
        let local = hello(Role::GUARDIAN, "guardian")?;
        let mut listener =
            PipeListener::new(PipeName::new(run, PipeSuffix::Guardian), "guardian", None)?;
        let closer = listener.closer();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let connections = Arc::new(Mutex::new(Vec::new()));
        let accepted = connections.clone();
        let run = run.clone();
        let server_shared = shared.clone();
        let listener = thread::Builder::new()
            .name("guardian listener".into())
            .spawn(move || {
                let mut sessions: Vec<JoinHandle<()>> = Vec::new();
                let mut backoff = ACCEPT_BACKOFF_MIN;
                let mut failing: Option<(String, u64, Instant)> = None;
                while !stopping.load(Ordering::Acquire) {
                    let mut index = 0;
                    while index < sessions.len() {
                        if sessions[index].is_finished() {
                            let _ = sessions.swap_remove(index).join();
                        } else {
                            index += 1;
                        }
                    }
                    let outcome =
                        listener.accept(Some(Instant::now() + Duration::from_millis(100)));
                    if outcome.is_ok() {
                        backoff = ACCEPT_BACKOFF_MIN;
                        failing = None;
                    }
                    let stream = match outcome {
                        Ok(Some(stream)) => stream,
                        Ok(None) => continue,
                        Err(e) => {
                            if !stopping.load(Ordering::Acquire) {
                                let now = Instant::now();
                                let report = match &mut failing {
                                    Some((code, repeats, logged)) if *code == e.code => {
                                        *repeats += 1;
                                        if now.duration_since(*logged) >= ACCEPT_REPORT_EVERY {
                                            *logged = now;
                                            Some(*repeats)
                                        } else {
                                            None
                                        }
                                    }
                                    _ => {
                                        failing = Some((e.code.clone(), 1, now));
                                        Some(1)
                                    }
                                };
                                if let Some(repeats) = report {
                                    shared.log(
                                        Level::Warn,
                                        "listener.acceptFailed",
                                        "The pipe listener could not accept a connection.",
                                        json!({"error":e,"repeats":repeats}),
                                        Some(&e.code),
                                    );
                                }
                                thread::sleep(backoff);
                                backoff = (backoff * 2).min(ACCEPT_BACKOFF_MAX);
                            }
                            continue;
                        }
                    };
                    let admitted = Arc::new(Mutex::new(None));
                    let checked = admitted.clone();
                    let checking = shared.clone();
                    let check = move |hello: &Hello, peer: Option<u32>| {
                        let records = checking
                            .records
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        if peer == Some(hello.pid) {
                            if let Some(record) =
                                records.iter().find(|r| r.process.pid() == hello.pid)
                            {
                                let running = match record.process.is_running() {
                                    Ok(running) => running,
                                    Err(e) => {
                                        checking.failed_call(call_error(e));
                                        false
                                    }
                                };
                                if running
                                    && record.process.process_start_time()
                                        == hello.process_start_time
                                    && record.entry.role == hello.role
                                    && record.entry.instance == hello.instance
                                {
                                    record
                                        .state
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner)
                                        .active_sessions += 1;
                                    *checked.lock().unwrap_or_else(PoisonError::into_inner) =
                                        Some(record.clone());
                                    return Ok(());
                                }
                            } else if checking.diag && hello.role.0 == "test" {
                                return Ok(());
                            }
                        }
                        checking.log(
                            Level::Warn,
                            "session.refused",
                            "The guardian refused the peer identity.",
                            json!({"role":hello.role,"instance":hello.instance,"pid":hello.pid}),
                            Some(ErrorCode::GuardianPeerRefused.as_str()),
                        );
                        Err(error(
                            ErrorCode::GuardianPeerRefused,
                            json!({"role":hello.role,"pid":hello.pid}),
                            "The guardian refused the peer identity.",
                        ))
                    };
                    // Share the creation gate with the main thread's shutdown snapshot.
                    // Once stop is set and that snapshot has acquired this lock, no
                    // connection can become Ready without being in its retained list.
                    let mut registry = accepted.lock().unwrap_or_else(PoisonError::into_inner);
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let connection = match Connection::server(
                        stream,
                        local.clone(),
                        [],
                        None,
                        run.clone(),
                        check,
                        ConnectionOptions::default(),
                    ) {
                        Ok(c) => Arc::new(c),
                        Err(e) => {
                            shared.failed_call(e);
                            continue;
                        }
                    };
                    let link = Arc::new(Link {
                        connection: connection.clone(),
                        reported: AtomicBool::new(false),
                    });
                    registry.push(link.clone());
                    drop(registry);
                    let session_shared = shared.clone();
                    let session_job = job.clone();
                    let session_connections = accepted.clone();
                    let failed_connection = connection.clone();
                    let failed_admitted = admitted.clone();
                    let failed_link = link.clone();
                    let session = thread::Builder::new()
                        .name("guardian session".into())
                        .spawn(move || {
                            serve(
                                connection.clone(),
                                admitted,
                                session_shared.clone(),
                                session_job,
                            );
                            link.report(&session_shared);
                            session_connections
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .retain(|c| !Arc::ptr_eq(c, &link));
                        });
                    match session {
                        Ok(session) => sessions.push(session),
                        Err(e) => {
                            shared.failed_call(io_error("start session thread", e));
                            failed_connection.close(Duration::ZERO);
                            failed_link.report(&shared);
                            // close() has joined the reader, so no hello check can still admit.
                            if let Some(record) = failed_admitted
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .take()
                            {
                                let mut state =
                                    record.state.lock().unwrap_or_else(PoisonError::into_inner);
                                state.active_sessions -= 1;
                                record.changed.notify_all();
                            }
                            accepted
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .retain(|c| !Arc::ptr_eq(c, &failed_link));
                        }
                    }
                }
                for link in accepted
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
                {
                    link.connection.close(Duration::ZERO);
                    link.report(&shared);
                }
                for session in sessions {
                    let _ = session.join();
                }
            })
            .map_err(|e| io_error("start listener thread", e))?;
        Ok(Self {
            stop,
            closer,
            listener: Some(listener),
            connections,
            shared: server_shared,
        })
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.closer.close();
        for link in self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            link.connection.close(Duration::ZERO);
            link.report(&self.shared);
        }
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
        for link in self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            link.connection.close(Duration::ZERO);
            link.report(&self.shared);
        }
    }
}
fn serve(
    connection: Arc<Connection>,
    admitted: Arc<Mutex<Option<Arc<Record>>>>,
    shared: Arc<Shared>,
    job: Arc<Job>,
) {
    let sender = connection.sender();
    let mut told = Told::default();
    let say: Say<'_> = &|level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code);
    loop {
        match connection.next_event(None) {
            Some(ConnectionEvent::Ready(ready)) => {
                if let PeerHello::Client(hello) = &ready.peer
                    && let Some(record) = admitted
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_ref()
                {
                    told.frequency = hello.qpc_frequency;
                    // Before the loop hears of its readiness, so that a core then hears the state over it.
                    match record.entry.role.0.as_str() {
                        Role::AUDIO => shared.audio_linked(record, sender.clone()),
                        _ => record.linked(sender.clone()),
                    }
                    // A shell says itself when the user can see it.
                    if record.entry.role.0 == Role::SHELL {
                        shared.tell(runtime::Event::Linked(record.clone()));
                    } else {
                        record.ready(&shared);
                    }
                }
            }
            Some(ConnectionEvent::Event(Event::Message(
                message @ Envelope::Notification { .. },
            ))) => {
                if let Some(record) = admitted
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()
                {
                    match told.notified(record, &message, Instant::now(), say) {
                        Some(Word::Ready) => {
                            record.ready(&shared);
                            shared.tell(runtime::Event::Shown(record.clone()));
                        }
                        Some(Word::Goodbye) => record.said_goodbye(&shared),
                        Some(Word::Windows(windows)) => {
                            shared.tell(runtime::Event::Windows(record.clone(), windows));
                        }
                        Some(Word::Pressed(pressed)) => {
                            shared.tell(runtime::Event::Pressed(pressed));
                        }
                        None => {}
                    }
                }
            }
            Some(ConnectionEvent::Event(Event::Message(message @ Envelope::Request { .. }))) => {
                let admitted = admitted.lock().unwrap_or_else(PoisonError::into_inner);
                let record = admitted.clone();
                drop(admitted);
                answer(&sender, message, record.as_deref(), &shared, &job)
            }
            // The guardian asks nobody but audio and core, and nothing but this. Nothing follows from what core answers.
            Some(ConnectionEvent::Event(Event::Message(
                answer @ (Envelope::Response { .. } | Envelope::Error { .. }),
            ))) => {
                let said = envelope::typed_result::<TransportStopAllMethod>(&answer, "guardian");
                let stopped = said.is_ok_and(|said| said.stopped);
                if let Envelope::Response { id, .. } | Envelope::Error { id: Some(id), .. } = answer
                    && let Some(audio) = admitted
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_ref()
                        .filter(|record| record.entry.role.0 == Role::AUDIO)
                {
                    shared.tell(runtime::Event::StopAnswered(audio.clone(), id, stopped));
                }
            }
            Some(ConnectionEvent::Ended(reason)) => {
                if let Some(error) = reason.error() {
                    shared.log(
                        Level::Debug,
                        "session.ended",
                        "The session ended with an error.",
                        json!({"error":error}),
                        Some(&error.code),
                    );
                }
                break;
            }
            None => break,
            _ => {}
        }
    }
    if let Some(record) = admitted
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        told.ended(record, Instant::now(), say);
        let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.active_sessions -= 1;
        record.changed.notify_all();
    }
    // A refusal also produces Ended. Give its queued error response time to
    // leave before cancelling the writer, so the peer receives the coded refusal.
    connection.close(Duration::from_secs(1));
}
/// What the session of one child keeps between its messages.
#[derive(Default)]
struct Told {
    /// That of the clock in its messages.
    frequency: i64,
    /// A heartbeat could not be read. This is logged once for each session.
    invalid_beat: bool,
    /// The heartbeats of a shell since it said that it is ready, until its goodbye.
    beats: Option<Beats>,
}
struct Beats {
    count: u64,
    /// When the last one was sent, by the clock of the shell.
    last: Option<i64>,
    /// When the last one came or, before the first one, when the shell was ready.
    came: Instant,
    largest_gap: Duration,
}
/// What a child says that the supervision loop has to hear.
enum Word {
    /// A shell is ready.
    Ready,
    Goodbye,
    /// The windows of a shell that are open now.
    Windows(ShellWindows),
    /// The user has pressed a button of the report window.
    Pressed(ReportPressed),
}
impl Told {
    /// Keeps what a child tells about itself for the supervision loop, and logs what a shell reports. `now` is when the
    /// message came.
    fn notified(
        &mut self,
        record: &Record,
        message: &Envelope,
        now: Instant,
        say: Say<'_>,
    ) -> Option<Word> {
        let Envelope::Notification { method, params } = message else {
            return None;
        };
        let is_shell = record.entry.role.0 == Role::SHELL;
        let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
        if method == SESSION_DONE {
            drop(state);
            self.ended(record, now, say);
            return Some(Word::Goodbye);
        } else if method == SHELL_READY && is_shell {
            state.shown = true;
            self.beats.get_or_insert(Beats {
                count: 0,
                last: None,
                came: now,
                largest_gap: Duration::ZERO,
            });
            return Some(Word::Ready);
        } else if method == SHELL_WINDOWS && is_shell {
            drop(state);
            match envelope::typed_params::<ShellWindowsMethod>(message, "guardian") {
                Ok(windows) => return Some(Word::Windows(windows)),
                Err(error) => {
                    let mut fields = record.fields();
                    fields["error"] = json!(error);
                    say(
                        Level::Warn,
                        "session.windowsIgnored",
                        "The windows of the shell could not be read, so those that it told before count.",
                        fields,
                        Some(&error.code),
                    );
                }
            }
        } else if method == REPORT_PRESSED && record.entry.role.0 == Role::REPORT {
            drop(state);
            match envelope::typed_params::<ReportPressedMethod>(message, "guardian") {
                Ok(pressed) => return Some(Word::Pressed(pressed)),
                Err(error) => {
                    let mut fields = record.fields();
                    fields["error"] = json!(error);
                    say(
                        Level::Warn,
                        "report.pressIgnored",
                        "A press in the report window could not be read, so nothing comes of it.",
                        fields,
                        Some(&error.code),
                    );
                }
            }
        } else if [SHELL_PIN_CHECK, SHELL_REFUSED, SHELL_RENDERER_GONE].contains(&method.as_str())
            && is_shell
        {
            if let Ok(ErrorParams { error }) =
                envelope::typed_params::<ShellRefusedMethod>(message, "guardian")
            {
                state.refusal = Some(error);
            }
            drop(state);
            let mut fields = record.fields();
            fields["method"] = json!(method);
            fields["report"] = params.clone();
            // The shell writes a line of its own about each of these, with its level.
            say(
                Level::Info,
                "session.reported",
                "The shell reported something about itself.",
                fields,
                None,
            );
        } else if method == SESSION_HEARTBEAT {
            match envelope::typed_params::<SessionHeartbeatMethod>(message, "guardian") {
                // Any beat starts the silence again. A shell beats as soon as it is connected, so with these beats one
                // whose web engine never comes would never be judged.
                Ok(_) if is_shell && !state.ready => {}
                Ok(heartbeat) => {
                    state.beat = Some(beat(&heartbeat, self.frequency));
                    // A step that it announces gives the process time and the user nothing.
                    state.report_beat = Some(Beat::default());
                    if let Some(beats) = &mut self.beats {
                        let gap = match beats.last.replace(heartbeat.sent_qpc) {
                            Some(last) => between(last, heartbeat.sent_qpc, self.frequency),
                            None => Some(now.saturating_duration_since(beats.came)),
                        };
                        beats.count += 1;
                        beats.came = now;
                        beats.largest_gap = beats.largest_gap.max(gap.unwrap_or_default());
                    }
                }
                Err(error) if !mem::replace(&mut self.invalid_beat, true) => {
                    drop(state);
                    let mut fields = record.fields();
                    fields["error"] = json!(error);
                    say(
                        Level::Warn,
                        "session.heartbeatInvalid",
                        "A heartbeat of the child could not be read, so it does not count.",
                        fields,
                        Some(&error.code),
                    );
                }
                Err(_) => {}
            }
        }
        None
    }
    /// The child has said goodbye, or its session is over: whichever comes first ends the count of its heartbeats.
    fn ended(&mut self, record: &Record, now: Instant, say: Say<'_>) {
        let Some(beats) = self.beats.take() else {
            return;
        };
        let last_gap = now.saturating_duration_since(beats.came);
        let mut fields = record.fields();
        fields["count"] = json!(beats.count);
        fields["largestGapMs"] = json!(beats.largest_gap.max(last_gap).as_millis() as u64);
        say(
            Level::Info,
            "session.beats",
            "The shell said goodbye or its link ended; these were its heartbeats since it was ready.",
            fields,
            None,
        );
    }
}
/// No window was open in this run, so the user still waits for the one of this shell, and it may come up in front. The shell
/// has to deal with windows already, or Windows refuses it. A shell that starts again gets nothing: the user may be at work
/// in another program.
fn let_to_the_front(record: &Record, shared: &Shared) {
    let mut fields = record.fields();
    if let Err(error) = report::let_to_the_front(record.process.pid()) {
        fields["error"] = json!(call_error(error));
    }
    shared.log(
        Level::Info,
        "shell.toTheFront",
        "The first window of the shell may come to the front, unless Windows has refused it.",
        fields,
        None,
    );
}
/// `record`: that of the child that asks. A test client is none.
fn answer(
    sender: &Sender,
    message: Envelope,
    record: Option<&Record>,
    shared: &Arc<Shared>,
    job: &Job,
) {
    let Envelope::Request { id, method, .. } = &message else {
        return;
    };
    let role = record.map(|record| record.entry.role.0.as_str());
    let result = (|| {
        if method == PROC_START_AGAIN && role == Some(Role::CORE) {
            let ProcStartAgain { instance } =
                envelope::typed_params::<ProcStartAgainMethod>(&message, "core")
                    .map_err(utai_ipc::SendError::Error)?;
            // Only the loop knows whether there can be another process.
            let (sender, id, answering) = (sender.clone(), id.clone(), shared.clone());
            let answer = move |answer| {
                let sent = match answer {
                    Ok(()) => sender.send_response::<ProcStartAgainMethod>(
                        id.clone(),
                        &Empty {},
                        SendWait::NoWait,
                    ),
                    Err(error) => sender.send_error(
                        id.clone(),
                        utai_ipc::RpcError::application(error),
                        SendWait::NoWait,
                    ),
                };
                answered(&answering, PROC_START_AGAIN, &id, sent);
            };
            shared.tell(runtime::Event::StartAgain(instance, Box::new(answer)));
            return Ok(());
        }
        if method == SHELL_WINDOWS_BEFORE
            && role == Some(Role::SHELL)
            && let Some(record) = record
        {
            let before = record.windows_before.get_or_init(no_windows);
            if before.windows.is_empty() {
                let_to_the_front(record, shared);
            }
            return sender.send_response::<ShellWindowsBeforeMethod>(
                id.clone(),
                before,
                SendWait::NoWait,
            );
        }
        #[cfg(feature = "diag")]
        if shared.diag {
            if method == DIAG_JOB_MEMBERS {
                let result = job.members_with_skips().map(|snapshot| {
                    let result = job_members(snapshot);
                    for skip in &result.skipped {
                        let error = &skip.error;
                        shared.log(
                            Level::Warn,
                            "job.memberSkipped",
                            "A job member could not be queried.",
                            json!({"pid":skip.pid,"error":error}),
                            Some(&error.code),
                        );
                    }
                    result
                });
                return match result {
                    Ok(result) => sender.send_response::<DiagJobMembersMethod>(
                        id.clone(),
                        &result,
                        SendWait::NoWait,
                    ),
                    Err(e) => sender.send_error(
                        id.clone(),
                        utai_ipc::RpcError::application(call_error(e)),
                        SendWait::NoWait,
                    ),
                };
            }
            if method == DIAG_KILL {
                let request = match envelope::typed_params::<DiagKillMethod>(&message, "test") {
                    Ok(request) => request,
                    Err(error) => {
                        return sender.send_error(
                            id.clone(),
                            utai_ipc::RpcError::protocol(-32602, error),
                            SendWait::NoWait,
                        );
                    }
                };
                return match kill(shared, job, &request) {
                    Ok(()) => sender.send_response::<DiagKillMethod>(
                        id.clone(),
                        &Killed { killed: true },
                        SendWait::NoWait,
                    ),
                    Err(e) => sender.send_error(
                        id.clone(),
                        utai_ipc::RpcError::application(e),
                        SendWait::NoWait,
                    ),
                };
            }
            if method == DIAG_INJECT {
                return crate::inject::answer(sender, &message, shared);
            }
        }
        #[cfg(not(feature = "diag"))]
        let _ = job;
        if let Envelope::Error { error, .. } =
            envelope::unknown_request(id.clone(), method, "guardian")
        {
            return sender.send_error(id.clone(), error, SendWait::NoWait);
        }
        Ok(())
    })();
    answered(shared, method, id, result);
}
/// Logs an answer that could not be sent.
fn answered(
    shared: &Shared,
    method: &str,
    id: &utai_ipc::Id,
    sent: Result<(), utai_ipc::SendError>,
) {
    if let Err(error) = sent {
        let code = match &error {
            utai_ipc::SendError::Error(error) => Some(error.code.as_str()),
            _ => None,
        };
        shared.log(
            Level::Warn,
            "session.replyFailed",
            "A session reply could not be sent.",
            json!({"method":method,"id":id,"error":format!("{error:?}")}),
            code,
        );
    }
}
#[cfg(feature = "diag")]
fn job_members(snapshot: utai_supervise::MemberSnapshot) -> JobMembers {
    JobMembers {
        members: snapshot
            .members
            .into_iter()
            .map(|m| JobMember {
                pid: m.pid,
                process_start_time: m.process_start_time,
                in_our_job: m.in_our_job,
                in_any_job: m.in_any_job,
                image_name: m.image_name,
                private_bytes: m.private_bytes,
                errors: m.errors.into_iter().map(call_error).collect(),
            })
            .collect(),
        skipped: snapshot
            .skipped
            .into_iter()
            .map(|s| JobMemberSkip {
                pid: s.pid,
                error: call_error(s.error),
            })
            .collect(),
    }
}
#[cfg(feature = "diag")]
fn exit_code(text: &str) -> Option<u32> {
    if let Some(hex) = text.strip_prefix("0x") {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    } else {
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    }
}
#[cfg(feature = "diag")]
fn kill(shared: &Shared, job: &Job, request: &DiagKill) -> Result<(), ErrorObject> {
    let code = match request.exit_code.as_deref() {
        None => DIAG_KILL_DEFAULT_EXIT_CODE as u32,
        Some(text) => exit_code(text).ok_or_else(|| {
            error(
                ErrorCode::DiagExitCodeInvalid,
                json!({"exit_code":text}),
                "The diagnostic exit code is invalid.",
            )
        })?,
    };
    let records = shared
        .records
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(record) = records.iter().find(|r| r.process.pid() == request.pid) {
        if record.process.process_start_time() != request.process_start_time
            || !record.process.is_running().map_err(call_error)?
        {
            return Err(error(
                ErrorCode::DiagTargetMismatch,
                json!({"pid":request.pid}),
                "The diagnostic target identity differs.",
            ));
        }
        return record.process.terminate(code).map_err(call_error);
    }
    match job.terminate_member(request.pid, &request.process_start_time, code) {
        Ok(()) => Ok(()),
        Err(TargetError::Mismatch) => Err(error(
            ErrorCode::DiagTargetMismatch,
            json!({"pid":request.pid}),
            "The diagnostic target identity differs.",
        )),
        Err(TargetError::NotInJob) => Err(error(
            ErrorCode::DiagTargetNotInJob,
            json!({"pid":request.pid}),
            "The diagnostic target is outside the job.",
        )),
        Err(TargetError::Call(e)) => Err(call_error(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        crash::tests::{Folder, idle_child},
        hang::Watched,
        plan::Entry,
    };
    use serde_json::Value;
    use utai_supervise::Child;

    /// A child that does nothing. What it would tell comes from the test.
    struct Bench {
        _job: Job,
        _child: Child,
        entry: Entry,
        record: Arc<Record>,
        told: Told,
        /// The time by the clock of the guardian.
        now: Instant,
        /// What the loop would hear of the report window.
        presses: Vec<ReportPressed>,
        windows: Vec<ShellWindows>,
        // Dropped after the job, whose process works in it and has its output open.
        folder: Folder,
    }
    impl Bench {
        fn new(role: &str) -> Self {
            let folder = Folder::new();
            let job = Job::new().unwrap();
            let child = idle_child(&job, &folder, "idle");
            let entry = json!({"role": role, "instance": "idle", "exe": "idle.exe", "readyTimeoutMs": 120_000});
            let entry: Entry = serde_json::from_value(entry).unwrap();
            let record = Record::new(entry.clone(), child.process.clone(), None);
            Self {
                _job: job,
                _child: child,
                entry,
                record: Arc::new(record),
                told: Told {
                    frequency: 10_000_000,
                    ..Told::default()
                },
                now: Instant::now(),
                presses: Vec::new(),
                windows: Vec::new(),
                folder,
            }
        }
        fn pass(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }
        /// As the session does it.
        fn tell(&mut self, method: &str, params: Value) {
            let method = method.into();
            let message = Envelope::Notification { method, params };
            let say = self.folder.say();
            match (self.told).notified(&self.record, &message, self.now, &say) {
                Some(Word::Ready) => self.record.ready(&self.folder.shared()),
                Some(Word::Goodbye) => self.record.said_goodbye(&self.folder.shared()),
                Some(Word::Pressed(pressed)) => self.presses.push(pressed),
                Some(Word::Windows(windows)) => self.windows.push(windows),
                None => {}
            }
        }
        /// A heartbeat that was sent at this time of the child's clock.
        fn beat(&mut self, ms: i64) {
            let heartbeat = Heartbeat {
                seq: 1,
                sent_qpc: ms * 10_000,
                busy: None,
            };
            self.tell(SESSION_HEARTBEAT, serde_json::to_value(heartbeat).unwrap());
        }
        /// The link ends.
        fn end(&mut self) {
            let say = self.folder.say();
            self.told.ended(&self.record, self.now, &say);
        }
        fn lines(&self, event: &str) -> Vec<Value> {
            let lines = self.folder.own_lines().into_iter();
            lines.filter(|line| line["evt"] == event).collect()
        }
    }

    #[test]
    fn a_shell_that_only_beats_is_judged_when_the_time_of_its_start_is_over() {
        const LOOK: Duration = Duration::from_millis(500);
        // When the shell says that it is ready, in looks.
        for (ready, hangs) in [(None, Some(241)), (Some(240), None)] {
            let mut bench = Bench::new("shell");
            let mut watched = Watched::new(&bench.entry);
            let say = bench.folder.say();
            let mut hung = None;
            for look in 1..=800 {
                if look % 2 == 0 {
                    bench.beat(look * 500);
                }
                if ready == Some(look) {
                    bench.tell(SHELL_READY, json!({}));
                }
                if watched.look(&bench.record, LOOK, || None, &say) {
                    hung.get_or_insert(look);
                }
            }
            // The first look only begins to count.
            assert_eq!(hung, hangs);
            let lines = [ready, hangs].map(|look| usize::from(look.is_some()));
            let said = ["proc.ready", "proc.hang"].map(|event| bench.lines(event).len());
            assert_eq!(said, lines);
        }
    }

    #[test]
    fn the_largest_time_without_a_heartbeat_of_a_shell_counts_from_its_readiness_to_its_goodbye() {
        // From its readiness to the first beat, from the last beat to its goodbye, and after that, by the clock of the
        // guardian. Between two beats its own clock counts, by which they are 1, 2.5 and 1 seconds apart.
        for (first, last, after, largest) in [
            (900, 900, 60_000, 2500),
            (4000, 900, 0, 4000),
            (900, 3500, 0, 3500),
        ] {
            let mut bench = Bench::new("shell");
            for ms in [0, 60_000] {
                bench.beat(ms);
                bench.pass(60_000);
            }
            assert_eq!(bench.record.state.lock().unwrap().beat, None);
            bench.tell(SHELL_READY, json!({}));
            bench.pass(first);
            for ms in [90_000, 91_000, 93_500, 94_500] {
                bench.beat(ms);
            }
            bench.pass(last);
            bench.tell(SESSION_DONE, json!({}));
            bench.pass(after);
            bench.end();
            let lines = bench.lines("session.beats");
            assert_eq!(lines.len(), 1, "{lines:?}");
            assert_eq!(lines[0]["f"]["pid"], bench.record.process.pid());
            assert_eq!(lines[0]["f"]["count"], 4);
            assert_eq!(lines[0]["f"]["largestGapMs"], largest);
        }
        // Without a goodbye the end of the link counts.
        let mut bench = Bench::new("shell");
        bench.tell(SHELL_READY, json!({}));
        bench.pass(12_000);
        bench.end();
        let fields = &bench.lines("session.beats")[0]["f"];
        assert_eq!(fields["count"], 0);
        assert_eq!(fields["largestGapMs"], 12_000);

        // The end of any other link says nothing of the kind.
        for role in ["shell", "core"] {
            let mut bench = Bench::new(role);
            bench.beat(0);
            bench.end();
            assert_eq!(bench.lines("session.beats"), [json!(null); 0], "{role}");
        }
    }

    #[test]
    fn what_a_shell_reports_about_itself_is_logged_and_only_a_shell_is_asked_for_it() {
        let gone = json!({"windowId": "main", "kind": "renderProcessExited", "action": "reload"});
        for (role, lines) in [("shell", 1), ("core", 0)] {
            let mut bench = Bench::new(role);
            bench.tell(SHELL_RENDERER_GONE, gone.clone());
            bench.tell(SHELL_READY, json!({}));
            let reported = bench.lines("session.reported");
            assert_eq!(reported.len(), lines, "{role}");
            assert_eq!(bench.lines("proc.ready").len(), lines, "{role}");
            for line in reported {
                assert_eq!(line["f"]["method"], "shell.rendererGone");
                assert_eq!(line["f"]["report"], gone);
                assert_eq!(line["f"]["pid"], bench.record.process.pid());
            }
        }
    }

    #[test]
    fn only_a_shell_can_say_why_it_refused_its_start() {
        let error = json!({"code": "SHELL_RUNTIME_MISSING", "params": {"path": "webview2"}, "englishDetail": "A test."});
        for role in ["shell", "core"] {
            let mut bench = Bench::new(role);
            bench.tell(SHELL_REFUSED, json!({"error": error}));
            // A later report does not take it away.
            bench.tell(SHELL_PIN_CHECK, json!({}));
            let kept = bench.record.state.lock().unwrap().refusal.take();
            let expected = (role == "shell").then(|| error.clone());
            assert_eq!(kept.map(|kept| json!(kept)), expected, "{role}");
        }
    }

    #[test]
    fn only_a_shell_can_say_which_windows_are_open() {
        let windows = json!({"windows": [{"number": 1, "kind": "main", "params": {}}], "next": 2});
        let mut core = Bench::new("core");
        core.tell(SHELL_WINDOWS, windows.clone());
        assert_eq!(core.windows, []);
        let mut shell = Bench::new("shell");
        shell.tell(SHELL_WINDOWS, windows.clone());
        // Those that cannot be read say so and change nothing.
        shell.tell(SHELL_WINDOWS, json!({"windows": [{"number": -1}]}));
        let kept: Vec<_> = shell.windows.iter().map(|told| json!(told)).collect();
        assert_eq!(kept, [windows]);
        let ignored = shell.lines("session.windowsIgnored");
        assert_eq!(ignored.len(), 1, "{ignored:?}");
        assert!(ignored[0]["f"]["error"].is_object(), "{ignored:?}");
    }

    #[test]
    fn a_step_that_a_shell_announces_gives_it_time_and_hides_no_silence_from_the_user() {
        let mut shell = Bench::new("shell");
        shell.tell(SHELL_READY, json!({}));
        let until = 30 * shell.told.frequency;
        let busy = json!({"reason": "mainPageLost", "untilQpc": until});
        let beat = json!({"seq": 1, "sentQpc": 0, "busy": busy});
        shell.tell(SESSION_HEARTBEAT, beat);
        let state = shell.record.state.lock().unwrap();
        let busy = Some(Duration::from_secs(30));
        assert_eq!(state.beat, Some(Beat { busy }));
        assert_eq!(state.report_beat, Some(Beat::default()));
    }

    #[test]
    fn only_the_report_process_can_say_that_a_button_was_pressed() {
        let pressed = json!({"number": 3, "button": "tryAgain"});
        let mut shell = Bench::new("shell");
        shell.tell(REPORT_PRESSED, pressed.clone());
        assert_eq!(shell.presses, []);
        let mut report = Bench::new("report");
        report.tell(REPORT_PRESSED, pressed);
        // One that cannot be read says so and does nothing.
        report.tell(REPORT_PRESSED, json!({"button": "exit"}));
        let expected = ReportPressed {
            number: 3,
            button: ReportButton::TryAgain,
        };
        assert_eq!(report.presses, [expected]);
        let ignored = report.lines("report.pressIgnored");
        assert_eq!(ignored.len(), 1, "{ignored:?}");
        assert!(ignored[0]["f"]["error"].is_object(), "{ignored:?}");
    }

    #[test]
    fn a_heartbeat_that_cannot_be_read_is_logged_once_for_each_session() {
        let folder = Folder::new();
        let job = Job::new().unwrap();
        let child = idle_child(&job, &folder, "idle");
        let entry = json!({"role": "core", "instance": "idle", "exe": "idle.exe"});
        let entry = serde_json::from_value(entry).unwrap();
        let record = Record::new(entry, child.process.clone(), None);
        let say = folder.say();
        let heartbeat = |params| Envelope::Notification {
            method: SESSION_HEARTBEAT.into(),
            params,
        };
        let invalid = heartbeat(json!({"seq": "one"}));
        let valid = Heartbeat {
            seq: 1,
            sent_qpc: 5,
            busy: None,
        };
        let valid = heartbeat(serde_json::to_value(valid).unwrap());
        let told_invalid = || {
            let lines = folder.own_lines().into_iter();
            let lines = lines.filter(|line| line["evt"] == "session.heartbeatInvalid");
            lines.collect::<Vec<_>>()
        };
        let mut told = Told::default();
        for message in [&invalid, &invalid, &valid, &invalid] {
            told.notified(&record, message, Instant::now(), &say);
        }
        let lines = told_invalid();
        let [line] = &lines[..] else {
            panic!("{lines:?}");
        };
        assert_eq!(line["lvl"], "warn", "{line}");
        assert_eq!(line["f"]["pid"], record.process.pid(), "{line}");
        assert!(line["f"]["error"].is_object(), "{line}");
        // The one that could be read counts.
        assert_eq!(record.state.lock().unwrap().beat, Some(Beat::default()));
        // The next session tells it again.
        Told::default().notified(&record, &invalid, Instant::now(), &say);
        assert_eq!(told_invalid().len(), 2);
    }
    #[test]
    fn hello_uses_the_system_counter_frequency() {
        let mut frequency = 0;
        // SAFETY: The output is a live i64.
        assert_ne!(unsafe { QueryPerformanceFrequency(&mut frequency) }, 0);
        let hello = hello("guardian", "guardian").unwrap();
        assert_eq!(hello.qpc_frequency, frequency);
    }
    #[cfg(feature = "diag")]
    #[test]
    fn member_answer_preserves_failed_queries_and_skipped_identities() {
        let failure = |call| utai_supervise::Error {
            call,
            os_error: 5,
            cleanup: vec![],
        };
        let snapshot = utai_supervise::MemberSnapshot {
            members: vec![
                utai_supervise::Member {
                    pid: 11,
                    process_start_time: "123".into(),
                    in_our_job: true,
                    in_any_job: true,
                    image_name: None,
                    private_bytes: Some(42),
                    errors: vec![failure("QueryFullProcessImageNameW")],
                },
                utai_supervise::Member {
                    pid: 12,
                    process_start_time: "456".into(),
                    in_our_job: true,
                    in_any_job: true,
                    image_name: Some("test-child.exe".into()),
                    private_bytes: None,
                    errors: vec![failure("K32GetProcessMemoryInfo")],
                },
            ],
            skipped: vec![
                utai_supervise::MemberSkip {
                    pid: 13,
                    error: failure("OpenProcess job member"),
                },
                utai_supervise::MemberSkip {
                    pid: 14,
                    error: failure("GetProcessTimes"),
                },
            ],
        };
        let bytes = utai_protocol::runtime::encode("JobMembers", &job_members(snapshot)).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(value["members"][0].get("imageName").is_none());
        assert_eq!(value["members"][0]["privateBytes"], 42);
        assert!(value["members"][1].get("privateBytes").is_none());
        for (index, call) in ["QueryFullProcessImageNameW", "K32GetProcessMemoryInfo"]
            .into_iter()
            .enumerate()
        {
            let errors = value["members"][index]["errors"].as_array().unwrap();
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0]["params"]["call"], call);
            assert_eq!(errors[0]["params"]["os_error"], 5);
            assert_eq!(errors[0]["englishDetail"], format!("{call}: Win32 5"));
        }
        assert_eq!(value["skipped"].as_array().unwrap().len(), 2);
        assert_eq!(value["skipped"][0]["pid"], 13);
        assert_eq!(
            value["skipped"][0]["error"]["params"]["call"],
            "OpenProcess job member"
        );
        assert_eq!(value["skipped"][1]["pid"], 14);
        assert_eq!(
            value["skipped"][1]["error"]["params"]["call"],
            "GetProcessTimes"
        );
    }
}
