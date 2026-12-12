// SPDX-License-Identifier: MIT OR Apache-2.0
#![cfg(windows)]
#![deny(clippy::undocumented_unsafe_blocks)]
#[allow(
    dead_code,
    reason = "Shared helpers are used by separate test binaries"
)]
#[path = "support/runner.rs"]
mod suite;
mod support;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use utai_ipc::{pipe::*, *};
use utai_protocol::methods::*;
static SERIAL: Mutex<()> = Mutex::new(());
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn spawn(
    mode: &str,
    run: &RunId,
    minor: u16,
) -> (ChildGuard, BufReader<std::process::ChildStdout>) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_process_helper", "--nocapture"])
        .env("UTAI_CONNECTION_CHILD", mode)
        .env("UTAI_CONNECTION_RUN", run.as_str())
        .env("UTAI_CONNECTION_MINOR", minor.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn connection test child");
    let stdout = BufReader::new(child.stdout.take().unwrap());
    (ChildGuard(child), stdout)
}
fn marker(output: &mut impl BufRead, prefix: &str) -> String {
    loop {
        let mut line = String::new();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "child exited before marker"
        );
        if line.starts_with(prefix) {
            return line;
        }
    }
}
fn pipe_pair() -> (PipeStream, PipeStream) {
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let a = connect(&name, "test", Some("guardian"), None).unwrap();
    let b = listener.accept(None).unwrap().unwrap();
    (a, b)
}
fn process_handles() -> u32 {
    let mut count = 0;
    use windows_sys::Win32::System::Threading::*;
    // SAFETY: The current-process pseudo-handle is valid and count is writable.
    let result = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
    assert_ne!(
        result,
        0,
        "GetProcessHandleCount: Win32 {:?}",
        std::io::Error::last_os_error().raw_os_error()
    );
    count
}
#[test]
fn child_process_helper() {
    let Ok(mode) = std::env::var("UTAI_CONNECTION_CHILD") else {
        return;
    };
    let _guard = support::Watchdog::new("connection child", Duration::from_secs(90));
    if mode == "handles" {
        std::thread::spawn(|| {
            let mut bytes = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut bytes);
            std::process::exit(0);
        });
        let round = || {
            let (a, b) = pipe_pair();
            let run = RunId::generate().unwrap();
            let server = Connection::server(
                b,
                suite::hello("guardian", 1024),
                [],
                Some("test"),
                run.clone(),
                |_, _| Ok(()),
                Default::default(),
            )
            .unwrap();
            let client = Connection::client(
                a,
                suite::hello("test", 1024),
                [],
                Some("guardian"),
                Some(run),
                Default::default(),
            )
            .unwrap();
            suite::ready(&client);
            suite::ready(&server);
            client.close(Duration::ZERO);
            server.close(Duration::ZERO);
        };
        for _ in 0..10 {
            round();
        }
        let before = process_handles();
        for _ in 0..200 {
            round();
        }
        let after = process_handles();
        println!("COUNTS before={before} after={after} connections=200 warmup=10");
        assert!(after <= before + 8, "connection handles leaked");
        return;
    }
    let run = RunId::parse(&std::env::var("UTAI_CONNECTION_RUN").unwrap()).unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let io = connect(&name, "test", Some("guardian"), None).unwrap();
    let minor: u16 = std::env::var("UTAI_CONNECTION_MINOR")
        .unwrap()
        .parse()
        .unwrap();
    if mode == "partial" {
        use utai_ipc::transport::Transport;
        let mut parts = io.into_parts();
        let closer = parts.closer.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = std::io::stdin().read_to_end(&mut bytes);
            closer.close();
        });
        let mut endpoint = Endpoint::new(10000, 0, "test", Some("guardian"));
        let hello = endpoint
            .send_request::<SessionHelloMethod>(Id::Number(0), &suite::hello("test", 10000))
            .unwrap();
        parts.writer.write_all(&hello, None).unwrap();
        let mut buffer = [0; 4096];
        loop {
            let n = parts.reader.read(&mut buffer, None).unwrap();
            assert_ne!(n, 0);
            if endpoint
                .feed(&buffer[..n])
                .iter()
                .any(|e| matches!(e, Event::Message(Envelope::Response { .. })))
            {
                break;
            }
        }
        parts
            .writer
            .write_all(b"Content-Length: 1000\r\n\r\n{", None)
            .unwrap();
        println!("READY");
        std::io::stdout().flush().unwrap();
        let _ = parts.reader.read(&mut [0], None);
        return;
    }
    let mut hello = suite::hello("test", 10000);
    hello.protocol.minor = minor;
    let connection = Arc::new(
        Connection::client(
            io,
            hello,
            [],
            Some("guardian"),
            Some(run),
            Default::default(),
        )
        .unwrap(),
    );
    let monitor = connection.clone();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut bytes);
        monitor.close(Duration::ZERO);
    });
    let ready = suite::ready(&connection);
    println!("NEGOTIATED {}", ready.negotiated.minor);
    std::io::stdout().flush().unwrap();
    connection
        .sender()
        .send_notification::<SessionHeartbeatMethod>(
            &suite::heartbeat(minor as u64, 0),
            SendWait::UntilEnd,
        )
        .unwrap();
    connection
        .sender()
        .send_notification::<SessionDoneMethod>(&utai_protocol::types::Empty {}, SendWait::UntilEnd)
        .unwrap();
    assert_eq!(connection.close(Duration::from_secs(1)), 0);
}
#[test]
fn different_minors_across_processes_both_ways() {
    let _serial = SERIAL.lock().unwrap();
    let _guard =
        support::Watchdog::new("minor negotiation child processes", Duration::from_secs(30));
    for (client_minor, server_minor) in [(0, 1), (1, 0)] {
        let run = RunId::generate().unwrap();
        let name = PipeName::new(&run, PipeSuffix::Guardian);
        let mut listener = PipeListener::new(name, "guardian", Some("test")).unwrap();
        let (mut child, mut output) = spawn("minor", &run, client_minor);
        let mut local = suite::hello("guardian", 10000);
        local.protocol.minor = server_minor;
        let server = Connection::server(
            listener.accept(None).unwrap().unwrap(),
            local,
            [],
            Some("test"),
            run,
            |_, pid| {
                assert!(pid.is_some());
                Ok(())
            },
            Default::default(),
        )
        .unwrap();
        assert_eq!(suite::ready(&server).negotiated.minor, 0);
        assert_eq!(marker(&mut output, "NEGOTIATED").trim(), "NEGOTIATED 0");
        let mut done = false;
        loop {
            match server.next_event(None).unwrap() {
                ConnectionEvent::Event(Event::Message(Envelope::Notification {
                    method, ..
                })) if method == SESSION_DONE => done = true,
                ConnectionEvent::Ended(reason) => {
                    assert!(done);
                    assert!(matches!(reason, EndReason::PeerClosed(_)));
                    break;
                }
                _ => {}
            }
        }
        assert!(child.0.wait().unwrap().success());
        server.close(Duration::ZERO);
    }
    println!("cross-process minor negotiation directions=2");
}
#[test]
fn killed_peer_mid_frame_delivers_final_and_next_client_works() {
    let _serial = SERIAL.lock().unwrap();
    let _guard = support::Watchdog::new("killed established connection", Duration::from_secs(20));
    let run = RunId::generate().unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let (mut child, mut output) = spawn("partial", &run, 1);
    let server = Connection::server(
        listener.accept(None).unwrap().unwrap(),
        suite::hello("guardian", 10000),
        [],
        None,
        run,
        |_, _| Ok(()),
        Default::default(),
    )
    .unwrap();
    suite::ready(&server);
    marker(&mut output, "READY");
    let start = Instant::now();
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    assert!(matches!(
        suite::ended(&server),
        EndReason::TruncatedFrame(_)
    ));
    assert!(start.elapsed() < Duration::from_secs(1));
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    assert!(listener.accept(None).unwrap().is_some());
    drop(client);
    server.close(Duration::ZERO);
}
#[test]
fn two_hundred_connections_do_not_leak_handles() {
    let _serial = SERIAL.lock().unwrap();
    let _guard = support::Watchdog::new("handle-count child", Duration::from_secs(90));
    let (mut child, mut output) = spawn("handles", &RunId::generate().unwrap(), 1);
    let counts = marker(&mut output, "COUNTS");
    print!("{counts}");
    assert!(child.0.wait().unwrap().success());
}
