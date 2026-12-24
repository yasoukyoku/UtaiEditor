// SPDX-License-Identifier: GPL-3.0-or-later
//! A stand-in for core, for runs of a shell before core exists. Only for test builds; end-to-end tests drive the real
//! core (ADR-0002). It serves the core pipe of one run, one connection after another, answers play, pause, stop, export
//! and the reading of the settings and the document the way the slice page expects, refuses every other request, and can
//! misbehave on purpose.
//!
//! stand-in-core --run-id <32 hex digits> [--answer-delay-ms N] [--close-after-ms N] [--role ROLE] [--major N]
//!
//! - `--answer-delay-ms`: every answer waits this long.
//! - `--close-after-ms`: each connection is closed this long after it was accepted.
//! - `--role`, `--major`: the role and protocol major version that its hello announces (core and the current major
//!   otherwise), to see a shell refuse a peer.
//!
//! It writes one JSON object per line on stderr and runs until it is ended.
use serde_json::{Value, json};
use std::io::Write;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use utai_ipc::pipe::{PipeListener, PipeName, PipeSuffix};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, Id, RunId, SendWait, Sender,
    envelope, malformed,
};
use utai_protocol::constants::*;
use utai_protocol::methods::*;
use utai_protocol::types::*;

const CORE: &str = "core";
/// Updates of an export: four steps at most ten a second, then the end.
const EXPORT_STEPS: u64 = 4;
const EXPORT_STEP_MS: u64 = 150;

struct Options {
    run: RunId,
    delay: Duration,
    close_after: Option<Duration>,
    role: String,
    major: u16,
}

fn log(evt: &str, fields: Value) {
    let line = json!({"evt": evt, "f": fields}).to_string();
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let (mut run, mut delay, mut close_after) = (None, Duration::ZERO, None);
    let (mut role, mut major) = (CORE.to_string(), PROTOCOL_MAJOR as u16);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        let number = || value.parse::<u64>().map_err(|e| format!("{flag}: {e}"));
        match flag.as_str() {
            "--run-id" => run = Some(RunId::parse(&value).map_err(|e| format!("--run-id: {e}"))?),
            "--answer-delay-ms" => delay = Duration::from_millis(number()?),
            "--close-after-ms" => close_after = Some(Duration::from_millis(number()?)),
            "--major" => major = u16::try_from(number()?).map_err(|e| format!("--major: {e}"))?,
            "--role" => role = value,
            _ => return Err(format!("unknown option {flag}")),
        }
    }
    Ok(Options {
        run: run.ok_or("--run-id is required")?,
        delay,
        close_after,
        role,
        major,
    })
}

fn main() {
    let options = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            log("standIn.usage", json!({"error": error}));
            std::process::exit(2);
        }
    };
    let name = PipeName::new(&options.run, PipeSuffix::Core);
    let mut listener = match PipeListener::new(name, CORE, Some("shell")) {
        Ok(listener) => listener,
        Err(error) => {
            log("standIn.failed", json!({"error": error}));
            std::process::exit(1);
        }
    };
    log("standIn.listening", json!({"run": options.run.to_string()}));
    let mut tasks = 0;
    loop {
        match listener.accept(None) {
            Ok(Some(stream)) => serve(stream, &options, &mut tasks),
            Ok(None) => {}
            Err(error) => {
                log("standIn.failed", json!({"error": error}));
                std::process::exit(1);
            }
        }
    }
}

