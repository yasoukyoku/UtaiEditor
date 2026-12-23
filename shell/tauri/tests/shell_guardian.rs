// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell under a guardian that the test plays, up to the point where it ends: what the guardian has heard by then, and
//! the exit code. None of these starts gets as far as the web engine, so none has a window.
#[path = "../../../crates/utai-crash/tests/support/children.rs"]
mod children;
#[path = "../../../crates/utai-crash/tests/support/mod.rs"]
mod support;

use children::{Ended, Folder, run};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use utai_crash::SOCKET_VARIABLE;
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, RunId,
    pipe::{PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{
    constants::*,
    types::{Hello, ProtocolVersion, Role},
};

/// Below the time that a test waits for the end of a child.
const LONG: Duration = Duration::from_secs(20);
const FOLDER_VARIABLE: &str = "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER";
const RUNTIME_FILES: [&str; 2] = [
    "msedgewebview2.exe",
    "EBWebView/x64/EmbeddedBrowserWebView.dll",
];

/// A copy of the shell in a folder of its own, with files where its web engine would be.
struct Program {
    folder: Folder,
    run: RunId,
}
impl Program {
    fn new() -> Self {
        let folder = Folder::new();
        fs::copy(env!("CARGO_BIN_EXE_utai-ui"), folder.0.join("utai-ui.exe")).unwrap();
        for file in RUNTIME_FILES {
            let path = folder.0.join("webview2").join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"").unwrap();
        }
        let run = RunId::generate().unwrap();
        Self { folder, run }
    }
    /// The shell as the guardian starts it. Without a page of the UI it ends before the web engine at the latest.
    fn command(&self) -> Command {
        let folder = &self.folder.0;
        let pipe = format!("{PIPE_PREFIX}{}-{PIPE_GUARDIAN_SUFFIX}", self.run);
        let mut command = Command::new(folder.join("utai-ui.exe"));
        command
            .env_remove(SOCKET_VARIABLE)
            .env("UTAI_RUN_ID", self.run.as_str())
            .env("UTAI_INSTANCE", "shell-a")
            .env("UTAI_APP_ROOT", folder)
            .env("UTAI_LOG_DIR", folder.join("logs"))
            .env("UTAI_PIPE_GUARDIAN", pipe)
            .env(FOLDER_VARIABLE, folder.join("webview2"));
        command
    }
    fn pipe(&self) -> PipeName {
        PipeName::new(&self.run, PipeSuffix::Guardian)
    }
    /// The last line of its log.
    fn last_line(&self) -> Value {
        let log = self
            .folder
            .0
            .join("logs")
            .join(format!("shell-a.{}.0.jsonl", &self.run.as_str()[..8]));
        let log = fs::read_to_string(log).unwrap();
        serde_json::from_str(log.lines().last().unwrap()).unwrap()
    }
}

fn hello() -> Hello {
    Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role("guardian".into()),
        instance: "guardian".into(),
        pid: std::process::id(),
        process_start_time: "0".into(),
        build_id: "test".into(),
        capabilities: vec![],
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: 10_000_000,
    }
}

/// Runs the shell to its end. Returns how it ended and the notifications that came until the link ended.
fn under_a_guardian(program: &Program, command: Command) -> (Ended, Vec<(String, Value)>) {
    let mut listener = PipeListener::new(program.pipe(), "guardian", None).unwrap();
    let run_id = program.run.clone();
    let guardian = thread::spawn(move || {
        let until = Instant::now() + LONG;
        let stream = listener.accept(Some(until)).unwrap().expect("no shell");
        let none: [String; 0] = [];
        let options = ConnectionOptions::default();
        let check = |_: &Hello, _| Ok(());
        let link = Connection::server(stream, hello(), none, None, run_id, check, options).unwrap();
        let mut heard = Vec::new();
        loop {
            match link.next_event(Some(until)).expect("the link goes on") {
                ConnectionEvent::Event(Event::Message(Envelope::Notification {
                    method,
                    params,
                })) => heard.push((method, params)),
                ConnectionEvent::Ended(_) => return heard,
                _ => {}
            }
        }
    });
    let ended = run(command);
    (ended, guardian.join().unwrap())
}

