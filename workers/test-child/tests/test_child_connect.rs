// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, RunId, SendWait,
    pipe::{PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{
    constants::*,
    methods::{ProcStartedMethod, SessionShutdownMethod},
    types::*,
};

enum Peer {
    Refuse,
    CloseBeforeHello,
    CloseAfterReady,
    SilentAfterReady,
    /// Sends `proc.started` once it is ready, and then answers nothing.
    TellsAfterReady,
    /// Sends `session.shutdown` once it is ready.
    EndsAfterReady,
}
fn connect_case(peer: Peer, args: &[&str]) -> (i32, String) {
    let run = RunId::generate().unwrap();
    let mut listener =
        PipeListener::new(PipeName::new(&run, PipeSuffix::Guardian), "guardian", None).unwrap();
    let server_run = run.clone();
    let (finished, server_done) = mpsc::channel();
    let server = thread::spawn(move || {
        let stream = listener
            .accept(Some(Instant::now() + Duration::from_secs(10)))
            .unwrap()
            .expect("child connect deadline");
        if matches!(peer, Peer::CloseBeforeHello) {
            drop(stream);
        } else {
            let tells = matches!(peer, Peer::TellsAfterReady);
            let ends = matches!(peer, Peer::EndsAfterReady);
            let silent = tells || ends || matches!(peer, Peer::SilentAfterReady);
            let local = Hello {
                protocol: ProtocolVersion {
                    major: PROTOCOL_MAJOR as u16,
                    minor: PROTOCOL_MINOR as u16,
                },
                role: Role("guardian".into()),
                instance: "guardian".into(),
                pid: std::process::id(),
                process_start_time: "1".into(),
                build_id: "test".into(),
                capabilities: vec![],
                max_message_bytes: MAX_MESSAGE_BYTES as u32,
                qpc_frequency: 1,
            };
            let connection = Connection::server(
                stream,
                local,
                [],
                None,
                server_run,
                move |hello: &Hello, _: Option<u32>| {
                    if matches!(peer, Peer::Refuse) {
                        Err(ErrorObject {
                            code: "GUARDIAN_PEER_REFUSED".into(),
                            params: serde_json::json!({"role":hello.role,"pid":hello.pid})
                                .as_object()
                                .unwrap()
                                .clone()
                                .into_iter()
                                .collect(),
                            english_detail: "The test server refused the peer.".into(),
                        })
                    } else {
                        Ok(())
                    }
                },
                ConnectionOptions::default(),
            )
            .unwrap();
            let _ = connection.wait_ready(Some(Instant::now() + Duration::from_secs(5)));
            if tells {
                let started = ProcStarted {
                    role: Role("audio".into()),
                    instance: "audio".into(),
                    pid: 7,
                    process_start_time: "8".into(),
                };
                let wait = SendWait::Until(Instant::now() + Duration::from_secs(5));
                connection
                    .sender()
                    .send_notification::<ProcStartedMethod>(&started, wait)
                    .unwrap();
            }
            if ends {
                let shutdown = Shutdown {
                    reason: "userQuit".into(),
                    deadline_ms: 4000,
                };
                let wait = SendWait::Until(Instant::now() + Duration::from_secs(5));
                connection
                    .sender()
                    .send_notification::<SessionShutdownMethod>(&shutdown, wait)
                    .unwrap();
            }
            if silent {
                // Read every event and answer nothing until the child ends the session.
                let until = Instant::now() + Duration::from_secs(10);
                while let Some(event) = connection.next_event(Some(until)) {
                    if matches!(event, ConnectionEvent::Ended(_)) {
                        break;
                    }
                }
            }
            connection.close(Duration::from_secs(1));
        }
        let _ = finished.send(());
    });
    let child = support::Guard::spawn(
        Command::new(env!("CARGO_BIN_EXE_test-child"))
            .arg("connect")
            .args(args)
            .env("UTAI_RUN_ID", run.as_str())
            .env("UTAI_ROLE", "test")
            .env("UTAI_INSTANCE", "client")
            .env(
                "UTAI_PIPE_GUARDIAN",
                format!("{PIPE_PREFIX}{run}-{PIPE_GUARDIAN_SUFFIX}"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    );
    let mut stdout = child.child.lock().unwrap().stdout.take().unwrap();
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        let mut output = String::new();
        let _ = sent.send(stdout.read_to_string(&mut output).map(|_| output));
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let code = loop {
        child.check();
        if let Some(status) = child.child.lock().unwrap().try_wait().unwrap() {
            break status.code().unwrap();
        }
        assert!(Instant::now() < deadline, "connect child exit deadline");
        thread::sleep(Duration::from_millis(10));
    };
    let output = received
        .recv_timeout(Duration::from_secs(5))
        .expect("stdout drain deadline")
        .unwrap();
    server_done
        .recv_timeout(Duration::from_secs(5))
        .expect("test server deadline");
    let _ = server.join();
    (code, output)
}
#[test]
fn refusal_and_other_handshake_failures_have_distinct_results() {
    assert_eq!(
        connect_case(Peer::Refuse, &[]),
        (1, "refused GUARDIAN_PEER_REFUSED\n".into())
    );
    let (code, output) = connect_case(Peer::CloseBeforeHello, &[]);
    assert_eq!(code, 3);
    assert!(output.starts_with("handshake-failed IPC_"), "{output}");
    assert_eq!(output.lines().count(), 1);
}
#[test]
fn an_unanswered_job_member_request_is_a_runtime_failure() {
    assert_eq!(
        connect_case(Peer::SilentAfterReady, &["--ask-job-members"]),
        (3, "runtime-failed ask-job-members timeout\n".into())
    );
}
/// Also while it waits for an answer, as a core that asks for the members hears the state at its readiness.
#[test]
fn a_notification_is_printed_while_a_request_waits_for_its_answer() {
    let (code, output) = connect_case(Peer::TellsAfterReady, &["--ask-job-members"]);
    let lines: Vec<_> = output.lines().collect();
    let [heard, failed] = lines[..] else {
        panic!("{output}");
    };
    assert!(heard.starts_with("heard proc.started {"), "{output}");
    let params: serde_json::Value =
        serde_json::from_str(&heard["heard proc.started ".len()..]).unwrap();
    assert_eq!(params["instance"], "audio");
    assert_eq!(params["pid"], 7);
    assert_eq!(
        (code, failed),
        (3, "runtime-failed ask-job-members timeout")
    );
}
#[test]
fn a_goodbye_and_a_timer_end_with_the_exit_code_that_was_asked_for() {
    for (args, code) in [
        (&["--done-after-ms", "0", "--exit-code", "7"][..], 7),
        (
            &["--exit-after-ms", "0", "--exit-code", "0xC0000005"],
            0xC000_0005_u32 as i32,
        ),
        (&["--exit-after-ms", "0"], 0),
    ] {
        let ended = connect_case(Peer::SilentAfterReady, args);
        assert_eq!(ended, (code, String::new()), "{args:?}");
    }
}
#[test]
fn a_child_that_is_told_to_end_ends_with_the_exit_code_that_was_asked_for() {
    for (args, code) in [(&[][..], 0), (&["--exit-code", "7"], 7)] {
        let (ended, output) = connect_case(Peer::EndsAfterReady, args);
        assert_eq!(ended, code, "{args:?}");
        let told = output.strip_prefix("heard session.shutdown ").unwrap();
        let told: serde_json::Value = serde_json::from_str(told).unwrap();
        assert_eq!(
            told,
            serde_json::json!({"reason": "userQuit", "deadlineMs": 4000})
        );
    }
}
#[test]
fn pipe_closure_after_ready_exits_zero() {
    assert_eq!(connect_case(Peer::CloseAfterReady, &[]), (0, String::new()));
    assert_eq!(
        connect_case(Peer::CloseAfterReady, &["--done-after-ms", "0"]),
        (0, String::new())
    );
}
