// SPDX-License-Identifier: GPL-3.0-or-later
//! Tells the user what became of the interface (docs/dev/report-window.md): the process `UtaiEditor.exe --report`, a
//! child of the guardian with a window, and the same window of a guardian that could not start and so has no child.
mod state;
mod texts;
mod window;

use crate::{
    plan::Entry,
    runtime::{Shared, call_error, diagnostics, io_error, log_shutdown_level, write_log},
    server,
};
use serde_json::{Value, json};
use state::Button;
#[cfg(test)]
pub use state::tests::refusal;
pub use state::{Facts, Shell, State, View, state};
use std::{
    cell::{Cell, OnceCell},
    io::{self, Write},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};
use texts::Language;
use utai_crash::{AfterPanic, DumpOutcome, PanicEvent, StartReport, shutdown::ShutdownLevel};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event as Incoming, PeerHello, RunId,
    SendWait, envelope,
    pipe::{self, PipeName, PipeSuffix},
};
use utai_log::{Level, Logger};
use utai_protocol::{constants::*, methods::*, types::*};
pub use window::signs_out;
use window::{Event, Window};
use windows_sys::Win32::System::{
    Performance::QueryPerformanceCounter,
    Threading::{GetStartupInfoW, STARTF_USESTDHANDLES, STARTUPINFOW},
};

/// The guardian makes its pipe before it starts a child, so this is only a limit.
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
const CONNECT_AGAIN: Duration = Duration::from_millis(20);
/// How long the goodbye may take to go out.
const CLOSE_LIMIT: Duration = Duration::from_millis(200);
/// The exit code of a panic, which is that of core and of the standard library.
const PANIC_EXIT: i32 = 101;

/// A guardian that could not start: no child has run, and the guardian itself says so.
pub struct NotStarted {
    /// Nothing for wrong arguments, which a user cannot do anything about.
    pub error: Option<ErrorObject>,
    /// A file of the program itself is missing or damaged.
    pub incomplete: bool,
    pub root: Option<PathBuf>,
    /// Missing if the log could not be opened either.
    pub shared: Option<Arc<Shared>>,
}

impl NotStarted {
    /// Shows the window if somebody is there to see it, and returns once the user has closed it.
    pub fn tell(self) {
        if let (None, Some(error)) = (&self.shared, &self.error) {
            // Without a log nobody else has the reason, and the window says less.
            let params = json!(error.params);
            let _ = writeln!(io::stderr(), "{} {params}", error.english_detail);
        }
        if let Err(error) = self.show() {
            let error = call_error(error);
            self.log(
                Level::Error,
                "report.failed",
                "The report window could not be shown.",
                json!({"error": error}),
                Some(&error.code),
            );
        }
    }

    fn log(&self, level: Level, evt: &str, msg: &str, fields: Value, code: Option<&str>) {
        if let Some(shared) = &self.shared {
            shared.log(level, evt, msg, fields, code);
        }
    }

    fn show(&self) -> utai_supervise::Result<()> {
        // A program that reads the streams of the guardian has started it, and that one hears of the failure from the
        // exit code. Explorer gives no streams.
        let unseen = if has_streams() {
            Some("streams")
        } else {
            window::load()?;
            // A test shows it on a desktop that nobody sees.
            window::unseen().filter(|_| !diagnostics())
        };
        if let Some(reason) = unseen {
            self.log(
                Level::Info,
                "report.notShown",
                "Nobody would see a report window, so there is none.",
                json!({"reason": reason}),
                None,
            );
            return Ok(());
        }
        let logs = self.root.as_ref().map(|root| root.join("logs"));
        let logs = logs.filter(|logs| logs.is_dir());
        let facts = Facts {
            error: self.error.clone(),
            ..Shell::Never {
                log_folder: logs.is_some(),
                incomplete: self.incomplete,
            }
            .into()
        };
        let shared = self.shared.clone();
        let owner = move |window: &Window, event| match event {
            Event::Pressed(Button::Logs) => {
                let shared = shared.clone();
                open_folder(logs.as_deref(), move |error| {
                    if let Some(shared) = shared {
                        log_failure(&shared.log, &error);
                    }
                });
            }
            Event::Pressed(Button::Exit) | Event::Closed => window.end(1),
            _ => {}
        };
        let language = Language::of_user(self.root.as_deref());
        let window = Window::new(language, Box::new(owner))?;
        let view = state(&facts).expect("a guardian that could not start says so");
        let fields = shown(&window, view.state, language);
        window.show(view);
        self.log(Level::Info, "report.shown", SHOWN, fields, None);
        window.run();
        Ok(())
    }
}

