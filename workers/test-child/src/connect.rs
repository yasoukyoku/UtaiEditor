// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    io,
    os::windows::io::AsRawHandle,
    time::{Duration, Instant},
};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, EndReason, Envelope, Event, RunId, SendError,
    SendWait, Sender,
    pipe::{self, PipeName, PipeSuffix},
};
use utai_protocol::{constants::*, methods::*, types::*};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentProcess, GetProcessTimes},
};

pub struct Options {
    done: Option<Duration>,
    exit: Option<Duration>,
    /// Asks for `diag.jobMembers` before the timers start.
    ask_members: bool,
    /// When to ask for the access violation of `diag.inject`, which ends the guardian and its job.
    ask_inject: Option<Duration>,
}
pub fn timer(text: &str) -> Result<Duration, String> {
    let duration = Duration::from_millis(text.parse().map_err(|_| "invalid timer")?);
    Instant::now()
        .checked_add(duration)
        .ok_or("timer exceeds the clock range")?;
    Ok(duration)
}
pub fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut args = args;
    let mut options = Options {
        done: None,
        exit: None,
        ask_members: false,
        ask_inject: None,
    };
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--ask-job-members" if !options.ask_members => options.ask_members = true,
            "--ask-inject-after-ms" if options.ask_inject.is_none() => {
                options.ask_inject = Some(timer(&args.next().ok_or("missing inject time")?)?)
            }
            "--done-after-ms" if options.done.is_none() => {
                options.done = Some(timer(&args.next().ok_or("missing done time")?)?)
            }
            "--exit-after-ms" if options.exit.is_none() => {
                options.exit = Some(timer(&args.next().ok_or("missing exit time")?)?)
            }
            _ => return Err("unknown or repeated connect option".into()),
        }
    }
    Ok(options)
}
pub fn creation_time(handle: &impl AsRawHandle) -> io::Result<String> {
    raw_time(handle.as_raw_handle()).map(|time| time.to_string())
}
pub fn own_creation_time() -> io::Result<u64> {
    // SAFETY: Current-process pseudo-handle requires no ownership or close.
    raw_time(unsafe { GetCurrentProcess() })
}
fn raw_time(handle: windows_sys::Win32::Foundation::HANDLE) -> io::Result<u64> {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: The pseudo-handle or borrowed child handle is live and grants query rights.
    if unsafe { GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime))
}
enum Failure {
    Environment,
    Handshake(String),
    Runtime(String),
}
pub fn run(options: Options) -> i32 {
    match connect(options) {
        Ok(code) => code,
        Err(Failure::Environment) => 2,
        Err(Failure::Handshake(code)) => {
            println!("handshake-failed {code}");
            3
        }
        Err(Failure::Runtime(detail)) => {
            println!("runtime-failed {detail}");
            3
        }
    }
}
fn runtime(detail: &str) -> Failure {
    Failure::Runtime(detail.into())
}
fn send_failure(
    connection: &Connection,
    sender: &Sender,
    error: SendError,
) -> Result<i32, Failure> {
    if !sender.can_send() {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match connection.next_event(Some(deadline)) {
                Some(ConnectionEvent::Ended(_)) => return Ok(0),
                None => return Err(runtime("session end timeout")),
                _ => {}
            }
        }
    }
    Err(runtime(match error {
        SendError::NoRoom => "send NoRoom",
        _ => "send failed",
    }))
}
/// Sends one request and prints how it was answered, after its `name`.
fn ask<M: Method>(
    connection: &Connection,
    sender: &Sender,
    name: &str,
    params: &M::Params,
) -> Result<(), Failure> {
    let failure = |detail: &str| Failure::Runtime(format!("{name} {detail}"));
    let id = sender
        .allocate_request_id()
        .map_err(|_| failure("request id failed"))?;
    sender
        .send_request::<M>(id.clone(), params, SendWait::NoWait)
        .map_err(|e| {
            failure(match e {
                SendError::NoRoom => "send NoRoom",
                _ => "send failed",
            })
        })?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match connection.next_event(Some(deadline)) {
            Some(ConnectionEvent::Event(Event::Message(Envelope::Response {
                id: reply,
                result,
            }))) if reply == id => {
                utai_ipc::envelope::typed_result::<M>(
                    &Envelope::Response { id: reply, result },
                    "guardian",
                )
                .map_err(|_| failure("undecodable reply"))?;
                println!("{name} ok");
                return Ok(());
            }
            Some(ConnectionEvent::Event(Event::Message(Envelope::Error {
                id: Some(reply),
                error,
            }))) if reply == id => {
                println!("{name} error {} {}", error.code, error.data.code);
                return Ok(());
            }
            Some(ConnectionEvent::Ready(_)) => {}
            Some(ConnectionEvent::Event(Event::ProtocolError(_))) => {
                return Err(failure("undecodable reply"));
            }
            Some(ConnectionEvent::Ended(_)) => return Err(failure("session ended")),
            None => return Err(failure("timeout")),
            _ => {}
        }
    }
}
fn connect(mut options: Options) -> Result<i32, Failure> {
    let run = RunId::parse(&std::env::var("UTAI_RUN_ID").map_err(|_| Failure::Environment)?)
        .map_err(|_| Failure::Environment)?;
    let role = std::env::var("UTAI_ROLE").map_err(|_| Failure::Environment)?;
    let instance = std::env::var("UTAI_INSTANCE").map_err(|_| Failure::Environment)?;
    if std::env::var("UTAI_PIPE_GUARDIAN").map_err(|_| Failure::Environment)?
        != format!("{PIPE_PREFIX}{run}-{PIPE_GUARDIAN_SUFFIX}")
    {
        return Err(Failure::Environment);
    }
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let until = Instant::now() + Duration::from_secs(10);
    let stream = loop {
        match pipe::connect(&name, &role, Some("guardian"), Some(until)) {
            Ok(stream) => break stream,
            Err(e)
                if e.params.get("os_error").and_then(serde_json::Value::as_u64) == Some(2)
                    && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            Err(e) => return Err(Failure::Handshake(e.code)),
        }
    };
    let time = own_creation_time().map_err(|_| Failure::Handshake("PROC_CALL_FAILED".into()))?;
    let hello = Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role(role),
        instance,
        pid: std::process::id(),
        process_start_time: time.to_string(),
        build_id: "test-child".into(),
        capabilities: vec![],
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: 10_000_000,
    };
    let connection = Connection::client(
        stream,
        hello,
        [],
        Some("guardian"),
        Some(run),
        ConnectionOptions::default(),
    )
    .map_err(|e| Failure::Handshake(e.code))?;
    if let Err(error) = connection.wait_ready(Some(Instant::now() + Duration::from_secs(5))) {
        let fallback = match error {
            SendError::Error(e) => e.code,
            _ => "IPC_TIMEOUT".into(),
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match connection.next_event(Some(deadline)) {
                Some(ConnectionEvent::Ended(EndReason::Refused(error))) => {
                    println!("refused {}", error.code);
                    return Ok(1);
                }
                Some(ConnectionEvent::Ended(reason)) => {
                    return Err(Failure::Handshake(
                        reason.error().map_or(fallback, |e| e.code.clone()),
                    ));
                }
                None => return Err(Failure::Handshake(fallback)),
                _ => {}
            }
        }
    }
    let sender = connection.sender();
    if options.ask_members {
        ask::<DiagJobMembersMethod>(&connection, &sender, "ask-job-members", &Empty {})?;
    }
    let started = Instant::now();
    let mut heartbeat = started;
    let mut seq = 0;
    loop {
        let now = Instant::now();
        if options
            .ask_inject
            .is_some_and(|after| now.duration_since(started) >= after)
        {
            options.ask_inject = None;
            let crash = DiagInject {
                fault: Fault::AccessViolation,
            };
            ask::<DiagInjectMethod>(&connection, &sender, "ask-inject", &crash)?;
            continue;
        }
        if options
            .done
            .is_some_and(|after| now.duration_since(started) >= after)
        {
            if let Err(error) =
                sender.send_notification::<SessionDoneMethod>(&Empty {}, SendWait::NoWait)
            {
                return send_failure(&connection, &sender, error);
            }
            connection.close(Duration::from_secs(1));
            return Ok(0);
        }
        if options
            .exit
            .is_some_and(|after| now.duration_since(started) >= after)
        {
            return Ok(0);
        }
        if now >= heartbeat {
            seq += 1;
            if let Err(error) = sender.send_notification::<SessionHeartbeatMethod>(
                &Heartbeat {
                    seq,
                    sent_qpc: started.elapsed().as_nanos().div_euclid(100) as i64,
                    busy: None,
                },
                SendWait::NoWait,
            ) {
                return send_failure(&connection, &sender, error);
            }
            heartbeat = now + Duration::from_millis(HEARTBEAT_INTERVAL_MS);
        }
        let mut deadline = heartbeat;
        let timers = [options.ask_inject, options.done, options.exit];
        for after in timers.into_iter().flatten() {
            deadline = deadline.min(started + after);
        }
        if let Some(ConnectionEvent::Ended(_)) = connection.next_event(Some(deadline)) {
            return Ok(0);
        }
    }
}
