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
    Connection, ConnectionEvent, ConnectionOptions, HANDSHAKE_LIMIT, PeerHello, RunId,
    pipe::{self, PipeListener, PipeName, PipeSuffix},
};
use utai_log::{Level, Logger};
use utai_protocol::{constants::*, types::*};

pub const SESSION_LIMIT: usize = 16;
pub const GUARDIAN_RETRY: Duration = Duration::from_millis(20);
pub const GUARDIAN_CONNECT_LIMIT: Duration = Duration::from_secs(10);
pub const AUDIO_REFUSED_RETRY: Duration = Duration::from_secs(5);
pub const AUDIO_STABLE: Duration = Duration::from_secs(5);
pub const AUDIO_RETRY_STEPS: [Duration; 4] = [
    Duration::from_millis(100),
    Duration::from_millis(250),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];

pub struct Admission {
    pub diag: bool,
    pub count: Arc<AtomicUsize>,
    pub log: Arc<Logger>,
}

#[derive(Default)]
pub struct Control {
    pub stop: AtomicBool,
    /// Whether nobody starts audio for now, so that there is nothing to look for. Only the link to audio reads it.
    pub rests: AtomicBool,
    pub current: Mutex<Option<Arc<Connection>>>,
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
                "core",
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

pub fn guardian(
    config: &Config,
    hello: &Hello,
    registry: &Registry,
) -> Result<Arc<Connection>, ErrorObject> {
    let until = Instant::now() + GUARDIAN_CONNECT_LIMIT;
    let stream = loop {
        match pipe::connect(
            &PipeName::new(&config.run, PipeSuffix::Guardian),
            "core",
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
    match connection.wait_ready(Some(Instant::now() + HANDSHAKE_LIMIT)) {
        Ok(ready) if peer_role(&ready.peer) == "guardian" => Ok(connection),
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

pub(crate) fn thread_error(error: io::Error) -> ErrorObject {
    utai_ipc::connection_failed(
        "core",
        error.raw_os_error().unwrap_or(0) as u32,
        "could not start core thread",
    )
}

pub fn pump(
    connection: Arc<Connection>,
    source: Source,
    send: mpsc::SyncSender<Input>,
) -> Result<(), ErrorObject> {
    let pumping = connection.clone();
    match thread::Builder::new()
        .name("core pump".into())
        .spawn(move || {
            while let Some(event) = pumping.next_event(None) {
                let ended = matches!(event, ConnectionEvent::Ended(_));
                if send.send(Input::Event(source, Box::new(event))).is_err() || ended {
                    break;
                }
            }
            // The answer that refuses a hello can still be on its way.
            pumping.close(Duration::from_secs(1));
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
        .name("core accept".into())
        .spawn(move || {
            let mut next = 0;
            let mut backoff = Duration::from_millis(50);
            let mut failing = None;
            while !stop.stop.load(Ordering::Acquire) {
                let outcome = listener.accept(Some(Instant::now() + Duration::from_millis(100)));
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
                            sleep(&stop, backoff);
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
                    let role_ok = role == "shell" || role == "probe" || (diag && role == "test");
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
                            "core.sessionRefused",
                            json!({"role":hello.role,"pid":hello.pid}),
                            Some(ErrorCode::CorePeerRefused.as_str()),
                        );
                        Err(app_error(
                            ErrorCode::CorePeerRefused,
                            json!({"role":hello.role,"pid":hello.pid}),
                            "Core refused the peer role, pid or session limit.",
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
                            role: String::new(),
                            pid: 0,
                            dropped: 0,
                            last_drop_log: None,
                            last_error_log: None,
                            send_errors: 0,
                            requests: Default::default(),
                        };
                        if send.send(Input::Session(next, Box::new(session))).is_err() {
                            connection.close(Duration::ZERO);
                            break;
                        }
                        if let Err(error) = pump(connection, Source::Session(next), send.clone()) {
                            write_log(
                                &admission.log,
                                Level::Error,
                                "core.forwardFailed",
                                json!({"method":"pump","error":error}),
                                Some(&error.code),
                            );
                            // Close has joined the handshake, so its admission metadata is final.
                            let _ = send.send(Input::Event(
                                Source::Session(next),
                                Box::new(ConnectionEvent::Ended(utai_ipc::EndReason::LocalClose)),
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
        .map(|_| ())
        .map_err(thread_error)
}

fn permanent(error: &ErrorObject) -> bool {
    matches!(
        error.code.as_str(),
        PROTOCOL_VERSION_MISMATCH | PROTOCOL_CAPABILITY_MISSING | IPC_FRAME_MALFORMED
    ) || (error.code == IPC_CONNECTION_FAILED && error.params.get("os_error") == Some(&json!(5)))
}
fn sleep(control: &Control, duration: Duration) {
    let until = Instant::now() + duration;
    while !control.stop.load(Ordering::Acquire) && Instant::now() < until {
        thread::sleep(
            until
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(20)),
        );
    }
}
pub fn audio(
    run: RunId,
    hello: Hello,
    control: Arc<Control>,
    send: mpsc::SyncSender<Input>,
    log: Arc<Logger>,
) -> Result<(), ErrorObject> {
    thread::Builder::new().name("core audio link".into()).spawn(move || {
        let mut failures = 0usize;
        let mut failing = None;
        while !control.stop.load(Ordering::Acquire) {
            if control.rests.load(Ordering::Acquire) {
                failures = 0;
                sleep(&control, AUDIO_RETRY_STEPS[0]);
                continue;
            }
            let mut is_permanent = false;
            let mut up_at = None;
            let outcome = (|| -> Result<(), ErrorObject> {
                let stream = pipe::connect(
                    &PipeName::new(&run, PipeSuffix::Audio),
                    "core",
                    Some("audio"),
                    Some(Instant::now() + Duration::from_millis(100)),
                )?;
                let connection = control.registry.open(false, || Connection::client(
                    stream,
                    hello.clone(),
                    [],
                    Some("audio"),
                    Some(run.clone()),
                    ConnectionOptions::default(),
                ))?;
                *control.current.lock().unwrap() = Some(connection.clone());
                let mut was_ready = false;
                while !control.stop.load(Ordering::Acquire) {
                    let Some(event) =
                        connection.next_event(Some(Instant::now() + Duration::from_millis(50)))
                    else {
                        continue;
                    };
                    match &event {
                        ConnectionEvent::Ready(ready) => {
                            if peer_role(&ready.peer) != "audio" {
                                is_permanent = true;
                                connection.close(Duration::ZERO);
                                return Err(utai_ipc::malformed(
                                    "audio",
                                    "audio pipe peer is not audio",
                                ));
                            }
                            was_ready = true;
                            up_at = Some(Instant::now());
                            // Each outage starts its own run of repeated failures.
                            failing = None;
                            let input = Input::Audio(connection.clone(), ready.peer_process_id);
                            if send.send(input).is_err() {
                                break;
                            }
                        }
                        ConnectionEvent::Ended(reason) => {
                            if !was_ready {
                                is_permanent = reason.error().is_some_and(permanent);
                                // Nothing is logged once the stop flag is seen.
                                if let Some(error) = reason
                                    .error()
                                    .filter(|_| !control.stop.load(Ordering::Acquire))
                                {
                                    if is_permanent {
                                        write_log(&log, Level::Warn, "core.forwardFailed", json!({"component":"audio","error":error}), Some(&error.code));
                                        failing = None;
                                    } else if let Some(repeats) = report_failure(&mut failing, error) {
                                        write_log(&log, Level::Warn, "core.forwardFailed", json!({"component":"audio","error":error,"repeats":repeats}), Some(&error.code));
                                    }
                                }
                            } else {
                                let _ =
                                    send.send(Input::Event(Source::Audio, Box::new(event.clone())));
                            }
                            break;
                        }
                        _ if was_ready
                            && send
                                .send(Input::Event(Source::Audio, Box::new(event.clone())))
                                .is_err() =>
                        {
                            break;
                        }
                        _ => {}
                    }
                }
                connection.close(Duration::ZERO);
                Ok(())
            })();
            *control.current.lock().unwrap() = None;
            if let Err(error) = outcome {
                is_permanent |= permanent(&error);
                if control.stop.load(Ordering::Acquire) {
                    // Nothing is logged once the stop flag is seen.
                } else if is_permanent {
                    write_log(&log, Level::Warn, "core.forwardFailed", json!({"component":"audio","error":error}), Some(&error.code));
                    failing = None;
                } else if let Some(repeats) = report_failure(&mut failing, &error) {
                    write_log(&log, Level::Warn, "core.forwardFailed", json!({"component":"audio","error":error,"repeats":repeats}), Some(&error.code));
                }
            }
            let up = up_at.map(|at: Instant| at.elapsed());
            sleep(&control, audio_pause(&mut failures, up, is_permanent));
        }
    }).map(|_| ()).map_err(thread_error)
}
/// The pause before core looks for audio again. `failures` are those in a row before this one, and `up` is how long this link
/// was ready.
fn audio_pause(failures: &mut usize, up: Option<Duration>, is_permanent: bool) -> Duration {
    if up.is_some_and(|up| up >= AUDIO_STABLE) {
        *failures = 0;
    }
    let step = AUDIO_RETRY_STEPS[(*failures).min(AUDIO_RETRY_STEPS.len() - 1)];
    *failures = failures.saturating_add(1);
    if is_permanent {
        AUDIO_REFUSED_RETRY
    } else {
        step
    }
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

    #[test]
    fn core_looks_for_audio_soon_and_less_often_only_while_it_fails() {
        let ms = Duration::from_millis;
        let mut failures = 0;
        let mut pause = |up, is_permanent| audio_pause(&mut failures, up, is_permanent);
        for step in [100, 250, 500, 1000, 1000] {
            assert_eq!(pause(None, false), ms(step));
        }
        // A link that was ready for a shorter time is one more failure.
        assert_eq!(pause(Some(ms(4999)), false), ms(1000));
        assert_eq!(pause(Some(ms(5000)), false), ms(100));
        assert_eq!(pause(None, true), ms(5000));
        assert_eq!(pause(None, false), ms(500));
    }
}