/// The report process as a child of the guardian: its entry and its program, this one. If nobody would see its window, the
/// reason for the log.
pub fn child() -> Result<(Entry, PathBuf), &'static str> {
    if has_streams() {
        return Err("streams");
    }
    let exe = std::env::current_exe().map_err(|_| "noProgram")?;
    Ok((Entry::report(exe.clone()), exe))
}

const SHOWN: &str = "The report window says something new.";
fn shown(window: &Window, state: State, language: Language) -> Value {
    json!({"state": state.id(), "language": language.tag(), "announced": window.announced})
}

fn log_failure(log: &Logger, error: &ErrorObject) {
    write_log(
        log,
        Level::Error,
        "report.failed",
        "A call of the report window failed.",
        json!({"error": error}),
        Some(&error.code),
    );
}

/// Whether the program that started this one gave it standard streams.
fn has_streams() -> bool {
    let mut startup = STARTUPINFOW::default();
    // SAFETY: The output is live, and the call cannot fail.
    unsafe { GetStartupInfoW(&mut startup) };
    startup.dwFlags & STARTF_USESTDHANDLES != 0
}

/// Opens a folder in Explorer. That loads extensions of other programs and can take long, so it has a thread of its own.
fn open_folder(folder: Option<&Path>, failed: impl FnOnce(ErrorObject) + Send + 'static) {
    let Some(folder) = folder.map(Path::to_owned) else {
        return;
    };
    // Without a thread nothing opens, and the user can press again.
    let _ = thread::Builder::new()
        .name("report folder".into())
        .spawn(move || {
            if let Err(error) = window::open(&folder) {
                failed(call_error(error));
            }
        });
}

/// What the guardian tells its child.
struct Config {
    run: RunId,
    instance: String,
    root: PathBuf,
    logs: PathBuf,
}

impl Config {
    fn from_values(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let required = |key: &str| get(key).ok_or_else(|| format!("{key} is required"));
        if required("UTAI_ROLE")? != Role::REPORT {
            return Err("UTAI_ROLE must be report".into());
        }
        let folder = |key| {
            let folder = PathBuf::from(required(key)?);
            match folder.is_absolute() {
                true => Ok(folder),
                false => Err(format!("{key} must be absolute")),
            }
        };
        Ok(Self {
            run: RunId::parse(&required("UTAI_RUN_ID")?).map_err(|_| "UTAI_RUN_ID is invalid")?,
            instance: required("UTAI_INSTANCE")?,
            root: folder("UTAI_APP_ROOT")?,
            logs: folder("UTAI_LOG_DIR")?,
        })
    }
}

/// The process `--report`. Returns its exit code.
pub fn run(capture: &StartReport) -> i32 {
    let opened = Config::from_values(|key| std::env::var(key).ok()).and_then(|config| {
        let run = config.run.as_str();
        let log = Logger::new(&config.logs, &config.instance, Role::REPORT, run);
        let log = log.map_err(|e| format!("the log could not be opened: {:?}", e.kind()))?;
        Ok((config, Arc::new(log)))
    });
    let (config, log) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            // The guardian keeps it.
            eprintln!("{error}");
            return 1;
        }
    };
    report_panics(log.clone());
    write_log(
        &log,
        Level::Info,
        "report.started",
        "The report process started.",
        json!({"diagnostics": diagnostics()}),
        None,
    );
    log_capture(&log, capture);
    log_shutdown_level(&log, ShutdownLevel::now());
    let code = serve(&config, &log).unwrap_or_else(|error| {
        log_failure(&log, &error);
        1
    });
    write_log(
        &log,
        Level::Info,
        "report.exiting",
        "The report process ends.",
        json!({"exitCode": code}),
        None,
    );
    code
}

/// Logs every panic, asks for a dump and ends the process, before the panic could unwind into Windows.
fn report_panics(log: Arc<Logger>) {
    let report = move |event: PanicEvent<'_>| {
        let (level, evt, msg) = match &event {
            PanicEvent::Panicked { .. } => (
                Level::Error,
                "report.panic",
                "A thread of the report process panicked.",
            ),
            PanicEvent::DumpEnded { outcome, .. } => (
                match outcome {
                    DumpOutcome::Acknowledged => Level::Info,
                    _ => Level::Warn,
                },
                "crash.panicDump",
                "The request for a dump of the panic is over.",
            ),
        };
        write_log(&log, level, evt, msg, event.fields(), None);
    };
    utai_crash::report_cleaned_panics(
        utai_log::without_system_text,
        report,
        AfterPanic::Exit(PANIC_EXIT),
    );
}