#[test]
fn a_refusal_reaches_the_guardian_before_the_shell_ends() {
    let missing = Program::new();
    fs::remove_file(missing.folder.0.join("webview2").join(RUNTIME_FILES[0])).unwrap();
    let foreign = Program::new();
    for (program, variable, exit, code) in [
        (
            &missing,
            "UTAI_TEST_NOTHING",
            SHELL_RUNTIME_MISSING_EXIT,
            "SHELL_RUNTIME_MISSING",
        ),
        (
            &foreign,
            "WEBVIEW2_RELEASE_CHANNELS",
            SHELL_PIN_REFUSED_EXIT,
            "SHELL_PIN_CHECK_FAILED",
        ),
    ] {
        let mut command = program.command();
        command.env(variable, "1");
        let (ended, heard) = under_a_guardian(program, command);
        assert_eq!(ended.code(), exit as u32, "{}", ended.errors);
        let [(method, params)] = &heard[..] else {
            panic!("{heard:?}");
        };
        assert_eq!(method, "shell.refused");
        assert_eq!(params["error"]["code"], code);
        let line = program.last_line();
        assert_eq!(line["evt"], "shell.refused");
        assert_eq!(line["f"]["error"], params["error"]);
        assert_eq!(line["f"].get("step"), None);
    }
}

#[test]
fn a_failure_is_no_refusal_and_names_the_step_that_was_open() {
    let program = Program::new();
    // A path that is there but has no name in a file system stands for one that cannot be read.
    let unreadable = Path::new(r"\\.\NUL");
    let runtime = program.folder.0.join("webview2");
    for (folder, detail) in [
        (runtime.as_path(), "the pages of the UI are missing"),
        (unreadable, r"\\.\NUL cannot be read: "),
    ] {
        let mut command = program.command();
        command.env(FOLDER_VARIABLE, folder);
        let (ended, heard) = under_a_guardian(&program, command);
        assert_eq!(ended.code(), 1, "{}", ended.errors);
        assert_eq!(heard, []);
        let log = program.folder.0.join("logs");
        let line = program.last_line();
        assert_eq!(line["evt"], "shell.failed");
        assert_eq!(line["code"], "SHELL_WINDOW_FAILED");
        assert_eq!(line["f"]["step"], "preparation");
        let said = line["f"]["error"]["englishDetail"].as_str().unwrap();
        assert!(said.starts_with(detail), "{said}");
        // The next start has the first log file of its own.
        fs::remove_dir_all(log).unwrap();
    }
}

#[test]
fn a_shell_whose_guardian_is_not_there_ends_with_a_failure() {
    let program = Program::new();
    // The guardian takes the connection and goes.
    let mut listener = PipeListener::new(program.pipe(), "guardian", None).unwrap();
    let guardian = thread::spawn(move || {
        let stream = listener.accept(Some(Instant::now() + LONG)).unwrap();
        drop(stream.expect("no shell"));
    });
    let ended = run(program.command());
    guardian.join().unwrap();
    assert_eq!(ended.code(), 1, "{}", ended.errors);
    let line = program.last_line();
    assert_eq!(line["evt"], "shell.failed");
    let said = line["f"]["error"]["englishDetail"].as_str().unwrap();
    assert!(said.starts_with("the link to the guardian: "), "{said}");

    // The name of another pipe.
    fs::remove_dir_all(program.folder.0.join("logs")).unwrap();
    let mut command = program.command();
    command.env("UTAI_PIPE_GUARDIAN", "other");
    let ended = run(command);
    assert_eq!(ended.code(), 1, "{}", ended.errors);
    let error = &program.last_line()["f"]["error"];
    assert_eq!(
        *error,
        json!({
            "code": "SHELL_WINDOW_FAILED",
            "params": {},
            "englishDetail": "UTAI_PIPE_GUARDIAN does not name the guardian pipe of UTAI_RUN_ID",
        })
    );
}
