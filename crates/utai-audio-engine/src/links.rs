// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    config::Config,
    runtime::{Input, Session, Source, app_error, write_log},
};
use serde_json::json;
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_errors::ErrorCode;
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, PeerHello, RunId,
    pipe::{self, PipeListener, PipeName, PipeSuffix},
};
use utai_log::{Level, Logger};
use utai_protocol::{constants::*, types::*};

pub const SESSION_LIMIT: usize = 1;
pub const GUARDIAN_RETRY: Duration = Duration::from_millis(20);
pub const GUARDIAN_CONNECT_LIMIT: Duration = Duration::from_secs(10);
pub struct Admission {
    pub diag: bool,
    pub count: Arc<AtomicUsize>,
    pub log: Arc<Logger>,
}

#[derive(Default)]
pub struct Control {
    pub stop: AtomicBool,
    pub registry: Arc<Registry>,
}
/// Retains every link until its final report has been written by the main thread.
#[derive(Default)]
pub struct Registry {
    state: Mutex<RegistryState>,
}
#[derive(Default)]
struct RegistryState {
    sealed: bool,
    links: Vec<(Arc<Connection>, bool)>,
}
impl Registry {
    fn open(
        &self,
        session: bool,
        create: impl FnOnce() -> Result<Connection, ErrorObject>,
    ) -> Result<Arc<Connection>, ErrorObject> {
        let mut state = self.state.lock().unwrap();
        if state.sealed {
            return Err(utai_ipc::peer_gone(
                "audio",
                "The process is closing its links.",
            ));
        }
        let connection = Arc::new(create()?);
        state.links.push((connection.clone(), session));
        Ok(connection)
    }
    pub fn sessions(&self) -> Vec<Arc<Connection>> {
        self.state
            .lock()
            .unwrap()
            .links
            .iter()
            .filter(|(_, session)| *session)
            .map(|(c, _)| c.clone())
            .collect()
    }
    pub fn seal(&self) -> Vec<Arc<Connection>> {
        let mut state = self.state.lock().unwrap();
        state.sealed = true;
        state.links.iter().map(|(c, _)| c.clone()).collect()
    }
    pub fn report_closed(&self, log: &Logger) {
        // Removing a closed entry marks it reported, including a handshake that never became Ready.
        self.state.lock().unwrap().links.retain(|(connection, _)| {
            if !connection.is_closed() {
                return true;
            }
            if let Ok(ready) = connection.wait_ready(Some(Instant::now())) {
                let pid = match &ready.peer {
                    PeerHello::Client(h) => h.pid,
                    PeerHello::Server(h) => h.pid,
                };
                let mut fields = connection.link_report();
                fields["peer"] = json!(peer_role(&ready.peer));
                fields["peerPid"] = json!(pid);
                write_log(log, Level::Info, "link.stats", fields, None);
            }
            false
        });
    }
}

/// Returns the connection and the guardian's process id.
pub fn guardian(
    config: &Config,
    hello: &Hello,
    registry: &Registry,
) -> Result<(Arc<Connection>, u32), ErrorObject> {
    let until = Instant::now() + GUARDIAN_CONNECT_LIMIT;
    let stream = loop {
        match pipe::connect(
            &PipeName::new(&config.run, PipeSuffix::Guardian),
            "audio",
            Some("guardian"),
            Some(until),
        ) {
            Ok(stream) => break stream,
            Err(e) if e.params.get("os_error") == Some(&json!(2)) && Instant::now() < until => {
                thread::sleep(GUARDIAN_RETRY)
            }
            Err(e) => return Err(e),
        }
    };
    let connection = registry.open(false, || {
        Connection::client(
            stream,
            hello.clone(),
            [],
            Some("guardian"),
            Some(config.run.clone()),
            ConnectionOptions::default(),
        )
    })?;
    match connection.wait_ready(Some(
        Instant::now() + Duration::from_millis(HANDSHAKE_TIMEOUT_MS),
    )) {
        Ok(ready) if peer_role(&ready.peer) == "guardian" => {
            let pid = match &ready.peer {
                PeerHello::Client(h) => h.pid,
                PeerHello::Server(h) => h.pid,
            };
            Ok((connection, pid))
        }
        Ok(_) => {
            connection.close(Duration::ZERO);
            Err(utai_ipc::malformed(
                "guardian",
                "guardian pipe peer is not guardian",
            ))
        }
        Err(e) => {
            connection.close(Duration::from_secs(1));
            Err(match e {
                utai_ipc::SendError::Error(e) => e,
                _ => utai_ipc::peer_gone("guardian", "guardian handshake did not finish"),
            })
        }
    }
}
pub fn peer_role(peer: &PeerHello) -> &str {
    match peer {
        PeerHello::Client(h) => &h.role.0,
        PeerHello::Server(h) => &h.role.0,
    }
}

fn thread_error(error: io::Error) -> ErrorObject {
    utai_ipc::connection_failed(
        "audio",
        error.raw_os_error().unwrap_or(0) as u32,
        "could not start audio thread",
    )
}