fn hello(options: &Options) -> Hello {
    Hello {
        protocol: ProtocolVersion {
            major: options.major,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role(options.role.clone()),
        instance: "stand-in".into(),
        pid: std::process::id(),
        process_start_time: "0".into(),
        build_id: "stand-in".into(),
        capabilities: Vec::new(),
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: 10_000_000,
    }
}

/// One connection, until it ends or its time is up.
fn serve(stream: impl utai_ipc::Transport, options: &Options, tasks: &mut u64) {
    let required: [String; 0] = [];
    let check = |hello: &Hello, _: Option<u32>| match hello.role.0.as_str() {
        "shell" => Ok(()),
        other => Err(malformed(
            CORE,
            format!("the stand-in serves the shell only, not {other}"),
        )),
    };
    let connection = match Connection::server(
        stream,
        hello(options),
        required,
        Some("shell"),
        options.run.clone(),
        check,
        ConnectionOptions::default(),
    ) {
        Ok(connection) => connection,
        Err(error) => return log("standIn.refused", json!({"error": error})),
    };
    let until = options.close_after.map(|after| Instant::now() + after);
    // The thread that takes events may not wait to send, so the answers have a thread of their own; one for the
    // connection, so that they go in the order of the requests. It ends when the connection does.
    let (requests, queue) = mpsc::channel::<(Instant, Id, String, Value, u64)>();
    let (sender, delay) = (connection.sender(), options.delay);
    thread::spawn(move || {
        for (arrived, id, method, params, task) in queue {
            thread::sleep((arrived + delay).saturating_duration_since(Instant::now()));
            answer(&sender, id, &method, params, task);
        }
    });
    loop {
        match connection.next_event(until) {
            None => {
                log("standIn.closing", json!({}));
                connection.close(Duration::ZERO);
                return;
            }
            Some(ConnectionEvent::Ready(ready)) => {
                log(
                    "standIn.connected",
                    json!({"peerPid": ready.peer_process_id}),
                );
            }
            Some(ConnectionEvent::Ended(reason)) => {
                log("standIn.ended", json!({"reason": format!("{reason:?}")}));
                // The answer that refuses a hello can still be on its way.
                connection.close(Duration::from_secs(1));
                return;
            }
            Some(ConnectionEvent::Event(Event::Message(Envelope::Request {
                id,
                method,
                params,
            }))) => {
                *tasks += u64::from(method == EXPORT_START);
                let _ = requests.send((Instant::now(), id, method, params, *tasks));
            }
            Some(ConnectionEvent::Event(event)) => {
                log("standIn.event", json!({"event": format!("{event:?}")}));
            }
        }
    }
}

fn answer(sender: &Sender, id: Id, method: &str, params: Value, task: u64) {
    let wait = SendWait::UntilEnd;
    let sent = match method {
        TRANSPORT_COMMAND => match serde_json::from_value::<TransportCommand>(params) {
            Ok(command) => {
                let state = match command.op {
                    TransportOp::Play => TransportState::Playing,
                    TransportOp::Pause => TransportState::Paused,
                    _ => TransportState::Stopped,
                };
                let result = TransportResult {
                    seq: command.seq,
                    accepted: true,
                    state: state.clone(),
                };
                let changed = TransportChanged {
                    seq: command.seq,
                    state,
                    frame: 0,
                    epoch: 1,
                    hold: None,
                    stops: 0,
                };
                sender
                    .send_response::<TransportCommandMethod>(id, &result, wait)
                    .and_then(|()| {
                        sender.send_notification::<TransportStateChangedMethod>(&changed, wait)
                    })
            }
            Err(error) => refuse(sender, id, method, &error.to_string()),
        },
        EXPORT_START => {
            let task_id = format!("export-{task}");
            let started = sender.send_response::<ExportStartMethod>(
                id,
                &TaskId {
                    task_id: task_id.clone(),
                },
                wait,
            );
            if started.is_ok() {
                let sender = sender.clone();
                thread::spawn(move || export(&sender, task_id));
            }
            started
        }
        // No setting was ever changed.
        SETTINGS_GET => sender.send_response::<SettingsGetMethod>(
            id,
            &SettingsResult {
                values: Default::default(),
                set_aside: None,
            },
            wait,
        ),
        // There is an empty document, and nothing ever changes it.
        DOC_GET_SNAPSHOT => sender.send_response::<DocGetSnapshotMethod>(
            id,
            &DocSnapshot {
                revision: 0,
                tracks: Vec::new(),
                set_aside: None,
            },
            wait,
        ),
        _ => refuse(sender, id, method, "the stand-in does not serve it"),
    };
    if let Err(error) = sent {
        log(
            "standIn.notSent",
            json!({"method": method, "error": format!("{error:?}")}),
        );
    }
}

fn refuse(sender: &Sender, id: Id, method: &str, why: &str) -> Result<(), utai_ipc::SendError> {
    log("standIn.refused", json!({"method": method, "why": why}));
    let Envelope::Error { error, .. } = envelope::unknown_request(id.clone(), method, CORE) else {
        return Ok(());
    };
    sender.send_error(id, error, SendWait::UntilEnd)
}

/// Progress that only grows, then the end.
fn export(sender: &Sender, task_id: String) {
    let started = now();
    for done in 0..=EXPORT_STEPS {
        thread::sleep(Duration::from_millis(EXPORT_STEP_MS));
        let last = done == EXPORT_STEPS;
        let task = Task {
            task_id: task_id.clone(),
            kind: TaskKind::Export,
            state: if last {
                TaskState::Completed
            } else {
                TaskState::Running
            },
            progress: Progress {
                done,
                total: Some(EXPORT_STEPS),
                unit: ProgressUnit::Steps,
            },
            started_at: started.clone(),
            ended_at: last.then(now),
            error: None,
            diagnostic: None,
        };
        let sent = sender
            .send_notification::<TaskUpdatedMethod>(&TaskUpdated { task }, SendWait::UntilEnd);
        if sent.is_err() {
            return;
        }
    }
}

/// The time now in RFC 3339, at offset zero.
fn now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rest) = ((seconds / 86_400) as i64, seconds % 86_400);
    // Days to a civil date (H. Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}+00:00")
}

#[cfg(test)]
mod tests {
    use super::*;
    use utai_ipc::MemoryTransport;

