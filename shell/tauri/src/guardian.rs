// SPDX-License-Identifier: GPL-3.0-or-later
//! The link to the guardian. Over it the shell says that the thread that serves its windows runs, that the main window is
//! on the screen, and why it ends. A timer of that thread serves the link, so its heartbeats stop when the windows stop,
//! and they go on while others serve its messages: the engine during a start, or Windows while the user moves a window.
use crate::pins::Refusal;
use crate::{log, relay};
use serde_json::json;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use utai_ipc::pipe::{self, PipeName, PipeSuffix};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, PeerHello, RunId, SendError, SendWait,
    malformed, peer_gone,
};
use utai_protocol::constants::*;
use utai_protocol::methods::{Method, SessionDoneMethod, SessionHeartbeatMethod};
use utai_protocol::types::{Empty, ErrorObject, Heartbeat, Hello};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

const GUARDIAN: &str = "guardian";
/// How long the shell looks for the pipe, as the other processes do.
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
const CONNECT_RETRY: Duration = Duration::from_millis(20);
/// How long the end of the shell waits until what it said last is on the wire.
const LAST_WORDS: Duration = Duration::from_secs(1);
const BEAT: Duration = Duration::from_millis(HEARTBEAT_INTERVAL_MS);

struct Link {
    connection: Arc<Connection>,
    /// When the last heartbeat was sent, and how many there were.
    beat: Instant,
    beats: u64,
    /// The shell itself closes the connection.
    closing: bool,
}
impl Link {
    /// Sends a heartbeat if the last one is this old. Returns whether the guardian is still there.
    fn serve(&mut self, age: Duration) -> bool {
        if self.closing || self.beat.elapsed() < age {
            return true;
        }
        self.beat = Instant::now();
        self.beats += 1;
        let beat = Heartbeat {
            seq: self.beats,
            sent_qpc: relay::qpc().qpc,
            busy: None,
        };
        let sender = self.connection.sender();
        // Without room for it the guardian takes nothing, and then a later one says as much.
        let _ = sender.send_notification::<SessionHeartbeatMethod>(&beat, SendWait::NoWait);
        // The guardian asks nothing of a shell, so only the end of the link matters.
        while let Some(event) = self.connection.next_event(Some(Instant::now())) {
            if matches!(event, ConnectionEvent::Ended(_)) {
                return false;
            }
        }
        true
    }
}

/// Not bound to the main thread: the thread that watches its steps ends the shell when one hangs. It is locked only for
/// what does not wait, so a main thread that hangs does not keep it.
static LINK: Mutex<Option<Link>> = Mutex::new(None);

fn link() -> MutexGuard<'static, Option<Link>> {
    LINK.lock().unwrap_or_else(|e| e.into_inner())
}
fn hold(connection: Connection) {
    *link() = Some(Link {
        connection: Arc::new(connection),
        beat: Instant::now(),
        beats: 0,
        closing: false,
    });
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
    let gone = link().as_mut().is_some_and(|link| !link.serve(age));
    if gone {
        Refusal::window("the connection to the guardian ended").exit();
    }
}

/// Tells the guardian something, if there is one. It does not wait.
pub fn tell<M: Method>(params: &M::Params) {
    let Some(sender) = link().as_ref().map(|link| link.connection.sender()) else {
        return;
    };
    if let Err(error) = sender.send_notification::<M>(params, SendWait::NoWait) {
        let fields = json!({"method": M::NAME, "error": log::english(&error)});
        log::event("guardian.notSent", fields);
    }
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

/// The end that the user wanted: the guardian hears a goodbye, and the link ends.
pub fn say_goodbye() {
    tell::<SessionDoneMethod>(&Empty {});
    end_link();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use utai_ipc::{Envelope, Event, MemoryTransport};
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
        let until = Instant::now() + LONG;
        loop {
            match guardian.next_event(Some(until)).expect("an event") {
                ConnectionEvent::Event(Event::Message(Envelope::Notification {
                    method, ..
                })) => return Some(method),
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
        assert_eq!(told(&guardian), [SHELL_RENDERER_GONE, SESSION_DONE]);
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
        let mut link = Link {
            connection: Arc::new(shell),
            beat: Instant::now(),
            beats: 0,
            closing: false,
        };
        assert!(link.serve(Duration::ZERO));
        assert_eq!(heard(&guardian).as_deref(), Some(SESSION_HEARTBEAT));
        guardian.close(Duration::ZERO);
        let until = Instant::now() + LONG;
        while link.serve(Duration::ZERO) {
            assert!(Instant::now() < until, "the end was not noticed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
