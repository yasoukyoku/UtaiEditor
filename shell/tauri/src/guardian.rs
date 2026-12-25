// SPDX-License-Identifier: GPL-3.0-or-later
//! The link to the guardian. Over it the shell says that the thread that serves its windows runs, that the main window is
//! on the screen, which windows are open, and why it ends. At its start it asks which windows were open before, and it
//! hears why core stays off. A timer of that thread serves the link, so its heartbeats stop when the windows stop, and
//! they go on while others serve its messages: the engine while it makes a window, or Windows while the user moves one.
//! They also stop while the main window has lost its page: the thread runs then, but the user can do nothing.
use crate::core_relay::CORE;
use crate::pins::Refusal;
use crate::{log, relay, views};
use serde_json::json;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use utai_ipc::pipe::{self, PipeName, PipeSuffix};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, PeerHello, RunId, SendError,
    SendWait, Sender, envelope, malformed, peer_gone,
};
use utai_protocol::constants::*;
use utai_protocol::methods::{
    Method, ProcEndedMethod, SessionDoneMethod, SessionHeartbeatMethod, ShellWindowsBeforeMethod,
};
use utai_protocol::types::{Busy, Empty, ErrorObject, Heartbeat, Hello, QpcSync, ShellWindows};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

const GUARDIAN: &str = "guardian";
/// How long the shell looks for the pipe, as the other processes do.
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
const CONNECT_RETRY: Duration = Duration::from_millis(20);
/// How long the end of the shell waits until what it said last is on the wire.
const LAST_WORDS: Duration = Duration::from_secs(1);
const BEAT: Duration = Duration::from_millis(HEARTBEAT_INTERVAL_MS);
/// How long the main window may need for a new page before its silence counts. The guardian grants no more.
const PATIENCE_SEC: i64 = READINESS_TIMEOUT_MS as i64 / 1000;

struct Link {
    connection: Arc<Connection>,
    /// When the last heartbeat was sent, and how many there were.
    beat: Instant,
    beats: u64,
    /// The main window has no page, so no heartbeat is sent.
    is_standing: bool,
    /// The shell itself closes the connection.
    closing: bool,
    /// Why core stays off, as heard in this turn.
    core_error: Option<ErrorObject>,
}
/// What a turn of the link has done.
#[derive(Debug, PartialEq, Eq)]
enum Served {
    Nothing,
    /// It was time for a heartbeat, and it was sent.
    Beat,
    /// The guardian is gone.
    Gone,
}
impl Link {
    fn new(connection: Connection) -> Self {
        Self {
            connection: Arc::new(connection),
            beat: Instant::now(),
            beats: 0,
            is_standing: false,
            closing: false,
            core_error: None,
        }
    }
    /// What sends on the link, until the shell closes it: nothing that is told after that is a message that got lost.
    fn sender(&self) -> Option<Sender> {
        (!self.closing).then(|| self.connection.sender())
    }
    /// Sends a heartbeat if the last one is this old.
    fn serve(&mut self, age: Duration) -> Served {
        if self.closing || self.beat.elapsed() < age {
            return Served::Nothing;
        }
        self.beat = Instant::now();
        if !self.is_standing {
            self.send_beat(None);
        }
        while let Some(event) = self.connection.next_event(Some(Instant::now())) {
            match event {
                ConnectionEvent::Ended(_) => return Served::Gone,
                ConnectionEvent::Event(Event::Message(message)) => {
                    self.core_error = why_core_stays_off(&message).or(self.core_error.take());
                }
                _ => {}
            }
        }
        match self.is_standing {
            true => Served::Nothing,
            false => Served::Beat,
        }
    }
    fn send_beat(&mut self, busy: Option<Busy>) {
        self.beats += 1;
        let beat = Heartbeat {
            seq: self.beats,
            sent_qpc: relay::qpc().qpc,
            busy,
        };
        let sender = self.connection.sender();
        // Without room for it the guardian takes nothing, and then a later one says as much.
        let _ = sender.send_notification::<SessionHeartbeatMethod>(&beat, SendWait::NoWait);
    }
    fn set_standing(&mut self, is_standing: bool) {
        if is_standing && !self.is_standing {
            let QpcSync { qpc, qpc_frequency } = relay::qpc();
            self.send_beat(Some(Busy {
                reason: "mainPageLost".into(),
                until_qpc: qpc + qpc_frequency * PATIENCE_SEC,
            }));
        }
        self.is_standing = is_standing;
    }
}

