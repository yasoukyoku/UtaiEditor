// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(windows)]
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline,
    client::{Client, hello, qpc},
    members::{ExpectedProgram, HeldMembers},
};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, MemoryTransport, RunId,
    SendWait,
    pipe::{PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{methods::*, types::*};

/// A client over memory and the peer's end, ready to send.
fn connected(peer: &str, wait: &Deadline) -> (Client, Connection) {
    let (a, b) = MemoryTransport::pair();
    let run = RunId::generate().unwrap();
    let mut server_hello = hello(wait).unwrap();
    server_hello.role = Role(peer.into());
    let server = Connection::server(
        b,
        server_hello,
        [],
        Some("test"),
        run.clone(),
        |_, _| Ok(()),
        ConnectionOptions::default(),
    )
    .unwrap();
    let connection = Connection::client(
        a,
        hello(wait).unwrap(),
        [],
        Some(peer),
        Some(run),
        ConnectionOptions::default(),
    )
    .unwrap();
    let client = Client::from_connection(connection, peer, wait).unwrap();
    server.wait_ready(Some(wait.until())).unwrap();
    (client, server)
}

#[test]
fn a_missing_pipe_is_retried_to_its_named_deadline() {
    let wait = Deadline::after("connect control", "connect", Duration::from_millis(200));
    let error = Client::connect(
        &RunId::generate().unwrap(),
        PipeSuffix::Guardian,
        "guardian",
        &wait,
    )
    .err()
    .unwrap();
    assert!(
        error
            .to_string()
            .contains("guardian pipe and session.hello"),
        "{error}"
    );
    assert!(wait.remaining().is_zero(), "{error}");
    assert!(error.elapsed >= error.limit, "{error}");
    assert!(error.elapsed < Duration::from_secs(2), "{error}");
}

#[test]
fn a_pipe_that_appears_after_the_connect_began_is_connected() {
    let wait = Deadline::after("connect control", "late pipe", Duration::from_secs(5));
    let run = RunId::generate().unwrap();
    let server_run = run.clone();
    let server_wait = wait.clone();
    let (observed, observation) = mpsc::channel();
    let began = Instant::now();
    let server = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        let mut listener = PipeListener::new(
            PipeName::new(&server_run, PipeSuffix::Guardian),
            "guardian",
            Some("test"),
        )
        .unwrap();
        let stream = listener
            .accept(Some(server_wait.until()))
            .unwrap()
            .expect("test pipe connection before deadline");
        let mut server_hello = hello(&server_wait).unwrap();
        server_hello.role = Role("guardian".into());
        let server = Connection::server(
            stream,
            server_hello,
            [],
            Some("test"),
            server_run,
            |_, _| Ok(()),
            ConnectionOptions::default(),
        )
        .unwrap();
        server.wait_ready(Some(server_wait.until())).unwrap();
        observation
            .recv_timeout(server_wait.remaining())
            .expect("client observation of the connection before deadline");
        server.close(Duration::ZERO);
    });
    let client = Client::connect(&run, PipeSuffix::Guardian, "guardian", &wait).unwrap();
    assert!(began.elapsed() >= Duration::from_millis(100));
    observed.send(()).unwrap();
    drop(client);
    server.join().unwrap();
}

#[test]
fn a_refused_hello_reaches_the_caller_immediately() {
    let wait = Deadline::after(
        "hello control",
        "refused session.hello",
        Duration::from_secs(5),
    );
    let run = RunId::generate().unwrap();
    let mut listener = PipeListener::new(
        PipeName::new(&run, PipeSuffix::Guardian),
        "guardian",
        Some("test"),
    )
    .unwrap();
    let server_run = run.clone();
    let server_wait = wait.clone();
    let (send, done) = mpsc::channel();
    let (observed, observation) = mpsc::channel();
    thread::spawn(move || {
        let stream = listener
            .accept(Some(server_wait.until()))
            .unwrap()
            .expect("test pipe connection before deadline");
        let mut server_hello = hello(&server_wait).unwrap();
        server_hello.role = Role("guardian".into());
        let server = Connection::server(
            stream,
            server_hello,
            [],
            Some("test"),
            server_run,
            |_, _| Err(utai_ipc::malformed("guardian", "Deliberate hello refusal.")),
            ConnectionOptions::default(),
        )
        .unwrap();
        assert!(
            server.wait_ready(Some(server_wait.until())).is_err(),
            "hello must be refused before deadline"
        );
        observation
            .recv_timeout(server_wait.remaining())
            .expect("client observation of hello refusal before deadline");
        server.close(server_wait.remaining().min(Duration::from_secs(1)));
        let _ = send.send(());
    });
    let began = Instant::now();
    let error = Client::connect(&run, PipeSuffix::Guardian, "guardian", &wait)
        .err()
        .unwrap();
    observed
        .send(())
        .expect("refusing server is still held until client observation");
    assert_eq!(
        error.code.as_deref(),
        Some("IPC_FRAME_MALFORMED"),
        "{error}"
    );
    assert!(began.elapsed() < Duration::from_secs(2));
    done.recv_timeout(wait.remaining())
        .expect("refusing server closed before deadline");
}

