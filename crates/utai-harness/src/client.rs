// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Deadline, Result, process::creation_time};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, Id, RunId, SendError,
    SendWait, envelope,
    pipe::{self, PipeName, PipeSuffix},
};
use utai_protocol::{constants::*, methods::Method, types::*};
use windows_sys::Win32::System::{
    Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    Threading::GetCurrentProcess,
};

#[derive(Clone, Debug)]
pub struct Stamped<T> {
    pub value: T,
    pub qpc: i64,
}
impl<T> Stamped<T> {
    fn map<U>(self, value: U) -> Stamped<U> {
        Stamped {
            value,
            qpc: self.qpc,
        }
    }
}
pub fn qpc(wait: &Deadline) -> Result<i64> {
    let mut value = 0;
    // SAFETY: The output pointer names a live i64.
    if unsafe { QueryPerformanceCounter(&mut value) } == 0 {
        return Err(wait.os("QueryPerformanceCounter", std::io::Error::last_os_error()));
    }
    Ok(value)
}
pub fn hello(wait: &Deadline) -> Result<Hello> {
    // SAFETY: The pseudo-handle is borrowed and valid for this process.
    let handle = unsafe { GetCurrentProcess() };
    let mut frequency = 0;
    // SAFETY: The output pointer names a live i64.
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
        return Err(wait.os("QueryPerformanceFrequency", std::io::Error::last_os_error()));
    }
    Ok(Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role("test".into()),
        instance: "harness".into(),
        pid: std::process::id(),
        process_start_time: creation_time(handle, wait)?,
        build_id: "utai-harness".into(),
        capabilities: vec![],
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: frequency,
    })
}
fn send_error(wait: &Deadline, error: SendError) -> crate::Error {
    match error {
        SendError::Error(e) => wait.coded(&e),
        SendError::NoRoom => wait.fail("send or hello deadline reached"),
        SendError::Closed => wait.fail("connection ended"),
    }
}

/// A short synchronous callback on the reader; later messages wait until it returns.
pub type NoticeObserver = Arc<dyn Fn(&Stamped<Envelope>) + Send + Sync>;