fn log_capture(log: &Logger, capture: &StartReport) {
    let level = match capture.complete() {
        true => Level::Info,
        false => Level::Warn,
    };
    let msg = "The report process prepared itself for a crash.";
    write_log(log, level, "crash.capture", msg, capture.fields(), None);
    if let Some((code, params)) = capture.channel.error() {
        let detail = "The guardian's dump server took no connection at the start.";
        let error = crate::runtime::error(code, params, detail);
        write_log(
            log,
            Level::Error,
            "crash.channelFailed",
            "The report process could not connect to the dump server and runs without it.",
            json!({"error": error}),
            Some(&error.code),
        );
    }
}

fn serve(config: &Config, log: &Arc<Logger>) -> Result<i32, ErrorObject> {
    // The window first: a child that is ready can show it.
    window::load().map_err(call_error)?;
    let (send, inputs) = mpsc::channel();
    let language = Language::of_user(Some(&config.root));
    let report = Rc::new(Report {
        log: log.clone(),
        logs: config.logs.clone(),
        language,
        inputs,
        link: OnceCell::new(),
        beats: Cell::new(0),
        number: Cell::new(0),
    });
    let owner = report.clone();
    let owner = move |window: &Window, event| owner.on(window, event);
    let window = Window::new(language, Box::new(owner)).map_err(call_error)?;
    let link = Arc::new(connect(config)?);
    let _ = report.link.set(link.clone());
    let (incoming, waker) = (link.clone(), window.waker());
    thread::Builder::new()
        .name("report link".into())
        .spawn(move || {
            while let Some(event) = incoming.next_event(None) {
                let is_last = matches!(event, ConnectionEvent::Ended(_));
                if send.send(event).is_err() {
                    return;
                }
                waker.wake();
                if is_last {
                    return;
                }
            }
        })
        .map_err(|e| io_error("start report link thread", e))?;
    let code = window.run();
    link.close(CLOSE_LIMIT);
    if let Ok(ready) = link.wait_ready(Some(Instant::now())) {
        let mut fields = link.link_report();
        fields["peer"] = json!(PIPE_GUARDIAN_SUFFIX);
        fields["peerPid"] = json!(match &ready.peer {
            PeerHello::Client(hello) => hello.pid,
            PeerHello::Server(hello) => hello.pid,
        });
        let msg = "The link ended with its final traffic counts.";
        write_log(log, Level::Info, "link.stats", msg, fields, None);
    }
    Ok(code)
}

fn connect(config: &Config) -> Result<Connection, ErrorObject> {
    let hello = server::hello(Role::REPORT, &config.instance)?;
    let until = Instant::now() + CONNECT_LIMIT;
    let name = PipeName::new(&config.run, PipeSuffix::Guardian);
    let peer = Some(PIPE_GUARDIAN_SUFFIX);
    let stream = loop {
        match pipe::connect(&name, Role::REPORT, peer, Some(until)) {
            Ok(stream) => break stream,
            // There is no such pipe yet.
            Err(e) if e.params.get("os_error") == Some(&json!(2)) && Instant::now() < until => {
                thread::sleep(CONNECT_AGAIN)
            }
            Err(e) => return Err(e),
        }
    };
    let options = ConnectionOptions::default();
    let link = Connection::client(stream, hello, [], peer, Some(config.run.clone()), options)?;
    let until = Instant::now() + Duration::from_millis(HANDSHAKE_TIMEOUT_MS);
    match link.wait_ready(Some(until)) {
        Ok(_) => Ok(link),
        Err(utai_ipc::SendError::Error(error)) => Err(error),
        Err(_) => Err(utai_ipc::peer_gone(
            Role::REPORT,
            "The handshake with the guardian did not finish.",
        )),
    }
}

/// The owner of the window in the process `--report`.
struct Report {
    log: Arc<Logger>,
    logs: PathBuf,
    language: Language,
    /// What comes from the guardian.
    inputs: Receiver<ConnectionEvent>,
    link: OnceCell<Arc<Connection>>,
    beats: Cell<u64>,
    /// That of the state that is shown.
    number: Cell<u32>,
}

impl Report {
    fn log(&self, level: Level, evt: &str, msg: &str, fields: Value) {
        write_log(&self.log, level, evt, msg, fields, None);
    }

    fn on(&self, window: &Window, event: Event) {
        match event {
            Event::Second => self.beat(),
            Event::Woken => {
                while let Ok(input) = self.inputs.try_recv() {
                    self.take(window, input);
                }
            }
            Event::Pressed(Button::Logs) => {
                self.pressed(json!("logs"));
                let log = self.log.clone();
                open_folder(Some(&self.logs), move |error| log_failure(&log, &error));
            }
            Event::Pressed(Button::TryAgain) => self.pass_on(ReportButton::TryAgain),
            Event::Pressed(Button::Exit) => self.pass_on(ReportButton::Exit),
            Event::Closed => self.pass_on(ReportButton::Close),
            // The guardian cannot pass a Stop on yet, so there is no such button.
            Event::Pressed(Button::Stop) => {}
        }
    }

