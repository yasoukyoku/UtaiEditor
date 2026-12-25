// SPDX-License-Identifier: GPL-3.0-or-later
//! Handles the messages of the pages: answers those for the shell, passes those for core on, and passes core's answers
//! and notifications back. Runs on the main thread; the connection to core has a thread of its own (link.rs), and what
//! to do with each message is decided in core_relay.rs.
use crate::clock;
use crate::core_relay::{Action, CORE, CoreSender, LinkEvent, Relay, SEND_WAIT_MS};
use crate::guardian;
use crate::hop::{self, Target, target};
use crate::link::{self, Handle, PipeToCore, Post, Release, Timing};
use crate::log;
use crate::steps;
use crate::views::{self, with_view};
use crate::{PAGE, SHELL};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use tauri::http::StatusCode;
use utai_ipc::pipe::{PipeName, PipeSuffix};
use utai_ipc::{
    Envelope, Event, Id, RpcError, RunId, SendError, SendWait, Sender, envelope, malformed,
    peer_gone,
};
use utai_protocol::constants::*;
use utai_protocol::methods::{ShellOpenWindowMethod, ShellQpcSyncMethod};
use utai_protocol::types::{ErrorObject, Hello, ProtocolVersion, QpcSync, Role};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::core::HSTRING;

pub fn qpc() -> QpcSync {
    let (mut counter, mut frequency) = (0, 0);
    // SAFETY: both pointers are valid; the calls cannot fail on supported systems (Windows XP and later).
    unsafe {
        let _ = QueryPerformanceFrequency(&mut frequency);
        let _ = QueryPerformanceCounter(&mut counter);
    }
    QpcSync {
        qpc: counter,
        qpc_frequency: frequency,
    }
}

/// How the shell reaches core, from its environment (docs/dev/shell.md).
pub enum CoreConfig {
    /// No link: every request for core is answered at once, with the reason. The reason reaches the pages, so it is
    /// fixed English text; the value that was refused goes to the log only.
    Off {
        reason: String,
        given: Option<String>,
    },
    Pipe {
        run: RunId,
        hello: Hello,
    },
}
/// Reads the variables of the link. `var` gives a variable's value, if it is set.
pub fn config(var: impl Fn(&str) -> Option<String>) -> CoreConfig {
    let off = |reason: String, given: Option<String>| CoreConfig::Off { reason, given };
    let Some(text) = var("UTAI_RUN_ID") else {
        return off("UTAI_RUN_ID is not set".into(), None);
    };
    let run = match RunId::parse(&text) {
        Ok(run) => run,
        Err(error) => return off(format!("UTAI_RUN_ID is not valid: {error}"), Some(text)),
    };
    let name = format!("{PIPE_PREFIX}{run}-{PIPE_CORE_SUFFIX}");
    if let Some(given) = var("UTAI_PIPE_CORE").filter(|given| *given != name) {
        let reason = "UTAI_PIPE_CORE does not name the core pipe of UTAI_RUN_ID".into();
        return off(reason, Some(given));
    }
    let hello = hello(var);
    CoreConfig::Pipe { run, hello }
}
/// What the shell says about itself on each of its links.
pub fn hello(var: impl Fn(&str) -> Option<String>) -> Hello {
    Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role(SHELL.into()),
        instance: var("UTAI_INSTANCE").unwrap_or_else(|| SHELL.into()),
        pid: std::process::id(),
        process_start_time: process_start_time(),
        build_id: env!("CARGO_PKG_VERSION").into(),
        capabilities: Vec::new(),
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: qpc().qpc_frequency,
    }
}
/// When this process was created, as a FILETIME in a decimal string (protocol.json, Hello).
fn process_start_time() -> String {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: the pseudo handle of this process and four valid out pointers.
    let read = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let FILETIME {
        dwLowDateTime: low,
        dwHighDateTime: high,
    } = created;
    match read {
        Ok(()) => ((u64::from(high) << 32) | u64::from(low)).to_string(),
        Err(_) => "0".into(),
    }
}

thread_local! {
    static RELAY: RefCell<Option<Relay<Sender>>> = const { RefCell::new(None) };
    static STARTING: RefCell<Option<(RunId, Hello)>> = const { RefCell::new(None) };
}
/// Not bound to the main thread: the thread that watches its steps ends the shell when one hangs.
static LINK: Mutex<Option<Arc<Handle>>> = Mutex::new(None);