fn running(epoch: u32) -> EngineStatus {
    EngineStatus {
        state: EngineState::Running,
        epoch: Some(epoch),
        error: None,
    }
}

#[test]
fn notices_kept_during_call_keep_arrival_order_and_pre_wait_timestamps() {
    let wait = Deadline::after(
        "client test",
        "notices and stats answer",
        Duration::from_secs(5),
    );
    let (mut client, server) = connected("core", &wait);
    for epoch in [1, 2] {
        server
            .sender()
            .send_notification::<EngineStatusMethod>(&running(epoch), SendWait::Until(wait.until()))
            .unwrap();
    }
    let answer = client.call::<SessionStatsMethod>(&Empty {}, &wait).unwrap();
    thread::sleep(Duration::from_millis(200));
    wait.check().unwrap();
    let before_wait = qpc(&wait).unwrap();
    let frequency = hello(&wait).unwrap().qpc_frequency;
    for epoch in [1, 2] {
        let notice = client.notice::<EngineStatusMethod>(&wait).unwrap();
        assert_eq!(notice.value.epoch, Some(epoch));
        assert!(notice.qpc <= answer.qpc);
        assert!(notice.qpc < before_wait);
        assert!(
            before_wait - notice.qpc >= frequency / 5,
            "arrival stamp must predate the 200ms queue delay"
        );
    }
    client.close(&wait).unwrap();
    server.close(Duration::ZERO);
}

#[test]
fn a_notice_that_arrives_while_nobody_waits_keeps_its_arrival_stamp() {
    let wait = Deadline::after("client test", "unread notice", Duration::from_secs(5));
    let (mut client, server) = connected("core", &wait);
    let (send, arrived) = mpsc::channel();
    client
        .set_notice_observer(
            Some(std::sync::Arc::new(move |_| {
                let _ = send.send(());
            })),
            &wait,
        )
        .unwrap();
    let before = qpc(&wait).unwrap();
    server
        .sender()
        .send_notification::<EngineStatusMethod>(&running(1), SendWait::Until(wait.until()))
        .unwrap();
    arrived.recv_timeout(wait.remaining()).unwrap();
    let after = qpc(&wait).unwrap();
    let notice = client.notice::<EngineStatusMethod>(&wait).unwrap();
    // A stamp taken when the wait finds the notice would lie after both.
    assert!(
        before <= notice.qpc && notice.qpc <= after,
        "stamp {} outside {before}..{after}",
        notice.qpc
    );
    client.close(&wait).unwrap();
    server.close(Duration::ZERO);
}

#[test]
fn notice_observer_collects_before_a_delayed_consumer_and_can_be_removed() {
    let wait = Deadline::after(
        "notice observer",
        "arrival evidence",
        Duration::from_secs(5),
    );
    let (mut client, server) = connected("core", &wait);
    let (send, receive) = mpsc::channel();
    client
        .set_notice_observer(
            Some(std::sync::Arc::new(move |notice| {
                let _ = send.send(notice.qpc);
            })),
            &wait,
        )
        .unwrap();
    server
        .sender()
        .send_notification::<EngineStatusMethod>(&running(1), SendWait::Until(wait.until()))
        .unwrap();
    let arrival = receive.recv_timeout(wait.remaining()).unwrap();
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        client.notice::<EngineStatusMethod>(&wait).unwrap().qpc,
        arrival
    );
    client.set_notice_observer(None, &wait).unwrap();
    server
        .sender()
        .send_notification::<EngineStatusMethod>(&running(2), SendWait::Until(wait.until()))
        .unwrap();
    assert_eq!(
        client
            .notice::<EngineStatusMethod>(&wait)
            .unwrap()
            .value
            .epoch,
        Some(2)
    );
    assert!(receive.try_recv().is_err());
    client.close(&wait).unwrap();
    server.close(Duration::ZERO);
}

#[test]
fn a_panicking_notice_observer_becomes_a_named_client_error() {
    let wait = Deadline::after(
        "notice observer control",
        "returned client error",
        Duration::from_secs(5),
    );
    let (mut client, server) = connected("core", &wait);
    client
        .set_notice_observer(
            Some(std::sync::Arc::new(|_| panic!("observer control"))),
            &wait,
        )
        .unwrap();
    server
        .sender()
        .send_notification::<EngineStatusMethod>(&running(1), SendWait::Until(wait.until()))
        .unwrap();
    assert_eq!(
        client
            .notice::<EngineStatusMethod>(&wait)
            .unwrap_err()
            .detail,
        "notice observer panicked"
    );
    client.close(&wait).unwrap();
    server.close(Duration::ZERO);
}