/// The guardian asks nothing of a shell, and this is all that it tells one by itself.
fn why_core_stays_off(message: &Envelope) -> Option<ErrorObject> {
    let ended = envelope::typed_params::<ProcEndedMethod>(message, GUARDIAN).ok()?;
    ended.error.filter(|_| ended.role.0 == CORE)
}

/// Not bound to the main thread: the thread that watches its steps ends the shell when one hangs. It is locked only for
/// what does not wait, so a main thread that hangs does not keep it.
static LINK: Mutex<Option<Link>> = Mutex::new(None);

fn link() -> MutexGuard<'static, Option<Link>> {
    LINK.lock().unwrap_or_else(|e| e.into_inner())
}
fn hold(connection: Connection) {
    *link() = Some(Link::new(connection));
}

/// Connects to the guardian that started this process, and beats from then on. It must run on the main thread. `var` gives
/// a variable's value, if it is set. A shell that was started by hand has no guardian.
pub fn connect(var: impl Fn(&str) -> Option<String>) -> Result<(), Refusal> {
    let Some(given) = var("UTAI_PIPE_GUARDIAN") else {
        return Ok(());
    };
    let run = var("UTAI_RUN_ID").and_then(|text| RunId::parse(&text).ok());
    let run = run.filter(|run| given == format!("{PIPE_PREFIX}{run}-{PIPE_GUARDIAN_SUFFIX}"));
    let run = run.ok_or_else(|| {
        Refusal::window("UTAI_PIPE_GUARDIAN does not name the guardian pipe of UTAI_RUN_ID")
    })?;
    let connection = open(run, relay::hello(var)).map_err(|error| {
        let (code, detail) = (error.code, error.english_detail);
        Refusal::window(format!("the link to the guardian: {code}: {detail}"))
    })?;
    hold(connection);
    start_timer()
}

fn open(run: RunId, hello: Hello) -> Result<Connection, ErrorObject> {
    let until = Instant::now() + CONNECT_LIMIT;
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let stream = loop {
        match pipe::connect(&name, crate::SHELL, Some(GUARDIAN), Some(until)) {
            // There is no such pipe.
            Err(error)
                if error.params.get("os_error") == Some(&json!(2)) && Instant::now() < until =>
            {
                std::thread::sleep(CONNECT_RETRY)
            }
            other => break other?,
        }
    };
    let options = ConnectionOptions::default();
    let connection = Connection::client(stream, hello, [], Some(GUARDIAN), Some(run), options)?;
    let limit = Instant::now() + Duration::from_millis(HANDSHAKE_TIMEOUT_MS);
    match connection.wait_ready(Some(limit)) {
        Ok(ready) => match &ready.peer {
            PeerHello::Server(peer) if peer.role.0 == GUARDIAN => Ok(connection),
            _ => Err(malformed(GUARDIAN, "the pipe leads to another process")),
        },
        Err(SendError::Error(error)) => Err(error),
        Err(_) => Err(peer_gone(GUARDIAN, "the handshake did not finish")),
    }
}