/// Makes the relay; the link itself starts with start_link, once the main window stands.
pub fn init(config: CoreConfig, diag: bool) {
    hop::enable_diagnostics(diag);
    let off = match config {
        CoreConfig::Off { reason, given } => {
            log::event("core.disabled", json!({"reason": reason, "given": given}));
            Some(reason)
        }
        CoreConfig::Pipe { run, hello } => {
            STARTING.set(Some((run, hello)));
            None
        }
    };
    RELAY.set(Some(Relay::new(Instant::now(), off)));
}

/// Starts the links to core and to audio's clock, after the main window has passed its engine check.
pub fn start_link(app: &AppHandle) {
    let Some((run, hello)) = STARTING.take() else {
        return;
    };
    clock::start(&run);
    let timing = Timing::default();
    let pipe = PipeToCore {
        name: PipeName::new(&run, PipeSuffix::Core),
        wait: timing.tick,
    };
    let report = |report| log::event("link.stats", report);
    // Held until the handle is stored, so that a thread that ends the shell meanwhile finds the link.
    let mut stored = LINK.lock().unwrap_or_else(|e| e.into_inner());
    match link::start(pipe, MainThread(app.clone()), report, hello, run, timing) {
        Ok(handle) => *stored = Some(Arc::new(handle)),
        Err(error) => {
            drop(stored);
            // The system's text of the error may be in another language; the log and the pages get its kind and number.
            let kind = format!("{:?}", error.kind());
            let fields = json!({"kind": kind, "osError": error.raw_os_error()});
            log::event("core.linkNotStarted", fields);
            let message = format!("the link thread did not start ({kind})");
            on_link(vec![LinkEvent::Failed { message }]);
        }
    }
}

/// Stops the link before the shell ends: nothing core sends counts any more, and the connection is closed at once.
pub fn stop() {
    let generation = with_relay(|relay| relay.stop());
    if end_link() {
        log::event("core.closed", json!({"generation": generation}));
    }
}
/// Closes the connection to core, if there is one, and writes its counts. Any thread may call this before the process ends.
pub fn end_link() -> bool {
    link::stop_stored(&LINK)
}

struct MainThread(AppHandle);
impl Post for MainThread {
    fn post(&self, batch: Vec<LinkEvent<Sender>>, release: Release) -> bool {
        let posted = self.0.run_on_main_thread(move || {
            on_link(batch);
            drop(release);
        });
        posted.is_ok()
    }
}

fn on_link(batch: Vec<LinkEvent<Sender>>) {
    in_turn(|| {
        for event in batch {
            act(with_relay(|relay| {
                relay.on_link_event(Instant::now(), event)
            }));
        }
    });
}

/// The guardian says that no core comes any more, and why.
pub fn core_stays_off(error: ErrorObject) {
    act(with_relay(|relay| relay.core_stays_off(error)));
}
/// What a new page gets at its start.
pub fn at_start() -> Vec<Envelope> {
    with_relay(|relay| relay.at_start())
}

/// The connection's sender, with the generated type of each method and a short wait for room.
impl CoreSender for Sender {
    fn allocate(&self) -> Result<Id, ErrorObject> {
        self.allocate_request_id()
    }
    fn request(&self, id: Id, method: &str, params: &serde_json::Value) -> Result<(), SendError> {
        unsent(
            self,
            hop::send_to_core(self, Some(id), method, params, wait()),
        )
    }
    fn notify(&self, method: &str, params: &serde_json::Value) -> Result<(), SendError> {
        unsent(self, hop::send_to_core(self, None, method, params, wait()))
    }
    fn refuse(&self, id: Id, error: RpcError) -> Result<(), SendError> {
        unsent(self, self.send_error(id, error, wait()))
    }
}
/// A send on a connection that has ended fails with the end's error; the relay has to know that the message was not sent
/// and can go to the next core.
fn unsent(sender: &Sender, sent: Result<(), SendError>) -> Result<(), SendError> {
    match sent {
        Err(SendError::Error(error)) if !sender.can_send() => {
            let detail = format!(
                "not sent: the connection to core has ended ({})",
                error.english_detail
            );
            Err(SendError::Error(peer_gone(CORE, detail)))
        }
        other => other,
    }
}