/// A guardian over memory that answers diag.jobMembers with each answer in turn and then repeats
/// the last. The thread returns the number of calls once the client has gone.
fn fake_guardian(
    answers: Vec<Vec<JobMember>>,
    wait: &Deadline,
) -> (Client, thread::JoinHandle<usize>) {
    let (client, server) = connected("guardian", wait);
    let until = wait.until();
    let calls = thread::spawn(move || {
        let mut calls = 0;
        while let Some(event) = server.next_event(Some(until)) {
            match event {
                ConnectionEvent::Event(Event::Message(Envelope::Request {
                    id, method, ..
                })) if method == DIAG_JOB_MEMBERS => {
                    let members = answers[calls.min(answers.len() - 1)].clone();
                    calls += 1;
                    server
                        .sender()
                        .send_response::<DiagJobMembersMethod>(
                            id,
                            &JobMembers {
                                members,
                                skipped: vec![],
                            },
                            SendWait::NoWait,
                        )
                        .unwrap();
                }
                ConnectionEvent::Ended(_) => break,
                _ => {}
            }
        }
        server.close(Duration::ZERO);
        calls
    });
    (client, calls)
}
/// This process under a made-up image name, so that only the fake answer can name it.
fn own(start: &str) -> JobMember {
    JobMember {
        pid: std::process::id(),
        process_start_time: start.into(),
        in_our_job: true,
        in_any_job: true,
        image_name: Some("made-up.exe".into()),
        private_bytes: None,
        errors: vec![],
    }
}
fn made_up() -> [ExpectedProgram; 1] {
    [ExpectedProgram::new("made-up.exe", 1)]
}

#[test]
fn capture_asks_until_two_answers_agree_and_leaves_out_a_member_that_is_gone() {
    let wait = Deadline::after("capture control", "stable members", Duration::from_secs(5));
    let start = hello(&wait).unwrap().process_start_time;
    // Windows refuses pid 0 with ERROR_INVALID_PARAMETER, the result for a process that is gone.
    let mut gone = own("1");
    gone.pid = 0;
    gone.image_name = Some("gone.exe".into());
    let (mut client, calls) =
        fake_guardian(vec![vec![own(&start)], vec![own(&start), gone]], &wait);
    let held = HeldMembers::capture(&mut client, &made_up(), &wait).unwrap();
    client.close(&wait).unwrap();
    assert_eq!(calls.join().unwrap(), 3);
    assert_eq!(held.members.len(), 1);
    assert_eq!(held.members[0].pid, std::process::id());
    assert_eq!(held.members[0].image, "made-up.exe");
}

#[test]
fn any_other_failure_to_open_a_member_is_an_error_with_call_and_number() {
    let wait = Deadline::after("capture control", "stable members", Duration::from_secs(5));
    let start = hello(&wait).unwrap().process_start_time;
    let (mut client, calls) = fake_guardian(vec![vec![own(&start)]], &wait);
    let error = HeldMembers::capture_with(
        &mut client,
        &made_up(),
        |_| Err(std::io::Error::from_raw_os_error(5)),
        &wait,
    )
    .unwrap_err();
    assert!(
        error.detail.contains("OpenProcess job member: Win32 5"),
        "{error}"
    );
    client.close(&wait).unwrap();
    calls.join().unwrap();
}

#[test]
fn a_creation_time_that_differs_once_is_asked_again_and_left_out() {
    let wait = Deadline::after("capture control", "stable members", Duration::from_secs(5));
    let start = hello(&wait).unwrap().process_start_time;
    let wrong = (start.parse::<u64>().unwrap() + 1).to_string();
    let (mut client, calls) = fake_guardian(
        vec![vec![own(&start), own(&wrong)], vec![own(&start)]],
        &wait,
    );
    let held = HeldMembers::capture(&mut client, &made_up(), &wait).unwrap();
    client.close(&wait).unwrap();
    assert_eq!(calls.join().unwrap(), 3);
    assert_eq!(held.members.len(), 1);
    assert_eq!(held.members[0].start, start);
}

#[test]
fn a_creation_time_that_differs_in_both_stable_answers_is_an_error() {
    let wait = Deadline::after("capture control", "stable members", Duration::from_secs(5));
    let start = hello(&wait).unwrap().process_start_time;
    let wrong = (start.parse::<u64>().unwrap() + 1).to_string();
    let (mut client, calls) = fake_guardian(vec![vec![own(&start), own(&wrong)]], &wait);
    let error = HeldMembers::capture(&mut client, &made_up(), &wait).unwrap_err();
    assert_eq!(
        error.detail,
        format!("job member identity differs: pid {}", std::process::id())
    );
    client.close(&wait).unwrap();
    assert_eq!(calls.join().unwrap(), 2);
}
