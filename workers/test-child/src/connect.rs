// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    commands::{Command, Commands},
    hang::Hang,
};
use std::{
    io,
    os::windows::io::AsRawHandle,
    path::PathBuf,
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

/// How often a process looks for new commands.
const COMMANDS_EVERY: Duration = Duration::from_millis(20);
/// How long it waits for the guardian until it is ready. No test is about this time, however busy the machine is.
const LONG: Duration = Duration::from_secs(90);

#[derive(Default)]
pub struct Options {
    /// Happens after the first heartbeat, before anything else.
    hang: Option<Hang>,
    /// The file with the commands of the test.
    commands: Option<PathBuf>,
    /// It connects once this file is there.
    after: Option<PathBuf>,
    done: Option<Duration>,
    exit: Option<Duration>,
    /// The exit code after its goodbye or its timer. 0 without it.
    code: Option<u32>,
    /// Asks for `diag.jobMembers` before the timers start.
    ask_members: bool,
    /// Writes that many bytes of lines to stdout after the handshake, before the timers start.
    flood: Option<u64>,
    /// When to ask for the access violation of `diag.inject`, which ends the guardian and its job.
    ask_inject: Option<Duration>,
}
impl Options {
    /// A process that never comes back from this, so it has no use for another option.
    pub fn hanging(hang: Hang) -> Self {
        Self {
            hang: Some(hang),
            ..Self::default()
        }
    }
}
pub fn timer(text: &str) -> Result<Duration, String> {
    let duration = Duration::from_millis(text.parse().map_err(|_| "invalid timer")?);
    Instant::now()
        .checked_add(duration)
        .ok_or("timer exceeds the clock range")?;
    Ok(duration)
}
/// The options of `connect`. `hang` comes from a mode that does the same after it.
pub fn parse(hang: Option<Hang>, args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut args = args;
    let mut options = Options {
        hang,
        ..Options::default()
    };
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--ask-job-members" if !options.ask_members => options.ask_members = true,
            "--ask-inject-after-ms" if options.ask_inject.is_none() => {
                options.ask_inject = Some(timer(&args.next().ok_or("missing inject time")?)?)
            }
            "--commands" if options.commands.is_none() => {
                options.commands = Some(args.next().ok_or("missing commands file")?.into())
            }
            "--after" if options.after.is_none() => {
                options.after = Some(args.next().ok_or("missing file to wait for")?.into())
            }
            "--done-after-ms" if options.done.is_none() => {
                options.done = Some(timer(&args.next().ok_or("missing done time")?)?)
            }
            "--exit-after-ms" if options.exit.is_none() => {
                options.exit = Some(timer(&args.next().ok_or("missing exit time")?)?)
            }
            "--exit-code" if options.code.is_none() => {
                options.code = Some(crate::number(&args.next().ok_or("missing exit code")?)?)
            }
            "--flood" if options.flood.is_none() => {
                let bytes = args.next().ok_or("missing byte count")?;
                options.flood = Some(bytes.parse().map_err(|_| "invalid byte count")?)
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
                Some(event) => heard(&event),
            }
        }
    }
    Err(runtime(match error {
        SendError::NoRoom => "send NoRoom",
        _ => "send failed",
    }))
}
/// Sends one request and prints how it was answered, after its `name`. The result if it was not an error.
fn ask<M: Method>(
    connection: &Connection,
    sender: &Sender,
    name: &str,
    params: &M::Params,
) -> Result<Option<M::Result>, Failure> {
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
                let result = utai_ipc::envelope::typed_result::<M>(
                    &Envelope::Response { id: reply, result },
                    "guardian",
                )
                .map_err(|_| failure("undecodable reply"))?;
                println!("{name} ok");
                return Ok(Some(result));
            }
            Some(ConnectionEvent::Event(Event::Message(Envelope::Error {
                id: Some(reply),
                error,
            }))) if reply == id => {
                println!("{name} error {} {}", error.code, error.data.code);
                return Ok(None);
            }
            Some(ConnectionEvent::Ready(_)) => {}
            Some(ConnectionEvent::Event(Event::ProtocolError(_))) => {
                return Err(failure("undecodable reply"));
            }
            Some(ConnectionEvent::Ended(_)) => return Err(failure("session ended")),
            None => return Err(failure("timeout")),
            Some(event) => heard(&event),
        }
    }
}
/// Prints a notification or a request as `heard <method> <params>`, wherever the child waits: what the guardian tells a
/// child in its role.
fn heard(event: &ConnectionEvent) {
    if let ConnectionEvent::Event(Event::Message(
        Envelope::Notification { method, params } | Envelope::Request { method, params, .. },
    )) = event
    {
        println!("heard {method} {params}");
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
    while options.after.as_ref().is_some_and(|file| !file.exists()) {
        std::thread::sleep(COMMANDS_EVERY);
    }
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let until = Instant::now() + LONG;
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
    if let Err(error) = connection.wait_ready(Some(Instant::now() + LONG)) {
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
    if let Some(bytes) = options.flood {
        crate::flood(bytes).map_err(|error| runtime(&error.to_string()))?;
    }
    let started = Instant::now();
    let mut beats = Beats {
        sender: &sender,
        started,
        seq: 0,
    };
    let mut commands = options.commands.map(Commands::new);
    if let Some(hang) = options.hang {
        if let Err(error) = beats.send(None) {
            return send_failure(&connection, &sender, error);
        }
        hang.run().map_err(|error| runtime(&error.to_string()))?;
    }
    // The last request that nobody has answered.
    let mut asked = None;
    // None while the process is silent.
    let mut heartbeat = Some(started);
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
        let mut done = options
            .done
            .is_some_and(|after| now.duration_since(started) >= after);
        let command = match &mut commands {
            Some(commands) => commands.next().map_err(Failure::Runtime)?,
            None => None,
        };
        let mut busy = None;
        match command {
            Some(Command::Silent) => heartbeat = None,
            Some(Command::Beat) => heartbeat = Some(now),
            Some(Command::Busy(time)) => {
                busy = Some(time);
                heartbeat = Some(now);
            }
            Some(Command::Ready) => {
                if let Err(error) =
                    sender.send_notification::<ShellReadyMethod>(&Empty {}, SendWait::NoWait)
                {
                    return send_failure(&connection, &sender, error);
                }
            }
            Some(Command::Start(args)) => {
                crate::start_another(&args).map_err(|error| runtime(&error.to_string()))?
            }
            Some(Command::Press(pressed)) => {
                if let Err(error) =
                    sender.send_notification::<ReportPressedMethod>(&pressed, SendWait::NoWait)
                {
                    return send_failure(&connection, &sender, error);
                }
            }
            Some(Command::Answer(result)) => {
                let id = asked.take().ok_or_else(|| runtime("no request"))?;
                if let Err(error) =
                    sender.send_response::<TransportStopAllMethod>(id, &result, SendWait::NoWait)
                {
                    return send_failure(&connection, &sender, error);
                }
            }
            Some(Command::StartAgain(instance)) => {
                let start = ProcStartAgain { instance };
                ask::<ProcStartAgainMethod>(&connection, &sender, "start-again", &start)?;
            }
            Some(Command::Windows(windows)) => {
                if let Err(error) =
                    sender.send_notification::<ShellWindowsMethod>(&windows, SendWait::NoWait)
                {
                    return send_failure(&connection, &sender, error);
                }
            }
            Some(Command::AskWindows) => {
                let name = "ask-windows";
                let windows =
                    ask::<ShellWindowsBeforeMethod>(&connection, &sender, name, &Empty {})?;
                if let Some(windows) = windows {
                    println!("windows-before {}", serde_json::json!(windows));
                }
            }
            Some(Command::Goodbye) => {
                if let Err(error) =
                    sender.send_notification::<SessionDoneMethod>(&Empty {}, SendWait::NoWait)
                {
                    return send_failure(&connection, &sender, error);
                }
            }
            Some(Command::Done) => done = true,
            None => {}
        }
        // As a 32-bit code of Windows, which `std::process::exit` takes as an `i32`.
        let code = options.code.unwrap_or(0) as i32;
        if done {
            if let Err(error) =
                sender.send_notification::<SessionDoneMethod>(&Empty {}, SendWait::NoWait)
            {
                return send_failure(&connection, &sender, error);
            }
            connection.close(Duration::from_secs(1));
            return Ok(code);
        }
        if options
            .exit
            .is_some_and(|after| now.duration_since(started) >= after)
        {
            return Ok(code);
        }
        if heartbeat.is_some_and(|at| now >= at) {
            if let Err(error) = beats.send(busy) {
                return send_failure(&connection, &sender, error);
            }
            // After an announcement comes the long step.
            heartbeat = match busy {
                Some(_) => None,
                None => Some(now + Duration::from_millis(HEARTBEAT_INTERVAL_MS)),
            };
        }
        let deadline = [
            heartbeat,
            options.ask_inject.map(|after| started + after),
            options.done.map(|after| started + after),
            options.exit.map(|after| started + after),
            commands.is_some().then(|| now + COMMANDS_EVERY),
        ];
        let deadline = deadline.into_iter().flatten().min();
        match connection.next_event(deadline) {
            Some(ConnectionEvent::Ended(_)) => return Ok(0),
            Some(event) => {
                heard(&event);
                match event {
                    ConnectionEvent::Event(Event::Message(Envelope::Notification {
                        method,
                        ..
                    })) if method == SESSION_SHUTDOWN => options.done = Some(Duration::ZERO),
                    ConnectionEvent::Event(Event::Message(Envelope::Request { id, .. })) => {
                        asked = Some(id);
                    }
                    _ => {}
                }
            }
            None => {}
        }
    }
}
struct Beats<'a> {
    sender: &'a Sender,
    /// The times of this process count from here, in the 100 ns of its hello.
    started: Instant,
    seq: u64,
}
impl Beats<'_> {
    /// `busy` announces a long step of this length.
    fn send(&mut self, busy: Option<Duration>) -> Result<(), SendError> {
        self.seq += 1;
        let ticks = |time: Duration| i64::try_from(time.as_nanos() / 100).unwrap_or(i64::MAX);
        let sent_qpc = ticks(self.started.elapsed());
        self.sender.send_notification::<SessionHeartbeatMethod>(
            &Heartbeat {
                seq: self.seq,
                sent_qpc,
                busy: busy.map(|time| Busy {
                    reason: "test".into(),
                    until_qpc: sent_qpc.saturating_add(ticks(time)),
                }),
            },
            SendWait::NoWait,
        )
    }
}