/// An eager reader timestamps arrival; calls and notice waits share one ordered saved queue.
pub struct Client {
    connection: Arc<Connection>,
    events: mpsc::Receiver<Result<Stamped<ConnectionEvent>>>,
    saved: VecDeque<Stamped<Envelope>>,
    peer: String,
    closed: bool,
    observer: Arc<Mutex<Option<NoticeObserver>>>,
}
impl Client {
    pub fn connect(
        run: &RunId,
        suffix: PipeSuffix,
        peer: &str,
        overall: &Deadline,
    ) -> Result<Self> {
        let wait = overall.capped(
            "connect",
            &format!("{peer} pipe and session.hello"),
            Duration::from_secs(10),
        );
        let name = PipeName::new(run, suffix);
        let stream = loop {
            wait.check()?;
            match pipe::connect(&name, "test", Some(peer), Some(wait.until())) {
                Ok(stream) => break stream,
                Err(error)
                    if error
                        .params
                        .get("os_error")
                        .and_then(serde_json::Value::as_u64)
                        == Some(2) =>
                {
                    wait.pause()?;
                }
                Err(error) => return Err(wait.coded(&error)),
            }
        };
        let connection = Connection::client(
            stream,
            hello(&wait)?,
            [],
            Some(peer),
            Some(run.clone()),
            ConnectionOptions::default(),
        )
        .map_err(|e| wait.coded(&e))?;
        let client = Self::from_connection(connection, peer, overall)?;
        if let Err(error) = client.connection.wait_ready(Some(wait.until())) {
            return Err(send_error(&wait, error));
        }
        Ok(client)
    }
    /// Also accepts a non-pipe connection for isolated client controls.
    pub fn from_connection(connection: Connection, peer: &str, overall: &Deadline) -> Result<Self> {
        let connection = Arc::new(connection);
        let receiving = connection.clone();
        let lifetime = overall.clone();
        let (send, events) = mpsc::channel();
        let observer = Arc::new(Mutex::new(None::<NoticeObserver>));
        let observing = observer.clone();
        thread::Builder::new()
            .name("harness-client".into())
            .spawn(move || {
                while let Some(event) = receiving.next_event(Some(lifetime.until())) {
                    let ended = matches!(event, ConnectionEvent::Ended(_));
                    let stamped = qpc(&lifetime).and_then(|qpc| {
                        if let ConnectionEvent::Event(Event::Message(message)) = &event
                            && matches!(message, Envelope::Notification { .. })
                        {
                            let callback = observing
                                .lock()
                                .map_err(|_| lifetime.fail("notice observer lock poisoned"))?
                                .clone();
                            if let Some(callback) = callback {
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    callback(&Stamped {
                                        value: message.clone(),
                                        qpc,
                                    })
                                }))
                                .map_err(|_| lifetime.fail("notice observer panicked"))?;
                            }
                        }
                        Ok(Stamped { value: event, qpc })
                    });
                    let failed = stamped.is_err();
                    if send.send(stamped).is_err() || ended || failed {
                        break;
                    }
                }
            })
            .map_err(|e| overall.os("spawn client reader thread", e))?;
        Ok(Self {
            connection,
            events,
            saved: VecDeque::new(),
            peer: peer.into(),
            closed: false,
            observer,
        })
    }
    /// Collect evidence on the eager reader before a notice enters its saved queue.
    /// The callback must finish promptly and must not call this client.
    pub fn set_notice_observer(
        &mut self,
        observer: Option<NoticeObserver>,
        wait: &Deadline,
    ) -> Result<()> {
        wait.check()?;
        *self
            .observer
            .lock()
            .map_err(|_| wait.fail("notice observer lock poisoned"))? = observer;
        Ok(())
    }
    pub fn send<M: Method>(&self, params: &M::Params, wait: &Deadline) -> Result<Id> {
        wait.check()?;
        let sender = self.connection.sender();
        let id = sender.allocate_request_id().map_err(|e| wait.coded(&e))?;
        sender
            .send_request::<M>(id.clone(), params, SendWait::Until(wait.until()))
            .map_err(|e| send_error(wait, e))?;
        Ok(id)
    }
    pub fn find(
        &mut self,
        wait: &Deadline,
        predicate: impl Fn(&Envelope) -> bool,
    ) -> Result<Stamped<Envelope>> {
        loop {
            wait.check()?;
            if let Some(index) = self.saved.iter().position(|s| predicate(&s.value)) {
                return self
                    .saved
                    .remove(index)
                    .ok_or_else(|| wait.fail("saved message disappeared"));
            }
            let stamped = self.events.recv_timeout(wait.remaining()).map_err(|e| {
                wait.fail(match e {
                    mpsc::RecvTimeoutError::Timeout => "deadline reached",
                    mpsc::RecvTimeoutError::Disconnected => "client reader ended",
                })
            })??;
            match stamped.value {
                ConnectionEvent::Event(Event::Message(message)) => {
                    let message = Stamped {
                        value: message,
                        qpc: stamped.qpc,
                    };
                    if predicate(&message.value) {
                        return Ok(message);
                    }
                    self.saved.push_back(message);
                }
                ConnectionEvent::Ended(reason) => {
                    return Err(match reason.error() {
                        Some(error) => wait.coded(error),
                        None => wait.fail("connection ended"),
                    });
                }
                ConnectionEvent::Event(Event::ProtocolError(error)) => {
                    return Err(wait.coded(&error));
                }
                _ => {}
            }
        }
    }
    pub fn call<M: Method>(
        &mut self,
        params: &M::Params,
        wait: &Deadline,
    ) -> Result<Stamped<M::Result>> {
        let id = self.send::<M>(params, wait)?;
        let answer = self.find(wait, |m| matches!(m, Envelope::Response{id:reply,..}|Envelope::Error{id:Some(reply),..} if *reply == id))?;
        if let Envelope::Error { error, .. } = &answer.value {
            return Err(wait.coded(&error.data));
        }
        let value =
            envelope::typed_result::<M>(&answer.value, &self.peer).map_err(|e| wait.coded(&e))?;
        Ok(answer.map(value))
    }
    pub fn notice<M: Method>(&mut self, wait: &Deadline) -> Result<Stamped<M::Params>> {
        let message = self.find(
            wait,
            |m| matches!(m, Envelope::Notification {method,..} if method == M::NAME),
        )?;
        let value =
            envelope::typed_params::<M>(&message.value, &self.peer).map_err(|e| wait.coded(&e))?;
        Ok(message.map(value))
    }
    pub fn terminal(&mut self, task: &str, wait: &Deadline) -> Result<Stamped<Task>> {
        loop {
            let notice = self.notice::<utai_protocol::methods::TaskUpdatedMethod>(wait)?;
            if notice.value.task.task_id == task && notice.value.task.state != TaskState::Running {
                return Ok(Stamped {
                    value: notice.value.task,
                    qpc: notice.qpc,
                });
            }
        }
    }
    pub fn close(&mut self, wait: &Deadline) -> Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        let connection = self.connection.clone();
        let (send, receive) = mpsc::channel();
        thread::Builder::new()
            .name("harness-client-close".into())
            .spawn(move || {
                connection.close(Duration::ZERO);
                let _ = send.send(());
            })
            .map_err(|e| wait.os("spawn client close thread", e))?;
        receive
            .recv_timeout(wait.remaining())
            .map_err(|_| wait.fail("connection close deadline reached"))
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let wait = Deadline::after("client cleanup", "connection close", Duration::from_secs(2));
        if let Err(error) = self.close(&wait) {
            eprintln!("{error}");
        }
    }
}