    /// A shell's side of a connection to the stand-in over memory.
    fn shell(options: Options) -> (Connection, thread::JoinHandle<()>) {
        let (client, server) = MemoryTransport::pair();
        let served = thread::spawn(move || serve(server, &options, &mut 0));
        let mut hello = hello(&options_for_test());
        hello.role = Role("shell".into());
        let required: [String; 0] = [];
        let connection = Connection::client(
            client,
            hello,
            required,
            Some(CORE),
            Some(RunId::parse(RUN).unwrap()),
            ConnectionOptions::default(),
        )
        .unwrap();
        (connection, served)
    }
    const RUN: &str = "0123456789abcdef0123456789abcdef";
    fn options_for_test() -> Options {
        Options {
            run: RunId::parse(RUN).unwrap(),
            delay: Duration::ZERO,
            close_after: None,
            role: CORE.into(),
            major: PROTOCOL_MAJOR as u16,
        }
    }
    /// The messages until the one that `last` accepts, as "method" or "answer id" or "error id code".
    fn until(connection: &Connection, last: impl Fn(&str) -> bool) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        loop {
            let text = match connection.next_event(Some(deadline)) {
                Some(ConnectionEvent::Event(Event::Message(message))) => match message {
                    Envelope::Notification { method, .. } => method,
                    Envelope::Response { id, .. } => format!("answer {id:?}"),
                    Envelope::Error { id, error } => format!("error {id:?} {}", error.data.code),
                    other => format!("{other:?}"),
                },
                Some(ConnectionEvent::Ready(_)) => continue,
                other => panic!("{other:?} after {seen:?}"),
            };
            seen.push(text);
            if last(seen.last().unwrap()) {
                return seen;
            }
        }
    }

    #[test]
    fn it_answers_in_the_order_of_the_requests_and_refuses_the_rest() {
        let (shell, served) = shell(options_for_test());
        let sender = shell.sender();
        let wait = SendWait::UntilEnd;
        let command = |seq, op| TransportCommand {
            seq,
            op,
            frame: None,
            r#loop: None,
            stops: None,
        };
        for (n, op) in [(1, TransportOp::Play), (2, TransportOp::Stop)] {
            let id = sender.allocate_request_id().unwrap();
            sender
                .send_request::<TransportCommandMethod>(id, &command(n, op), wait)
                .unwrap();
        }
        let id = sender.allocate_request_id().unwrap();
        sender
            .send_request::<TaskListMethod>(id, &Empty {}, wait)
            .unwrap();
        let seen = until(&shell, |text| text.starts_with("error"));
        assert_eq!(
            seen,
            [
                "answer Number(1)",
                TRANSPORT_STATE_CHANGED,
                "answer Number(2)",
                TRANSPORT_STATE_CHANGED,
                "error Some(Number(3)) IPC_METHOD_NOT_FOUND",
            ]
        );
        let id = sender.allocate_request_id().unwrap();
        let export = ExportStart {
            output_path: "out.wav".into(),
            format: ExportFormat::Wav,
            bit_depth: 24,
            sample_format: SampleFormat::Int,
            range_frames: None,
            include_metronome: false,
        };
        sender
            .send_request::<ExportStartMethod>(id, &export, wait)
            .unwrap();
        let seen = until(&shell, |text| text == TASK_UPDATED);
        assert_eq!(seen, ["answer Number(4)", TASK_UPDATED]);
        let id = sender.allocate_request_id().unwrap();
        sender
            .send_request::<SettingsGetMethod>(id, &SettingsGet { key: None }, wait)
            .unwrap();
        until(&shell, |text| text == "answer Number(5)");
        let id = sender.allocate_request_id().unwrap();
        sender
            .send_request::<DocGetSnapshotMethod>(id, &Empty {}, wait)
            .unwrap();
        let seen = until(&shell, |text| text.contains("Number(6)"));
        assert_eq!(seen, ["answer Number(6)"]);
        shell.close(Duration::from_secs(1));
        served.join().unwrap();
    }

    #[test]
    fn options_are_read_and_a_run_id_is_required() {
        let args = |list: &[&str]| {
            list.iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
                .into_iter()
        };
        let run = "0123456789abcdef0123456789abcdef";
        let options = parse(args(&[
            "--run-id",
            run,
            "--answer-delay-ms",
            "50",
            "--role",
            "audio",
        ]))
        .unwrap();
        assert_eq!(options.run.to_string(), run);
        assert_eq!(
            (options.delay, options.role.as_str()),
            (Duration::from_millis(50), "audio")
        );
        assert!(parse(args(&[])).is_err());
        assert!(parse(args(&["--run-id"])).is_err());
        assert!(parse(args(&["--run-id", run, "--other", "1"])).is_err());
    }

    #[test]
    fn the_time_is_rfc_3339() {
        let text = now();
        assert_eq!(text.len(), 25, "{text}");
        assert!(
            text.ends_with("+00:00") && &text[4..5] == "-" && &text[10..11] == "T",
            "{text}"
        );
        assert!(text.starts_with("20"), "{text}");
    }
}