fn start_timer() -> Result<(), Refusal> {
    // SAFETY: a timer of this thread without a window; `tick` lives as long as the program.
    match unsafe { SetTimer(None, 0, HEARTBEAT_INTERVAL_MS as u32, Some(tick)) } {
        0 => {
            let error = log::english(&windows::core::Error::from_thread());
            Err(Refusal::window(format!("the heartbeats: {error}")))
        }
        _ => Ok(()),
    }
}
unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    serve(Duration::ZERO);
}
/// Called in each turn of the main thread that a message of core or of a page has. Windows gives a thread its timer only
/// when no other message waits, so while they pour in, the turns have to send the heartbeats.
pub fn turn() {
    serve(BEAT);
}
fn serve(age: Duration) {
    // The link is free again before anything else is done.
    let served = link()
        .as_mut()
        .map(|link| (link.serve(age), link.core_error.take()));
    let Some((served, core_error)) = served else {
        return;
    };
    match served {
        Served::Gone => gone(),
        // With the heartbeats, and so at most once a second.
        Served::Beat => views::each_second(),
        Served::Nothing => {}
    }
    if let Some(error) = core_error {
        relay::core_stays_off(error);
    }
}
/// The main window has lost its page, or has one again. The shell sets no limit for the page to come back. It asks the
/// guardian for patience once and is silent until the page is there: so the user hears that the window does not respond,
/// and a page that never comes back ends this shell like any other one that hangs.
pub fn set_standing(is_standing: bool) {
    if let Some(link) = link().as_mut() {
        link.set_standing(is_standing);
    }
}
fn gone() -> ! {
    Refusal::window("the connection to the guardian ended").exit()
}

/// Asks the guardian which windows the shell before this one had open, and waits for the answer. It must come before the
/// first turn of the link, which takes no answer. A shell without a guardian had none.
pub fn windows_before() -> Option<ShellWindows> {
    let connection = link().as_ref()?.connection.clone();
    let answer = ask::<ShellWindowsBeforeMethod>(&connection, &Empty {});
    let fields = |error| json!({"method": ShellWindowsBeforeMethod::NAME, "error": error});
    match answer {
        Ok(Some(windows)) => Some(windows),
        Ok(None) => gone(),
        Err(error) => {
            log::event("guardian.notAnswered", fields(error));
            None
        }
    }
}
/// `None` if the link has ended. There is no other limit: the guardian answers at once, or it does not run.
fn ask<M: Method>(
    connection: &Connection,
    params: &M::Params,
) -> Result<Option<M::Result>, ErrorObject> {
    let sender = connection.sender();
    let id = sender.allocate_request_id()?;
    match sender.send_request::<M>(id.clone(), params, SendWait::NoWait) {
        Ok(()) => {}
        Err(SendError::Error(error)) => return Err(error),
        Err(error) => return Err(peer_gone(GUARDIAN, log::english(&error))),
    }
    loop {
        match connection.next_event(None) {
            Some(ConnectionEvent::Event(Event::Message(message))) => match &message {
                Envelope::Response { id: of, .. } if *of == id => {
                    return envelope::typed_result::<M>(&message, GUARDIAN).map(Some);
                }
                Envelope::Error { id: of, error } if of.as_ref() == Some(&id) => {
                    return Err(error.data.clone());
                }
                other => {
                    if let Some(error) = why_core_stays_off(other) {
                        relay::core_stays_off(error);
                    }
                }
            },
            Some(ConnectionEvent::Ended(_)) => return Ok(None),
            _ => {}
        }
    }
}

/// Tells the guardian something, if there is one and the shell has not ended the link. It does not wait. Returns whether
/// the message is on its way.
pub fn tell<M: Method>(params: &M::Params) -> bool {
    let sender = link().as_ref().and_then(Link::sender);
    let Some(sender) = sender else {
        return false;
    };
    let sent = sender.send_notification::<M>(params, SendWait::NoWait);
    if let Err(error) = &sent {
        let fields = json!({"method": M::NAME, "error": log::english(error)});
        log::event("guardian.notSent", fields);
    }
    sent.is_ok()
}

/// Closes the link before the process ends: as soon as all that was told is on the wire, and after a second at the latest,
/// so that neither a guardian that reads nothing nor a full pipe holds the shell. Any thread may call this, and a second
/// one waits for the first.
pub fn end_link() {
    let connection = link().as_mut().map(|link| {
        link.closing = true;
        link.connection.clone()
    });
    if let Some(connection) = connection {
        connection.close(LAST_WORDS);
    }
}

