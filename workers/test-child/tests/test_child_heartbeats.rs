// SPDX-License-Identifier: GPL-3.0-or-later
//! What the guardian hears of a process that stops beating, on command or because its main thread hangs.
mod support;
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, RunId, envelope,
    pipe::{PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{constants::*, methods::*, types::*};

/// For everything that has to happen. The watchdog of the child ends it after 60 s.
const SOON: Duration = Duration::from_secs(30);
/// More than two intervals, so that a process that beats is heard within it.
const QUIET: Duration = Duration::from_millis(2 * HEARTBEAT_INTERVAL_MS + 500);
const TICKS_PER_MS: i64 = 10_000;

#[derive(Debug)]
enum Heard {
    Beat(Heartbeat),
    Done,
    Ended,
}

/// test-child and the server to which it is connected.
struct Session {
    child: support::Guard,
    heard: Receiver<Heard>,
    lines: Receiver<String>,
    commands: PathBuf,
}

impl Session {
    /// `{commands}` in the arguments is the file with the commands.
    fn start(args: &[&str]) -> Self {
        let run = RunId::generate().unwrap();
        let commands = std::env::temp_dir().join(format!("test-child-{run}.commands"));
        let mut listener =
            PipeListener::new(PipeName::new(&run, PipeSuffix::Guardian), "guardian", None).unwrap();
        let child = support::Guard::spawn(
            Command::new(env!("CARGO_BIN_EXE_test-child"))
                .args(args.iter().map(|arg| match *arg {
                    "{commands}" => commands.as_os_str(),
                    arg => arg.as_ref(),
                }))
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
        let stdout = child.child.lock().unwrap().stdout.take().unwrap();
        let (line, lines) = mpsc::channel();
        thread::spawn(move || {
            for text in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = line.send(text);
            }
        });
        let (hear, heard) = mpsc::channel();
        thread::spawn(move || {
            let stream = listener.accept(Some(Instant::now() + SOON)).unwrap();
            let connection = Connection::server(
                stream.expect("child connect deadline"),
                Hello {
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
                },
                [],
                None,
                run,
                |_: &Hello, _: Option<u32>| Ok(()),
                ConnectionOptions::default(),
            )
            .unwrap();
            // Ends with the child, which the watchdog ends at the latest.
            loop {
                let said = match connection.next_event(None) {
                    Some(ConnectionEvent::Event(Event::Message(
                        message @ Envelope::Notification { .. },
                    ))) => match envelope::typed_params::<SessionHeartbeatMethod>(&message, "test")
                    {
                        Ok(beat) => Heard::Beat(beat),
                        Err(_) => Heard::Done,
                    },
                    Some(ConnectionEvent::Ended(_)) | None => {
                        let _ = hear.send(Heard::Ended);
                        break;
                    }
                    _ => continue,
                };
                let _ = hear.send(said);
            }
            connection.close(Duration::ZERO);
        });
        Self {
            child,
            heard,
            lines,
            commands,
        }
    }

    fn beat(&self) -> Heartbeat {
        match self.heard.recv_timeout(SOON) {
            Ok(Heard::Beat(beat)) => beat,
            other => panic!("expected a heartbeat, got {other:?}"),
        }
    }

    fn line(&self) -> String {
        self.lines.recv_timeout(SOON).unwrap()
    }

    /// Returns when the child has taken the command.
    fn command(&self, command: &str) {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.commands)
            .unwrap();
        file.write_all(format!("{command}\n").as_bytes()).unwrap();
        assert_eq!(self.line(), format!("command {command}"));
    }

    /// The last heartbeat that was on its way, if there was one. None comes after it for longer than two intervals.
    fn last_beat(&self) -> Option<Heartbeat> {
        let deadline = Instant::now() + 4 * QUIET;
        let mut last = None;
        loop {
            match self.heard.recv_timeout(QUIET) {
                Ok(Heard::Beat(beat)) => last = Some(beat),
                Err(RecvTimeoutError::Timeout) => return last,
                other => panic!("the session said {other:?}"),
            }
            assert!(Instant::now() < deadline, "the process goes on beating");
        }
    }

    /// Ends the child in order.
    fn done(self) {
        self.command("done");
        while let Heard::Beat(_) = self.heard.recv_timeout(SOON).unwrap() {}
        assert_eq!(self.child.wait().code(), Some(0));
        fs::remove_file(&self.commands).unwrap();
    }
}