pub fn pump(
    connection: Arc<Connection>,
    source: Source,
    send: mpsc::SyncSender<Input>,
) -> Result<(), ErrorObject> {
    let pumping = connection.clone();
    match thread::Builder::new()
        .name("audio pump".into())
        .spawn(move || {
            crate::unwind::outer(|| {
                while let Some(event) = pumping.next_event(None) {
                    let ended = matches!(event, ConnectionEvent::Ended(_));
                    if send.send(Input::Event(source, Box::new(event))).is_err() || ended {
                        break;
                    }
                }
                pumping.close(Duration::from_secs(1));
            })
        }) {
        Ok(_) => Ok(()),
        Err(error) => {
            connection.close(Duration::ZERO);
            Err(thread_error(error))
        }
    }
}

/// Shared reporting rule for repeated listener and transient audio failures.
fn report_failure(
    failing: &mut Option<(String, u64, Instant)>,
    error: &ErrorObject,
) -> Option<u64> {
    let now = Instant::now();
    match failing {
        Some((code, repeats, logged)) if *code == error.code => {
            *repeats += 1;
            if now.duration_since(*logged) >= Duration::from_secs(60) {
                *logged = now;
                Some(*repeats)
            } else {
                None
            }
        }
        _ => {
            *failing = Some((error.code.clone(), 1, now));
            Some(1)
        }
    }
}

pub fn accept(
    mut listener: PipeListener,
    hello: Hello,
    run: RunId,
    admission: Admission,
    stop: Arc<Control>,
    send: mpsc::SyncSender<Input>,
) -> Result<(), ErrorObject> {
    thread::Builder::new()
        .name("audio accept".into())
        .spawn(move || {
            crate::unwind::outer(|| {
                let mut next = 0;
                let mut backoff = Duration::from_millis(50);
                let mut failing = None;
                while !stop.stop.load(Ordering::Acquire) {
                    let outcome =
                        listener.accept(Some(Instant::now() + Duration::from_millis(100)));
                    if outcome.is_ok() {
                        backoff = Duration::from_millis(50);
                        failing = None;
                    }
                    let stream = match outcome {
                        Ok(Some(stream)) => stream,
                        Ok(None) => continue,
                        Err(e) => {
                            if !stop.stop.load(Ordering::Acquire) {
                                if let Some(repeats) = report_failure(&mut failing, &e) {
                                    write_log(
                                        &admission.log,
                                        Level::Warn,
                                        "listener.acceptFailed",
                                        json!({"error":e,"repeats":repeats}),
                                        Some(&e.code),
                                    );
                                }
                                thread::sleep(backoff);
                                backoff = (backoff * 2).min(Duration::from_secs(2));
                            }
                            continue;
                        }
                    };
                    next += 1;
                    let metadata = Arc::new(Mutex::new(None));
                    let checked = metadata.clone();
                    let slots = admission.count.clone();
                    let diag = admission.diag;
                    let log = admission.log.clone();
                    let check = move |hello: &Hello, peer: Option<u32>| {
                        let role = hello.role.0.as_str();
                        let role_ok = role == "core" || (diag && role == "test");
                        let admitted = role_ok
                            && peer == Some(hello.pid)
                            && slots
                                .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                                    (n < SESSION_LIMIT).then_some(n + 1)
                                })
                                .is_ok();
                        *checked.lock().unwrap() = Some((hello.clone(), admitted));
                        if admitted {
                            Ok(())
                        } else {
                            write_log(
                                &log,
                                Level::Warn,
                                "audio.sessionRefused",
                                json!({"role":hello.role,"pid":hello.pid}),
                                Some(ErrorCode::AudioPeerRefused.as_str()),
                            );
                            Err(app_error(
                                ErrorCode::AudioPeerRefused,
                                json!({"role":hello.role,"pid":hello.pid}),
                                "Audio refused the peer role, pid or session limit.",
                            ))
                        }
                    };
                    match stop.registry.open(true, || {
                        Connection::server(
                            stream,
                            hello.clone(),
                            [],
                            None,
                            run.clone(),
                            check,
                            ConnectionOptions::default(),
                        )
                    }) {
                        Ok(connection) => {
                            let session = Session {
                                connection: connection.clone(),
                                metadata: metadata.clone(),
                                ready: false,
                                drops: Default::default(),
                            };
                            if send.send(Input::Session(next, Box::new(session))).is_err() {
                                connection.close(Duration::ZERO);
                                break;
                            }
                            if let Err(error) =
                                pump(connection, Source::Session(next), send.clone())
                            {
                                write_log(
                                    &admission.log,
                                    Level::Error,
                                    "audio.forwardFailed",
                                    json!({"method":"pump","error":error}),
                                    Some(&error.code),
                                );
                                // Close has joined the handshake, so its admission metadata is final.
                                let _ = send.send(Input::Event(
                                    Source::Session(next),
                                    Box::new(ConnectionEvent::Ended(
                                        utai_ipc::EndReason::LocalClose,
                                    )),
                                ));
                            }
                        }
                        Err(e) => {
                            if metadata
                                .lock()
                                .unwrap()
                                .as_ref()
                                .is_some_and(|(_, yes)| *yes)
                            {
                                admission.count.fetch_sub(1, Ordering::AcqRel);
                            }
                            let _ = send.send(Input::Failure(Box::new(e)));
                        }
                    }
                }
            })
        })
        .map(|_| ())
        .map_err(thread_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_registry_opens_no_link() {
        let registry = Registry::default();
        assert!(registry.seal().is_empty());
        let opened = registry.open(true, || panic!("a sealed registry must not make a link"));
        assert!(opened.is_err());
        assert!(registry.seal().is_empty());
    }
}
