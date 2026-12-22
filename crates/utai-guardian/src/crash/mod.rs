// SPDX-License-Identifier: GPL-3.0-or-later
//! The dump server of the guardian (docs/dev/crash-capture.md): minidumper's server on a thread of its own, and a new one
//! whenever one ends. Without it the app runs on, and a crash leaves no dump.
//!
//! [`Outside`] writes the dumps of the processes that hang and so cannot ask.
mod files;
mod limits;
mod outside;
mod reason;
mod records;
mod requests;
mod retention;
mod service;
mod turns;
mod voice;

pub use limits::Uptime;
pub use outside::{Hang, HangDump, Holding, Outside, WriteDump};
pub use records::{Crashes, End, Ending, Say, Who};
#[cfg(test)]
pub use requests::{AFTER_ITS_DUMP, Outcome};
pub use requests::{Failure, Request, Requests};
pub use turns::{ForAStart, Turn, Turns};

use crate::runtime::{Shared, error};
use limits::{Repeats, Worker, pause};
use minidumper::{Server, SocketName};
use serde_json::json;
use service::{Handler, REQUEST_WITHIN, Service, TURN_LIMIT};
use std::{
    ffi::OsStr,
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use utai_crash::{Connection, DUMP_WAIT_MS, Probe};
use utai_crash_format::SOCKET_PATH_MAX_BYTES;
use utai_errors::ErrorCode;
use utai_ipc::RunId;
use utai_log::Level;
use utai_protocol::{constants::HEARTBEAT_TIMEOUT_MS, types::ErrorObject};
use utai_supervise::Job;
use voice::{Voice, hear_libraries};
use windows_sys::Win32::Networking::WinSock::{WSAEADDRINUSE, WSAEINVAL};

/// The longest time from the request for a dump to its end. After it, the process that Windows still holds is ended. The
/// client no longer waits by then, and the process does not yet count as one that hangs.
const DUMP_LIMIT: Duration = Duration::from_secs(8);
const _: () = assert!(
    TURN_LIMIT.as_millis() < DUMP_WAIT_MS as u128
        && DUMP_LIMIT.as_millis() > DUMP_WAIT_MS as u128
        && DUMP_LIMIT.as_millis() < HEARTBEAT_TIMEOUT_MS as u128
        && requests::OPEN_AT_MOST.as_millis()
            >= REQUEST_WITHIN.as_millis() + DUMP_LIMIT.as_millis()
);
/// How long the end of the guardian waits for the server's thread. The thread looks for its end every 10 ms.
const STOP_LIMIT: Duration = Duration::from_secs(2);
/// A server that ended is replaced at once. If the next one ends as well, its successor waits this long, and twice as
/// long after every further end up to the maximum, until one lasted for `STEADY`.
const RESTART_DELAY_MIN: Duration = Duration::from_millis(50);
const RESTART_DELAY_MAX: Duration = Duration::from_secs(2);
const STEADY: Duration = Duration::from_secs(60);
/// A guardian that starts has its socket for a moment before it listens there.
const SECOND_LOOK: Duration = Duration::from_millis(100);

/// The way on which the processes of this guardian ask for a dump. Dropping it ends the server.
pub struct Channel {
    path: String,
    uptime: Arc<Uptime>,
    voice: Arc<Voice>,
    worker: Worker,
}

impl Channel {
    /// Opens the socket in the folder `temp` and serves it until the end. `live` are the sockets there on which others
    /// listen. A failure is in the log, and the run goes on without a server.
    pub fn start(
        temp: &Path,
        live: &[String],
        crashes: &Arc<Crashes>,
        run: &RunId,
        shared: &Arc<Shared>,
        job: &Arc<Job>,
    ) -> Option<Self> {
        Self::open(temp, live, crashes, run, shared, job)
            .map_err(|error| {
                shared.log(
                    Level::Error,
                    "crash.channelFailed",
                    "There is no dump server in this run.",
                    json!({"error": error}),
                    Some(&error.code),
                );
            })
            .ok()
    }

    fn open(
        temp: &Path,
        live: &[String],
        crashes: &Arc<Crashes>,
        run: &RunId,
        shared: &Arc<Shared>,
        job: &Arc<Job>,
    ) -> Result<Self, ErrorObject> {
        let path = socket_path(temp, run)?;
        let bytes = path.len();
        if live.contains(&path) {
            return Err(channel_failed(
                "bind",
                WSAEADDRINUSE as u32,
                "another guardian listens at the path of the socket",
            ));
        }
        let failed =
            |failure: Failure| channel_failed(failure.call, failure.os_error, failure.to_string());
        let server = Server::with_name(SocketName::path(&path))
            .map_err(|error| failed(Failure::new("bind", &error)))?;
        let voice = Arc::new(Voice::new(shared.clone()));
        hear_libraries(&voice);
        let service = Arc::new(Service::new(
            shared.clone(),
            voice.clone(),
            Arc::downgrade(job),
            crashes.clone(),
            DUMP_LIMIT,
        ));
        let uptime = Arc::new(Uptime::default());
        let worker = Worker::start("dump server", {
            let (path, uptime, voice) = (path.clone(), uptime.clone(), voice.clone());
            move |stop| serve(server, &path, &service, &voice, &uptime, stop)
        })
        .map_err(|error| failed(Failure::new("CreateThread", &error)))?;
        voice.log(
            Level::Info,
            "crash.channelReady",
            "The dump server listens.",
            json!({"path": path, "bytes": bytes, "limit": SOCKET_PATH_MAX_BYTES}),
            None,
        );
        Ok(Self {
            path,
            uptime,
            voice,
            worker,
        })
    }

    /// The path of the socket for a child that starts now, unless the server cannot come back at the moment.
    pub fn socket(&self) -> Option<&str> {
        (!self.uptime.is_blocked()).then_some(&self.path)
    }

    pub fn uptime(&self) -> Arc<Uptime> {
        self.uptime.clone()
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        if !self.worker.stop(STOP_LIMIT) {
            self.voice.log(
                Level::Warn,
                "crash.channelStopped",
                "The dump server did not end in time and is left behind.",
                json!({
                    "detail": format!("it runs on after {} ms", STOP_LIMIT.as_millis()),
                    "repeats": 1,
                }),
                None,
            );
        }
        self.voice.close();
    }
}

/// The pauses before the new servers.
#[derive(Default)]
struct Backoff(Duration);

impl Backoff {
    /// The pause after a server that lasted this long.
    fn after(&mut self, lasted: Duration) -> Duration {
        let delay = if lasted < STEADY {
            self.0
        } else {
            Duration::ZERO
        };
        self.0 = (delay * 2).clamp(RESTART_DELAY_MIN, RESTART_DELAY_MAX);
        delay
    }
}

/// Runs one server after the other. A server ends by an error of the socket or by a message that minidumper cannot
/// read, and all its connections end with it. The clients try again for a short time.
fn serve(
    mut server: Server,
    path: &str,
    service: &Arc<Service>,
    voice: &Voice,
    uptime: &Uptime,
    stop: &AtomicBool,
) {
    let mut ends = Repeats::default();
    let mut backoff = Backoff::default();
    loop {
        let begun = Instant::now();
        let handler = Box::new(Handler(service.clone()));
        // No limit for a silent client: the connection that waits for a crash is silent as long as its process lives.
        let ended = catch_unwind(AssertUnwindSafe(|| server.run(handler, stop, None)));
        uptime.lost(Instant::now());
        if stop.load(Ordering::Acquire) {
            return;
        }
        // The old server deletes the file of the socket, so it goes before the new one makes it again.
        drop(server);
        service.reset();
        let mut delay = backoff.after(begun.elapsed());
        let detail = match ended {
            Ok(Ok(())) => "it ended without a reason".into(),
            Ok(Err(error)) => Failure::new("", &error).detail,
            Err(_) => "it panicked".into(),
        };
        let mut stopped = |detail: &str| {
            let repeats = ends.next(Instant::now());
            if let Some(repeats) = repeats {
                voice.log(
                    Level::Warn,
                    "crash.channelStopped",
                    "The dump server ended and is started again.",
                    json!({"detail": detail, "repeats": repeats}),
                    None,
                );
            }
            repeats.is_some()
        };
        let mut said = stopped(&detail);
        let mut attempts = 0_u64;
        server = loop {
            pause(delay, stop);
            if stop.load(Ordering::Acquire) {
                return;
            }
            attempts += 1;
            match Server::with_name(SocketName::path(path)) {
                Ok(server) => break server,
                Err(error) => {
                    uptime.blocked();
                    said |= stopped(&Failure::new("", &error).detail);
                    delay = backoff.after(Duration::ZERO);
                }
            }
        };
        uptime.back(Instant::now());
        if said {
            voice.log(
                Level::Info,
                "crash.channelRestarted",
                "The dump server listens again.",
                json!({"attempts": attempts}),
                None,
            );
        }
    }
}

fn channel_failed(call: &str, os_error: u32, detail: impl Into<String>) -> ErrorObject {
    error(
        ErrorCode::CrashChannelFailed,
        json!({"call": call, "os_error": os_error}),
        detail,
    )
}

/// The path of the socket of this run. Winsock does not take the prefix of an extended drive path.
fn socket_path(temp: &Path, run: &RunId) -> Result<String, ErrorObject> {
    let name = format!("c-{}.sock", &run.as_str()[..8]);
    let path = plain(temp).join(name);
    let bytes = path.as_os_str().len();
    if bytes > SOCKET_PATH_MAX_BYTES {
        return Err(error(
            ErrorCode::CrashChannelPathTooLong,
            json!({"path": path, "bytes": bytes, "limit": SOCKET_PATH_MAX_BYTES}),
            "The path of the socket is too long.",
        ));
    }
    path.into_os_string().into_string().map_err(|_| {
        channel_failed(
            "bind",
            WSAEINVAL as u32,
            "the path of the socket is not Unicode",
        )
    })
}

fn plain(path: &Path) -> &Path {
    path.to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
        .map_or(path, Path::new)
}

/// Removes the sockets that guardians left behind that did not end in order, and returns the paths at which one still
/// listens, or may do so.
pub fn clear_sockets(temp: &Path, shared: &Shared) -> Vec<String> {
    let stays = |path: &Path, failure: Failure| {
        shared.log(
            Level::Warn,
            "crash.socketStays",
            "What an earlier run left of its dump server could not be checked or removed.",
            json!({"path": path, "detail": failure.to_string()}),
            None,
        );
    };
    let mut live = Vec::new();
    let mut is_dead = |path: &PathBuf| {
        match Connection::probe(path.as_os_str()) {
            Probe::Refused => return true,
            Probe::Live => shared.log(
                Level::Warn,
                "crash.liveSocket",
                "Another guardian uses the same data folder.",
                json!({"file": path.file_name().map(OsStr::to_string_lossy)}),
                None,
            ),
            // Neither ours to use nor known to be dead.
            Probe::Other(error) => {
                let error = io::Error::from_raw_os_error(error);
                stays(path, Failure::new("connect", &error));
            }
        }
        live.push(path.to_string_lossy().into_owned());
        false
    };
    let entries = fs::read_dir(plain(temp))
        .map_err(|error| stays(temp, Failure::new("FindFirstFileW", &error)));
    let mut left: Vec<_> = entries
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(is_socket_name))
        .map(|entry| entry.path())
        .filter(&mut is_dead)
        .collect();
    if !left.is_empty() {
        thread::sleep(SECOND_LOOK);
        left.retain(is_dead);
        for path in left {
            if let Err(error) = fs::remove_file(&path) {
                stays(&path, Failure::new("DeleteFileW", &error));
            }
        }
    }
    live
}

fn is_socket_name(name: &str) -> bool {
    name.strip_prefix("c-")
        .and_then(|name| name.strip_suffix(".sock"))
        .is_some_and(|run| {
            run.len() == 8
                && run
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

#[cfg(test)]
pub mod tests;
