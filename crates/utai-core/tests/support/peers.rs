// SPDX-License-Identifier: GPL-3.0-or-later
//! The guardian and the clients of a core. The tests of the program use them, and so do the tests in the crate that give
//! core a disk of their own.
#![allow(dead_code)]
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, Id, RpcError, RunId, SendWait,
    envelope,
    pipe::{self, PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{methods::*, types::*};

/// How long a test waits for something that has to come. It is there for a hang and decides nothing else, however busy
/// the machine is (docs/dev/ci.md).
pub const HANG: Duration = Duration::from_secs(90);
/// The time that a core gets for its end when no test is about that time.
pub const IN_TIME: u32 = 60_000;

fn hang() -> Instant {
    Instant::now() + HANG
}

pub struct Guardian {
    pub connection: Arc<Connection>,
    pub events: mpsc::Receiver<ConnectionEvent>,
    pub core_hello: Hello,
}
impl Guardian {
    pub fn listen(run: &RunId) -> PipeListener {
        let name = PipeName::new(run, PipeSuffix::Guardian);
        PipeListener::new(name, "guardian", Some("core")).unwrap()
    }
    /// Takes the connection of a core that was started.
    pub fn accept(mut listener: PipeListener, run: &RunId) -> Self {
        let stream = listener
            .accept(Some(hang()))
            .unwrap()
            .expect("core guardian connect deadline");
        let mut hello = utai_core::platform::hello("guardian").unwrap();
        hello.role = Role("guardian".into());
        let captured = Arc::new(Mutex::new(None));
        let checked = captured.clone();
        let connection = Arc::new(
            Connection::server(
                stream,
                hello,
                [],
                Some("core"),
                run.clone(),
                move |hello, _| {
                    *checked.lock().unwrap() = Some(hello.clone());
                    Ok(())
                },
                ConnectionOptions::default(),
            )
            .unwrap(),
        );
        connection.wait_ready(Some(hang())).unwrap();
        let core_hello = captured.lock().unwrap().clone().unwrap();
        Self {
            events: events_of(&connection),
            connection,
            core_hello,
        }
    }
}
pub fn send_shutdown(guardian: &Connection, deadline_ms: u32) {
    let shutdown = Shutdown {
        reason: "test".into(),
        deadline_ms,
    };
    let sender = guardian.sender();
    let sent = sender.send_notification::<SessionShutdownMethod>(&shutdown, SendWait::NoWait);
    sent.unwrap();
}
/// Whether core says that it is done before its connection ends.
pub fn is_done(guardian_events: &mpsc::Receiver<ConnectionEvent>) -> bool {
    let until = hang();
    let left = || until.saturating_duration_since(Instant::now());
    while let Ok(event) = guardian_events.recv_timeout(left()) {
        match event {
            ConnectionEvent::Event(Event::Message(Envelope::Notification { method, .. }))
                if method == SESSION_DONE =>
            {
                return true;
            }
            ConnectionEvent::Ended(_) => break,
            _ => {}
        }
    }
    false
}
fn events_of(connection: &Arc<Connection>) -> mpsc::Receiver<ConnectionEvent> {
    let (send, events) = mpsc::channel();
    let receiving = connection.clone();
    thread::spawn(move || {
        while let Some(event) = receiving.next_event(None) {
            let ended = matches!(event, ConnectionEvent::Ended(_));
            if send.send(event).is_err() || ended {
                break;
            }
        }
    });
    events
}

pub fn command(op: &str, target: Option<&str>, fields: serde_json::Value) -> DocCommand {
    DocCommand {
        op: op.into(),
        target_id: target.map(str::to_owned),
        fields: serde_json::from_value(fields).unwrap(),
    }
}

pub struct Client {
    pub connection: Arc<Connection>,
    pub events: mpsc::Receiver<ConnectionEvent>,
    pub saved: VecDeque<Envelope>,
}
impl Client {
    pub fn connect(run: &RunId, role: &str, pid: Option<u32>) -> Result<Self, utai_ipc::SendError> {
        Self::connect_with(run, role, |hello| hello.pid = pid.unwrap_or(hello.pid))
    }
    /// `change` gets what the client says of itself.
    pub fn connect_with(
        run: &RunId,
        role: &str,
        change: impl FnOnce(&mut Hello),
    ) -> Result<Self, utai_ipc::SendError> {
        let stream = pipe::connect(
            &PipeName::new(run, PipeSuffix::Core),
            role,
            Some("core"),
            Some(hang()),
        )
        .unwrap();
        let mut hello = utai_core::platform::hello("client").unwrap();
        hello.role = Role(role.into());
        change(&mut hello);
        let connection = Arc::new(
            Connection::client(
                stream,
                hello,
                [],
                Some("core"),
                Some(run.clone()),
                ConnectionOptions::default(),
            )
            .unwrap(),
        );
        if let Err(error) = connection.wait_ready(Some(hang())) {
            connection.close(Duration::from_secs(1));
            return Err(error);
        }
        Ok(Self {
            events: events_of(&connection),
            connection,
            saved: VecDeque::new(),
        })
    }
    pub fn send<M: Method>(&self, params: &M::Params) -> Id {
        let sender = self.connection.sender();
        let id = sender.allocate_request_id().unwrap();
        sender
            .send_request::<M>(id.clone(), params, SendWait::NoWait)
            .unwrap();
        id
    }
    pub fn answer(&mut self, id: &Id) -> Envelope {
        self.find(|m|matches!(m,Envelope::Response{id:reply,..}|Envelope::Error{id:Some(reply),..} if reply==id))
    }
    pub fn result<M: Method>(&mut self, id: &Id) -> Result<M::Result, RpcError> {
        let answer = self.answer(id);
        match answer {
            Envelope::Error { error, .. } => Err(error),
            _ => Ok(envelope::typed_result::<M>(&answer, "shell").unwrap()),
        }
    }
    pub fn call<M: Method>(&mut self, params: &M::Params) -> Result<M::Result, RpcError> {
        let id = self.send::<M>(params);
        self.result::<M>(&id)
    }
    pub fn notice<M: Method>(&mut self) -> M::Params {
        envelope::typed_params::<M>(
            &self.find(|m| matches!(m,Envelope::Notification{method,..} if method==M::NAME)),
            "shell",
        )
        .unwrap()
    }
    pub fn find(&mut self, predicate: impl Fn(&Envelope) -> bool) -> Envelope {
        let until = hang();
        loop {
            assert!(Instant::now() < until, "client overall deadline");
            if let Some(index) = self.saved.iter().position(&predicate) {
                return self.saved.remove(index).unwrap();
            }
            match self
                .events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(ConnectionEvent::Event(Event::Message(message))) => {
                    if predicate(&message) {
                        return message;
                    }
                    self.saved.push_back(message);
                }
                Ok(ConnectionEvent::Ready(_)) => {}
                other => panic!("client event deadline or unexpected event: {other:?}"),
            }
        }
    }
    /// Waits until core has opened the journal, and forgets what the client got before that. One that was there early
    /// hears of the opening, and another one does not.
    pub fn settle(&mut self) {
        self.call::<DocGetSnapshotMethod>(&Empty {}).unwrap();
        self.saved.clear();
    }
    pub fn terminal(&mut self, task: &str) -> Task {
        // Its progress comes again and again, so each notice alone says nothing of a task that hangs.
        let until = hang();
        loop {
            assert!(Instant::now() < until, "the task does not end");
            let updated = self.notice::<TaskUpdatedMethod>();
            if updated.task.task_id == task && updated.task.state != TaskState::Running {
                return updated.task;
            }
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.connection.close(Duration::ZERO);
    }
}

pub fn wait_until(mut predicate: impl FnMut() -> bool) {
    let until = hang();
    while !predicate() {
        assert!(Instant::now() < until, "condition deadline");
        thread::sleep(Duration::from_millis(10));
    }
}
