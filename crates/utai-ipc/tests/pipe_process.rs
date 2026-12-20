// SPDX-License-Identifier: MIT OR Apache-2.0
#![cfg(windows)]
mod support;
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    pipe::*,
    transport::{DeadlineRead, DeadlineWrite},
};
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn child(mode: &str, run: &RunId) -> (ChildGuard, BufReader<std::process::ChildStdout>) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_process_helper", "--nocapture"])
        .env("UTAI_PIPE_CHILD", mode)
        .env("UTAI_PIPE_RUN", run.as_str())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn pipe test child");
    let output = BufReader::new(child.stdout.take().unwrap());
    (ChildGuard(child), output)
}
fn ready(output: &mut impl BufRead) {
    loop {
        let mut line = String::new();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "child exited before ready"
        );
        if line.trim() == "READY" {
            return;
        }
    }
}
#[test]
fn child_process_helper() {
    let Ok(mode) = std::env::var("UTAI_PIPE_CHILD") else {
        return;
    };
    let run = RunId::parse(&std::env::var("UTAI_PIPE_RUN").unwrap()).unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    if mode == "listener" {
        let listener = PipeListener::new(name, "guardian", None).unwrap();
        println!("READY");
        std::io::stdout().flush().unwrap();
        let mut buffer = [0];
        let _ = std::io::stdin().read(&mut buffer);
        drop(listener);
        return;
    }
    let stream = connect(&name, "test", Some("guardian"), None).unwrap();
    let closer = stream.closer();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut bytes);
        closer.close();
    });
    let (mut reader, mut writer, _) = stream.split();
    writer
        .write_all(b"Content-Length: 1000\r\n\r\n{", None)
        .unwrap();
    println!("READY");
    std::io::stdout().flush().unwrap();
    let _ = reader.read(&mut [0], None);
}
#[test]
fn child_killed_mid_frame_and_listener_accepts_next() {
    let _watchdog = support::Watchdog::new("killed pipe client", Duration::from_secs(20));
    let run = RunId::generate().unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let (mut child, mut output) = child("partial", &run);
    ready(&mut output);
    let stream = listener.accept(None).unwrap().unwrap();
    let (mut reader, _, _) = stream.split();
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let start = Instant::now();
    let mut bytes = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        let n = reader
            .read(&mut buffer, Some(Instant::now() + Duration::from_secs(1)))
            .unwrap();
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(bytes, b"Content-Length: 1000\r\n\r\n{");
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    assert!(listener.accept(None).unwrap().is_some());
    drop(client);
    println!("killed child partial frame=1, next client accepted=1");
}
#[test]
fn killed_server_releases_name_with_old_client_alive() {
    let _watchdog =
        support::Watchdog::new("killed pipe server name reuse", Duration::from_secs(20));
    let run = RunId::generate().unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let (mut server, mut output) = child("listener", &run);
    ready(&mut output);
    let old_client = connect(&name, "test", Some("guardian"), None).unwrap();
    server.0.kill().unwrap();
    server.0.wait().unwrap();
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    assert!(listener.accept(None).unwrap().is_some());
    drop((old_client, client));
    println!("server killed with old client held=1, replacement listener accepted=1");
}
/// In one process the server's pid cannot be told from the client's; here the listener is a
/// child process, so only the pid of the pipe's server passes.
#[test]
fn connect_handle_gives_the_pid_of_a_server_in_another_process() {
    let _watchdog = support::Watchdog::new(
        "connect_handle pid of a child server",
        Duration::from_secs(20),
    );
    let run = RunId::generate().unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let (server, mut output) = child("listener", &run);
    ready(&mut output);
    let deadline = Some(Instant::now() + Duration::from_secs(5));
    let (handle, pid) = connect_handle(&name, "test", Some("guardian"), deadline).unwrap();
    assert_eq!(pid, server.0.id());
    assert_ne!(pid, std::process::id());
    drop((handle, server));
    println!("connect_handle: pid of a server in a child process=1");
}