#[test]
fn a_silent_child_beats_again_on_command() {
    let session = Session::start(&["connect", "--commands", "{commands}"]);
    let first = session.beat();
    let second = session.beat();
    assert_eq!((first.seq, second.seq), (1, 2));
    session.command("silent");
    let last = session.last_beat().unwrap_or(second);
    session.command("beat");
    let again = session.beat();
    assert_eq!(again.seq, last.seq + 1);
    assert_eq!(again.busy, None);
    // And from now on by itself.
    assert_eq!(session.beat().seq, last.seq + 2);
    session.done();
}

#[test]
fn an_announcement_is_the_last_beat_until_the_next_command() {
    let session = Session::start(&["connect", "--commands", "{commands}"]);
    session.command("busy 3600000");
    // Others were on their way.
    let announced = std::iter::repeat_with(|| session.beat())
        .find(|beat| beat.busy.is_some())
        .unwrap();
    let busy = announced.busy.unwrap();
    assert_eq!(
        busy.until_qpc - announced.sent_qpc,
        3_600_000 * TICKS_PER_MS
    );
    assert_eq!(session.last_beat(), None);
    session.command("beat");
    assert_eq!(session.beat().busy, None);
    session.done();
}

#[test]
fn a_thread_that_hangs_for_ever_has_beaten_once() {
    for mode in ["busyLoop", "holdLock"] {
        let session = Session::start(&[mode]);
        let line = session.line();
        let words: Vec<_> = line.split(' ').collect();
        assert!(
            matches!(words[..], ["trigger", thread, named] if named == mode && thread.parse::<u32>().is_ok()),
            "{line}"
        );
        assert_eq!(session.beat().seq, 1);
        assert_eq!(session.last_beat(), None);
        assert!(
            session
                .child
                .child
                .lock()
                .unwrap()
                .try_wait()
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn a_long_call_delays_the_next_beat() {
    let time = QUIET.as_millis().to_string();
    let session = Session::start(&["longNativeCall", &time, "--commands", "{commands}"]);
    let first = session.beat();
    let second = session.beat();
    assert_eq!((first.seq, second.seq), (1, 2));
    // Both times are those of the child. Windows may end the call a little early.
    let between = (second.sent_qpc - first.sent_qpc) / TICKS_PER_MS;
    assert!(between > 2 * HEARTBEAT_INTERVAL_MS as i64, "{between} ms");
    assert!(session.line().ends_with(&format!(" longNativeCall {time}")));
    session.done();
}

#[test]
fn an_unknown_command_ends_the_child() {
    let session = Session::start(&["connect", "--commands", "{commands}"]);
    fs::write(&session.commands, "sleep\n").unwrap();
    assert_eq!(session.line(), "runtime-failed unknown command sleep");
    assert_eq!(session.child.wait().code(), Some(3));
    fs::remove_file(&session.commands).unwrap();
}

#[test]
fn a_mode_that_never_comes_back_takes_no_option() {
    for (args, error) in [
        (
            &["busyLoop", "--done-after-ms", "1"][..],
            "unexpected argument",
        ),
        (&["holdLock", "--commands", "x"], "unexpected argument"),
        (&["longNativeCall"], "longNativeCall needs a time"),
        (&["longNativeCall", "x"], "invalid time of a call"),
    ] {
        let child = support::Guard::spawn(
            Command::new(env!("CARGO_BIN_EXE_test-child"))
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
        );
        assert_eq!(child.wait().code(), Some(2), "{args:?}");
        // A child that wants to connect ends with 2 as well, because nothing here names a pipe.
        let mut said = String::new();
        let stderr = child.child.lock().unwrap().stderr.take();
        stderr.unwrap().read_to_string(&mut said).unwrap();
        assert_eq!(said.trim_end(), error, "{args:?}");
    }
}
