// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    crash::Say,
    hang::beat,
    runtime::{Record, Shared, call_error, error, io_error},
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
use utai_supervise::Job;
#[cfg(feature = "diag")]
use utai_supervise::TargetError;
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
                    record.linked(sender.clone());
                    record.ready(&shared);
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
                    told.notified(record, &message, say);
                }
            }
            Some(ConnectionEvent::Event(Event::Message(message @ Envelope::Request { .. }))) => {
                answer(&sender, message, &shared, &job)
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
}
impl Told {
    /// Keeps what a child tells about itself for the supervision loop.
    fn notified(&mut self, record: &Record, message: &Envelope, say: Say<'_>) {
        let Envelope::Notification { method, .. } = message else {
            return;
        };
        let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
        if method == SESSION_DONE {
            state.done = true;
        } else if method == SESSION_HEARTBEAT {
            match envelope::typed_params::<SessionHeartbeatMethod>(message, "guardian") {
                Ok(heartbeat) => state.beat = Some(beat(&heartbeat, self.frequency)),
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
    }
}
fn answer(sender: &Sender, message: Envelope, shared: &Shared, job: &Job) {
    let Envelope::Request { id, method, .. } = &message else {
        return;
    };
    let result = (|| {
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
    if let Err(error) = result {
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
    use crate::crash::tests::{Folder, idle_child};
    use utai_supervise::Beat;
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
            told.notified(&record, message, &say);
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
        Told::default().notified(&record, &invalid, &say);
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