thread_local! {
    /// Until when the messages of this turn of the main thread may wait for room, if a turn is running.
    static SEND_BY: Cell<Option<Instant>> = const { Cell::new(None) };
}
/// The main thread takes no events of the connection, so it may wait, but only briefly: it also serves the windows. The
/// messages of one turn (a page's batch, or a batch of the link) share one wait, so that a core that takes nothing
/// holds the windows back by SEND_WAIT_MS a turn, not a message; once it is over, a message goes only if there is room.
fn wait() -> SendWait {
    match SEND_BY.get() {
        Some(by) if by <= Instant::now() => SendWait::NoWait,
        Some(by) => SendWait::Until(by),
        None => SendWait::Until(Instant::now() + Duration::from_millis(SEND_WAIT_MS)),
    }
}
/// Runs one turn of the main thread with one wait for room.
pub fn in_turn<T>(f: impl FnOnce() -> T) -> T {
    guardian::turn();
    struct Turn(Option<Instant>);
    impl Drop for Turn {
        fn drop(&mut self) {
            SEND_BY.set(self.0);
        }
    }
    let by = SEND_BY
        .get()
        .unwrap_or_else(|| Instant::now() + Duration::from_millis(SEND_WAIT_MS));
    let _turn = Turn(SEND_BY.replace(Some(by)));
    f()
}

/// Runs `f` on the relay; nothing that `f` does may answer a page, which happens in `act` once the relay is free.
fn with_relay<T: Default>(f: impl FnOnce(&mut Relay<Sender>) -> T) -> T {
    RELAY.with(|relay| match relay.try_borrow_mut() {
        Ok(mut relay) => relay.as_mut().map(f).unwrap_or_else(|| {
            // init runs before the first window, so this is a fault of the shell.
            log::event("relay.missing", json!({}));
            T::default()
        }),
        Err(_) => {
            log::event("relay.reentered", json!({}));
            T::default()
        }
    })
}
fn act(actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Answer {
                label,
                page,
                message,
            } => answer(&label, &page, &message),
            Action::FanOut { message } => views::fan_out(&message),
            Action::Log { name, fields } => log::event(name, fields),
        }
    }
}

/// Takes a batch of messages from a page; called in the engine's request handler.
pub fn receive(label: &str, page: &str, batch: &str, body: &[u8]) -> StatusCode {
    let now = qpc().qpc;
    let received = match with_view(label, |view| view.pages.receive(page, batch, body, now)) {
        None => return StatusCode::SERVICE_UNAVAILABLE,
        Some(Err(status)) => return status,
        Some(Ok(None)) => return StatusCode::NO_CONTENT,
        Some(Ok(Some(received))) => received,
    };
    if let Some(old) = &received.replaced {
        let stats = old.stats();
        log::event("page.replaced", json!({"view": label, "stats": stats}));
        page_ended(label, &old.id);
    }
    if received.missing > 0 {
        let count = received.missing;
        log::event("page.batchesLost", json!({"view": label, "count": count}));
    }
    if received.missed > 0 {
        let count = received.missed;
        log::event(
            "page.notificationsMissed",
            json!({"view": label, "count": count}),
        );
    }
    if received.is_new {
        for message in at_start() {
            answer(label, page, &message);
        }
        views::tell_lost();
        if let Some(webview) = with_view(label, |view| view.webview.clone()) {
            clock::post(label, &webview);
        }
    }
    in_turn(|| {
        for event in received.events {
            match event {
                Event::Message(message) => handle(label, page, message),
                Event::Reply(reply) => answer(label, page, &reply),
                Event::ProtocolError(error) => dropped(label, &error),
                Event::UnknownNotification { method, first } => {
                    if first {
                        dropped(
                            label,
                            &malformed(PAGE, format!("unknown notification {method}")),
                        );
                    }
                }
                Event::Clock(_) => dropped(label, &malformed(PAGE, "a clock record from a page")),
            }
        }
    });
    StatusCode::NO_CONTENT
}
fn dropped(label: &str, error: &ErrorObject) {
    log::event(
        "page.messageDropped",
        json!({"view": label, "error": error}),
    );
}