    fn pressed(&self, button: Value) {
        let msg = "The user pressed a button of the report window.";
        let fields = json!({"number": self.number.get(), "button": button});
        self.log(Level::Info, "report.pressed", msg, fields);
    }

    /// Only the guardian knows what comes of a button.
    fn pass_on(&self, button: ReportButton) {
        self.pressed(json!(button));
        let Some(link) = self.link.get() else {
            return;
        };
        let number = self.number.get();
        let pressed = ReportPressed { number, button };
        // A link that takes no more says so by its end.
        let sender = link.sender();
        let _ = sender.send_notification::<ReportPressedMethod>(&pressed, SendWait::NoWait);
    }

    /// From the thread of the window, so that a window that hangs does not beat.
    fn beat(&self) {
        let Some(link) = self.link.get() else {
            return;
        };
        let mut sent_qpc = 0;
        // SAFETY: The output is live. Supported Windows systems have this counter.
        unsafe { QueryPerformanceCounter(&mut sent_qpc) };
        let seq = self.beats.replace(self.beats.get() + 1);
        let beat = Heartbeat {
            seq,
            sent_qpc,
            busy: None,
        };
        // A link that takes no more says so by its end.
        let sender = link.sender();
        let _ = sender.send_notification::<SessionHeartbeatMethod>(&beat, SendWait::NoWait);
    }

    fn take(&self, window: &Window, input: ConnectionEvent) {
        let message = match input {
            ConnectionEvent::Ended(_) => {
                let msg = "The link to the guardian ended without a request to end.";
                self.log(Level::Warn, "report.guardianEnded", msg, json!({}));
                window.end(1);
                return;
            }
            ConnectionEvent::Event(Incoming::Message(message)) => message,
            _ => return,
        };
        let sender = self.link.get().expect("a message came over it").sender();
        match &message {
            Envelope::Notification { method, .. } if method == REPORT_SHOW => {
                match envelope::typed_params::<ReportShowMethod>(&message, Role::REPORT) {
                    Ok(show) => {
                        self.number.set(show.number);
                        let view = View::from(show);
                        let fields = shown(window, view.state, self.language);
                        window.show(view);
                        self.log(Level::Info, "report.shown", SHOWN, fields);
                    }
                    Err(error) => log_failure(&self.log, &error),
                }
            }
            Envelope::Notification { method, .. } if method == REPORT_HIDE => window.go(),
            Envelope::Notification { method, params } if method == SESSION_SHUTDOWN => {
                let msg = "The guardian asked the report process to end.";
                self.log(Level::Info, "report.shutdown", msg, json!(params));
                let _ = sender.send_notification::<SessionDoneMethod>(&Empty {}, SendWait::NoWait);
                window.end(0);
            }
            Envelope::Request { id, method, .. } => {
                let answer = envelope::unknown_request(id.clone(), method, Role::REPORT);
                if let Envelope::Error { error, .. } = answer {
                    let _ = sender.send_error(id.clone(), error, SendWait::NoWait);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn the_process_needs_what_the_guardian_tells_its_children() {
        let root = std::env::temp_dir();
        let root = root.to_str().unwrap();
        let good = HashMap::from([
            ("UTAI_ROLE", "report"),
            ("UTAI_RUN_ID", "0123456789abcdef0123456789abcdef"),
            ("UTAI_INSTANCE", "report"),
            ("UTAI_APP_ROOT", root),
            ("UTAI_LOG_DIR", root),
        ]);
        let read = |values: &HashMap<&str, &str>| {
            Config::from_values(|key| values.get(key).map(|value| value.to_string()))
        };
        assert_eq!(read(&good).unwrap().instance, "report");
        for (key, wrong) in [
            ("UTAI_ROLE", Some("audio")),
            ("UTAI_RUN_ID", Some("0123")),
            ("UTAI_APP_ROOT", Some("relative")),
            ("UTAI_LOG_DIR", Some("relative")),
            ("UTAI_INSTANCE", None),
            // As if somebody had started it by hand.
            ("UTAI_ROLE", None),
        ] {
            let mut values = good.clone();
            match wrong {
                Some(wrong) => values.insert(key, wrong),
                None => values.remove(key),
            };
            let error = read(&values).err().unwrap();
            assert!(error.contains(key), "{error}");
        }
    }
}