/// The end that the user wanted: the guardian hears a goodbye, once, and the link ends.
pub fn say_goodbye() {
    tell::<SessionDoneMethod>(&Empty {});
    end_link();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use utai_ipc::{MemoryTransport, RpcError};
    use utai_protocol::methods::{
        SESSION_DONE, SESSION_HEARTBEAT, SHELL_REFUSED, SHELL_RENDERER_GONE,
        ShellRendererGoneMethod,
    };
    use utai_protocol::types::{RendererAction, RendererGone, Role};
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, PostThreadMessageW, WM_APP,
    };

    /// Far longer than anything here takes, also on a machine that is busy with other work.
    const LONG: Duration = Duration::from_secs(30);
    /// The link of the process is one, so its tests take turns.
    static TURN: Mutex<()> = Mutex::new(());

    /// The shell's side of a connection over memory that holds this many bytes, and a guardian that takes only as many
    /// events as `events` before it reads no more.
    fn linked(capacity: usize, events: usize) -> (Connection, Connection) {
        let run = RunId::generate().unwrap();
        let hello = relay::hello(|_| None);
        let mut guardian = hello.clone();
        guardian.role = Role(GUARDIAN.into());
        let (near, far) = MemoryTransport::pair_with_capacity(capacity);
        let options = ConnectionOptions {
            inbound_events: events,
            ..ConnectionOptions::default()
        };
        let none: [String; 0] = [];
        let peer = Some(crate::SHELL);
        let far = Connection::server(
            far,
            guardian,
            none,
            peer,
            run.clone(),
            |_, _| Ok(()),
            options,
        )
        .unwrap();
        // A write that is stuck does not end by itself.
        let options = ConnectionOptions {
            write_timeout: Duration::MAX,
            ..ConnectionOptions::default()
        };
        let near = Connection::client(near, hello, [], Some(GUARDIAN), Some(run), options).unwrap();
        near.wait_ready(Some(Instant::now() + LONG)).unwrap();
        (near, far)
    }
    /// The next notification that the guardian gets, or `None` at the end of the link.
    fn heard(guardian: &Connection) -> Option<String> {
        match message(guardian)? {
            Envelope::Notification { method, .. } => Some(method),
            other => panic!("{other:?}"),
        }
    }
    fn message(guardian: &Connection) -> Option<Envelope> {
        let until = Instant::now() + LONG;
        loop {
            match guardian.next_event(Some(until)).expect("an event") {
                ConnectionEvent::Event(Event::Message(message)) => return Some(message),
                ConnectionEvent::Ended(_) => return None,
                _ => {}
            }
        }
    }
    /// What the guardian gets until the end of the link, without the heartbeats: a turn in a test of the relay sends one if
    /// this link has been there for a second.
    fn told(guardian: &Connection) -> Vec<String> {
        let all = std::iter::from_fn(|| heard(guardian));
        all.filter(|method| method != SESSION_HEARTBEAT).collect()
    }

    #[test]
    fn heartbeats_go_on_while_messages_pour_in() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (shell, guardian) = linked(65536, 1024);
        hold(shell);
        start_timer().ok().unwrap();
        let (sender, three) = mpsc::channel();
        let counting = std::thread::spawn(move || {
            for _ in 0..3 {
                assert_eq!(heard(&guardian).as_deref(), Some(SESSION_HEARTBEAT));
            }
            sender.send(()).unwrap();
            guardian
        });
        // Each message has the next one posted while it is handled, so the queue is never empty.
        // SAFETY: a thread message of our own without a pointer in it.
        let post = || unsafe {
            PostThreadMessageW(GetCurrentThreadId(), WM_APP, WPARAM(0), LPARAM(0)).unwrap()
        };
        post();
        let until = Instant::now() + LONG;
        let mut message = MSG::default();
        while three.try_recv().is_err() {
            assert!(Instant::now() < until, "the heartbeats stay away");
            // SAFETY: the message is valid and writable, and so is what it is dispatched to: the timer of this test.
            unsafe {
                assert!(GetMessageW(&mut message, None, 0, 0).as_bool());
                DispatchMessageW(&message);
            }
            if message.message == WM_APP {
                relay::in_turn(post);
            }
        }
        end_link();
        drop(counting.join().unwrap());
    }

    #[test]
    fn a_main_window_without_its_page_asks_for_patience_once_and_is_silent() {
        let (shell, guardian) = linked(65536, 1024);
        let mut link = Link::new(shell);
        for _ in 0..2 {
            link.set_standing(true);
            assert_eq!(link.serve(Duration::ZERO), Served::Nothing);
        }
        link.set_standing(false);
        assert_eq!(link.serve(Duration::ZERO), Served::Beat);
        assert_eq!(link.beats, 2);
        let beats = [(); 2].map(|()| {
            let beat = message(&guardian).unwrap();
            envelope::typed_params::<SessionHeartbeatMethod>(&beat, "test").unwrap()
        });
        assert_eq!(beats.each_ref().map(|beat| beat.seq), [1, 2]);
        let patience = beats[0].busy.as_ref().unwrap().until_qpc - beats[0].sent_qpc;
        let seconds = patience as f64 / relay::qpc().qpc_frequency as f64;
        assert_eq!(seconds.round(), 30.0);
        assert_eq!(beats[1].busy, None);
    }

    #[test]
    fn what_was_told_is_on_the_wire_before_the_link_ends() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (shell, guardian) = linked(65536, 1024);
        hold(shell);
        tell::<ShellRendererGoneMethod>(&RendererGone {
            window_id: "main".into(),
            kind: "browserProcessExited".into(),
            reason: None,
            pid: None,
            exit_code: None,
            action: RendererAction::None,
            service_name: None,
            name: None,
        });
        say_goodbye();
        // The timer may come once more before the process ends. That is not the loss of the guardian.
        serve(Duration::ZERO);
        // The shell says it when the user closes the main window, and once more when Tauri ends.
        assert!(link().as_ref().unwrap().sender().is_none());
        say_goodbye();
        assert_eq!(told(&guardian), [SHELL_RENDERER_GONE, SESSION_DONE]);
    }

    #[test]
    fn the_guardian_says_which_windows_were_open() {
        let windows = ShellWindows {
            windows: vec![],
            next: 7,
        };
        let (shell, guardian) = linked(65536, 1024);
        let expected = windows.clone();
        let answering = std::thread::spawn(move || {
            let mut answers = vec![Err(peer_gone(GUARDIAN, "a test")), Ok(windows)];
            while let Some(answer) = answers.pop() {
                let request = loop {
                    let event = guardian.next_event(Some(Instant::now() + LONG));
                    if let ConnectionEvent::Event(Event::Message(message)) = event.unwrap() {
                        break message;
                    }
                };
                let Envelope::Request { id, method, .. } = request else {
                    panic!("{request:?}");
                };
                assert_eq!(method, ShellWindowsBeforeMethod::NAME);
                let sender = guardian.sender();
                // What the shell did not ask for does not count, but why core stays off it hears only once.
                let _ = sender.send_notification::<SessionDoneMethod>(&Empty {}, SendWait::NoWait);
                says(&guardian, "core", Some("the reason"));
                says(&guardian, "audio", Some("another reason"));
                match answer {
                    Ok(windows) => sender.send_response::<ShellWindowsBeforeMethod>(
                        id,
                        &windows,
                        SendWait::NoWait,
                    ),
                    Err(error) => {
                        sender.send_error(id, RpcError::application(error), SendWait::NoWait)
                    }
                }
                .unwrap();
            }
            guardian.close(LAST_WORDS);
        });
        relay::init(relay::config(run_id), false);
        let ask = || ask::<ShellWindowsBeforeMethod>(&shell, &Empty {});
        assert_eq!(ask(), Ok(Some(expected)));
        assert_eq!(page_hears().as_deref(), Some("the reason"));
        assert_eq!(ask().unwrap_err().english_detail, "a test");
        answering.join().unwrap();
        // The guardian has ended the link, before the question or after it.
        assert!(matches!(ask(), Ok(None) | Err(_)));
    }

    /// The environment of a shell that has a run and so a link to core.
    fn run_id(name: &str) -> Option<String> {
        (name == "UTAI_RUN_ID").then(|| "0".repeat(32))
    }
    /// What the guardian says of a process that has ended, with the error if it stays off.
    fn says(guardian: &Connection, role: &str, error: Option<&str>) {
        let error = error.map(|detail| peer_gone(CORE, detail));
        let ended = json!({"role": role, "instance": role, "lastLogLines": [], "error": error});
        let ended = serde_json::from_value(ended).unwrap();
        let sender = guardian.sender();
        let sent = sender.send_notification::<ProcEndedMethod>(&ended, SendWait::NoWait);
        sent.unwrap();
    }

    /// What a page that starts now hears of an error of the link to core.
    fn page_hears() -> Option<String> {
        let start = relay::at_start();
        let [Envelope::Notification { params, .. }] = &start[..] else {
            panic!("{start:?}");
        };
        params["error"]["englishDetail"].as_str().map(str::to_owned)
    }

    #[test]
    fn a_turn_of_the_link_takes_the_reason_why_core_stays_off() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        relay::init(relay::config(run_id), false);
        assert_eq!(page_hears(), None);
        let (shell, guardian) = linked(65536, 1024);
        hold(shell);
        let until = Instant::now() + LONG;
        while page_hears().as_deref() != Some("the reason") {
            assert!(Instant::now() < until, "the page does not hear it");
            says(&guardian, "core", Some("the reason"));
            // Another process and a clean end are nothing to it.
            says(&guardian, "core", None);
            says(&guardian, "audio", Some("another reason"));
            serve(Duration::ZERO);
            std::thread::sleep(Duration::from_millis(5));
        }
        end_link();
    }

    #[test]
    fn a_shell_that_cannot_go_on_ends_the_link_without_a_goodbye_and_names_only_a_refusal() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        for (refusal, expected) in [
            (Refusal::pin("environment", "x"), &[SHELL_REFUSED][..]),
            (Refusal::window("x"), &[]),
        ] {
            let (shell, guardian) = linked(65536, 1024);
            hold(shell);
            refusal.last_words();
            assert_eq!(told(&guardian), expected);
        }
    }

    /// The end waits only for a while, whatever that is: the limit of this test is far longer than `LAST_WORDS`.
    #[test]
    fn a_guardian_that_reads_nothing_does_not_hold_the_end() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let (shell, _guardian) = linked(1024, 1);
        let sender = shell.sender();
        hold(shell);
        // More than the guardian and the pipe take together.
        for _ in 0..200 {
            let empty = Empty {};
            let sent = sender.send_notification::<SessionDoneMethod>(&empty, SendWait::NoWait);
            assert!(sent.is_ok(), "{sent:?}");
        }
        let (ended, end) = mpsc::channel();
        std::thread::spawn(move || {
            end_link();
            let _ = ended.send(());
        });
        end.recv_timeout(LONG).expect("the link does not end");
    }

    #[test]
    fn a_link_that_the_guardian_ended_is_noticed() {
        let (shell, guardian) = linked(65536, 1024);
        let mut link = Link::new(shell);
        assert_eq!(link.serve(Duration::ZERO), Served::Beat);
        assert_eq!(link.serve(LONG), Served::Nothing);
        assert_eq!(heard(&guardian).as_deref(), Some(SESSION_HEARTBEAT));
        guardian.close(Duration::ZERO);
        let until = Instant::now() + LONG;
        while link.serve(Duration::ZERO) != Served::Gone {
            assert!(Instant::now() < until, "the end was not noticed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