/// The window shows another document or lost its renderer: its page ends now, not when the next one first posts.
pub fn retire(label: &str, reason: &str) {
    if let Some(Some(old)) = with_view(label, |view| view.pages.retire()) {
        let fields = json!({"view": label, "reason": reason, "stats": old.stats()});
        log::event("page.replaced", fields);
        page_ended(label, &old.id);
    }
}

/// A page has ended: what it left waiting for the link is given up.
pub fn page_ended(label: &str, page: &str) {
    act(with_relay(|relay| relay.page_ended(label, page)));
}

fn handle(label: &str, page: &str, message: Envelope) {
    let (id, method) = match &message {
        Envelope::Request { id, method, .. } => (Some(id.clone()), method.clone()),
        Envelope::Notification { method, .. } => (None, method.clone()),
        // The shell sends no requests to a page, so the endpoint reports these as unsolicited.
        Envelope::Response { .. } | Envelope::Error { .. } => return,
    };
    let refused = match (target(&method), id) {
        (Target::Shell, Some(id)) => return serve(label, page, id, &message),
        (Target::Core, _) => {
            let now = Instant::now();
            return act(with_relay(|relay| relay.on_page(now, label, page, message)));
        }
        (Target::Shell | Target::Refused, id) => id
            .map(|id| envelope::unknown_request(id, &method, SHELL))
            .ok_or_else(|| {
                malformed(
                    PAGE,
                    format!("{method} is not a notification for the shell"),
                )
            }),
    };
    match refused {
        Ok(reply) => answer(label, page, &reply),
        Err(error) => dropped(label, &error),
    }
}

fn failure(id: Id, error: ErrorObject) -> Envelope {
    Envelope::Error {
        id: Some(id),
        error: RpcError::application(error),
    }
}

fn serve(label: &str, page: &str, id: Id, message: &Envelope) {
    #[cfg(feature = "diag")]
    if let Some(result) = clock::diag::serve(label, page, &id, message) {
        return answer(label, page, &result.unwrap_or_else(|e| failure(id, e)));
    }
    if let Ok(params) = envelope::typed_params::<ShellOpenWindowMethod>(message, PAGE) {
        let (label, page) = (label.to_string(), page.to_string());
        steps::later(move || {
            views::open_new(params.kind, params.params, |opened| {
                let result = opened.and_then(|o| {
                    envelope::response::<ShellOpenWindowMethod>(id.clone(), &o, SHELL)
                });
                is_answered(&label, &page, &result.unwrap_or_else(|e| failure(id, e)))
            });
        });
        return;
    }
    let result = envelope::response::<ShellQpcSyncMethod>(id.clone(), &qpc(), SHELL);
    answer(label, page, &result.unwrap_or_else(|e| failure(id, e)));
}

/// Sends a message to a page, unless another page has taken its place; then it is dropped, with a line in the log.
fn answer(label: &str, page: &str, message: &Envelope) {
    is_answered(label, page, message);
}
/// As `answer`. Returns whether that page is still there.
fn is_answered(label: &str, page: &str, message: &Envelope) -> bool {
    let encoded = with_view(label, |view| {
        let current = view.pages.page(page)?;
        Some((view.webview.clone(), current.encode_reply(message)))
    });
    let Some((webview, (text, error))) = encoded.flatten() else {
        let id = match message {
            Envelope::Response { id, .. } => Some(id.clone()),
            Envelope::Error { id, .. } => id.clone(),
            _ => None,
        };
        log::event(
            "page.answerDropped",
            json!({"view": label, "page": page, "id": id}),
        );
        return false;
    };
    if let Some(error) = error {
        dropped(label, &error);
    }
    if let Some(text) = text {
        post(label, &webview, text);
    }
    true
}

/// Queues a message for a page.
pub fn post(label: &str, webview: &ICoreWebView2, text: String) {
    // SAFETY: a live webview of this thread and a null-terminated string; the call only queues the message.
    if let Err(error) = unsafe { webview.PostWebMessageAsString(&HSTRING::from(text)) } {
        let error = log::english(&error);
        log::event("page.notReached", json!({"view": label, "error": error}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use utai_protocol::methods::{PREVIEW_STOP, TASK_LIST, TRANSPORT_COMMAND};

    fn config_of(vars: &[(&str, &str)]) -> CoreConfig {
        let vars: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        config(|name| vars.get(name).cloned())
    }
    const RUN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn without_a_valid_run_id_the_link_is_off_with_the_reason() {
        let off = |vars: &[(&str, &str)]| match config_of(vars) {
            CoreConfig::Off { reason, given } => (reason, given),
            CoreConfig::Pipe { .. } => panic!("{vars:?}"),
        };
        assert!(off(&[]).0.contains("not set"));
        let (reason, given) = off(&[("UTAI_RUN_ID", "xyz")]);
        assert!(
            reason.contains("not valid") && !reason.contains("xyz"),
            "{reason}"
        );
        assert_eq!(given.as_deref(), Some("xyz"));
        // The value refused reaches the log, not the reason that pages get.
        let other = format!("{PIPE_PREFIX}{RUN}-audio");
        let (reason, given) = off(&[("UTAI_RUN_ID", RUN), ("UTAI_PIPE_CORE", &other)]);
        assert!(
            reason.contains("UTAI_PIPE_CORE") && !reason.contains(&other),
            "{reason}"
        );
        assert_eq!(given, Some(other));
    }

    /// The shell's side of a connection to a stand-in for core over memory, once it is ready, and the stand-in. The
    /// stand-in keeps one event at most and is not read, so that what the shell sends soon finds no room.
    fn linked() -> (utai_ipc::Connection, utai_ipc::Connection) {
        use utai_ipc::{Connection, ConnectionEvent, ConnectionOptions, MemoryTransport};
        let CoreConfig::Pipe { run, hello } = config_of(&[("UTAI_RUN_ID", RUN)]) else {
            panic!("a valid configuration");
        };
        let mut core = hello.clone();
        core.role = Role(CORE.into());
        let (client, server) = MemoryTransport::pair_with_capacity(1024);
        let required: [String; 0] = [];
        let peer = Connection::server(
            server,
            core,
            required.clone(),
            Some(SHELL),
            run.clone(),
            |_, _| Ok(()),
            ConnectionOptions {
                inbound_events: 1,
                ..ConnectionOptions::default()
            },
        )
        .unwrap();
        let options = ConnectionOptions {
            outbound_bytes: Some(4096),
            ..ConnectionOptions::default()
        };
        let shell =
            Connection::client(client, hello, required, Some(CORE), Some(run), options).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        match shell.next_event(Some(deadline)) {
            Some(ConnectionEvent::Ready(_)) => {}
            other => panic!("{other:?}"),
        }
        (shell, peer)
    }
    fn stop_params() -> serde_json::Value {
        json!({"ownerToken": "x".repeat(200)})
    }
    /// Queues notifications without waiting until nothing more fits, and nothing more does in two pauses in a row
    /// either: the writer is stuck behind the stand-in, which reads no more. The connection ends by its write timeout
    /// (10 s) later.
    fn fill(sender: &Sender) {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut quiet = 0;
        while quiet < 2 {
            quiet += 1;
            loop {
                let params = stop_params();
                match hop::send_to_core(sender, None, PREVIEW_STOP, &params, SendWait::NoWait) {
                    Ok(()) => quiet = 0,
                    Err(SendError::NoRoom) => break,
                    Err(error) => panic!("{error:?}"),
                }
                assert!(Instant::now() < deadline, "the queue never filled");
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    /// The instant that a send would wait until, if any.
    fn until() -> Option<Instant> {
        match wait() {
            SendWait::Until(by) => Some(by),
            _ => None,
        }
    }

    #[test]
    fn the_sends_of_one_turn_share_one_wait() {
        assert_eq!(SEND_BY.get(), None);
        let turn = in_turn(|| {
            let by = until().expect("a wait");
            assert_eq!(SEND_BY.get(), Some(by));
            // Every send of the turn waits until the same instant, also in a turn within it.
            assert_eq!(until(), Some(by));
            assert_eq!(in_turn(until), Some(by));
            assert_eq!(SEND_BY.get(), Some(by));
            // Once it has passed, a send goes only if there is room at once.
            std::thread::sleep(
                (by + Duration::from_millis(1)).saturating_duration_since(Instant::now()),
            );
            assert!(matches!(wait(), SendWait::NoWait));
            by
        });
        assert_eq!(SEND_BY.get(), None);
        // Outside a turn every send has a wait of its own.
        let own = until().expect("a wait");
        assert!(own > turn);
    }

    #[test]
    fn a_message_waits_for_room_once_a_turn_and_no_longer() {
        let (shell, _peer) = linked();
        let sender = shell.sender();
        fill(&sender);
        let wait = Duration::from_millis(SEND_WAIT_MS);
        let started = Instant::now();
        let sent = CoreSender::notify(&sender, PREVIEW_STOP, &stop_params());
        assert!(matches!(sent, Err(SendError::NoRoom)), "{sent:?}");
        assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
        // In a turn, the first message waits; the next ones find the wait over and give up at once. The shared instant
        // itself is checked without timing in the_sends_of_one_turn_share_one_wait.
        in_turn(|| {
            let started = Instant::now();
            for _ in 0..3 {
                let sent = CoreSender::notify(&sender, PREVIEW_STOP, &stop_params());
                assert!(matches!(sent, Err(SendError::NoRoom)), "{sent:?}");
            }
            assert!(started.elapsed() >= wait, "{:?}", started.elapsed());
        });
        assert_eq!(SEND_BY.get(), None);
    }

    #[test]
    fn a_message_for_an_ended_connection_is_not_sent_and_a_refused_one_leaves_it_open() {
        let (shell, peer) = linked();
        let sender = shell.sender();
        // A message of the wrong shape or kind is refused by its type; the connection goes on.
        for (id, method, params) in [
            (1, TRANSPORT_COMMAND, json!({"seq": "one"})),
            (2, PREVIEW_STOP, stop_params()),
        ] {
            let sent = CoreSender::request(&sender, Id::Number(id), method, &params);
            let Err(SendError::Error(error)) = sent else {
                panic!("{sent:?}")
            };
            assert_eq!(error.code, IPC_FRAME_MALFORMED, "{method}");
            assert!(sender.can_send());
        }
        peer.close(Duration::ZERO);
        let deadline = Instant::now() + Duration::from_secs(10);
        while sender.can_send() {
            assert!(Instant::now() < deadline, "the end was not seen");
            std::thread::sleep(Duration::from_millis(5));
        }
        let ended = CoreSender::request(&sender, Id::Number(3), TASK_LIST, &json!({}));
        let Err(SendError::Error(error)) = ended else {
            panic!("{ended:?}")
        };
        assert_eq!(error.code, IPC_PEER_GONE);
        let prefix = "not sent: the connection to core has ended (";
        assert!(error.english_detail.starts_with(prefix), "{error:?}");
        // The same for a notification and for the refusal of a request of core.
        let refused = CoreSender::refuse(
            &sender,
            Id::Number(4),
            RpcError::protocol(INVALID_REQUEST, malformed(SHELL, "x")),
        );
        let notified = CoreSender::notify(&sender, PREVIEW_STOP, &stop_params());
        for sent in [refused, notified] {
            let Err(SendError::Error(error)) = sent else {
                panic!("{sent:?}")
            };
            assert_eq!(error.code, IPC_PEER_GONE);
            assert!(error.english_detail.starts_with(prefix), "{error:?}");
        }
    }

    #[test]
    fn the_hello_of_the_shell_is_valid_and_names_this_process() {
        let same = format!("{PIPE_PREFIX}{RUN}-{PIPE_CORE_SUFFIX}");
        let CoreConfig::Pipe { run, hello } = config_of(&[
            ("UTAI_RUN_ID", RUN),
            ("UTAI_PIPE_CORE", &same),
            ("UTAI_INSTANCE", "ui-1"),
        ]) else {
            panic!("a valid configuration");
        };
        assert_eq!(run.to_string(), RUN);
        let value = serde_json::to_value(&hello).unwrap();
        utai_protocol::runtime::project("Hello", value).unwrap();
        assert_eq!(
            (hello.role.0.as_str(), hello.instance.as_str()),
            (SHELL, "ui-1")
        );
        assert_eq!(hello.pid, std::process::id());
        assert!(hello.process_start_time.parse::<u64>().unwrap() > 0);
        assert!(hello.qpc_frequency > 0);
    }
}
