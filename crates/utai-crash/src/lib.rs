// SPDX-License-Identifier: GPL-3.0-or-later
//! Crash capture inside each Rust process of ours (docs/dev/crash-capture.md).
//!
//! [`start`] is the first call in `main`. It sets the error mode, attaches the callback that runs in a crash and connects
//! to the guardian's dump server. A crash then asks the server for a dump and waits for it. [`report_panics`] does the
//! same for a panic, which [`recoverable`] can except.
//!
//! [`shutdown`] is the other thing that a process of ours says to Windows at its start: when to end it at a sign-out.
//!
//! This crate writes no log: every program has its own. [`start`] gives a report to write there, and the panic hook hands
//! over its events.
#![deny(clippy::undocumented_unsafe_blocks)]
#![cfg_attr(
    not(test),
    deny(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )
)]

mod channel;
mod connection;
mod handler;
mod panics;
pub mod shutdown;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

pub use channel::DUMP_WAIT_MS;
pub use connection::{Connection, DumpOutcome, Probe};
pub use panics::{
    AfterPanic, DumpPlan, PanicEvent, recoverable, report_cleaned_panics, report_panics,
};

use serde_json::{Value, json};
use std::{env, ffi::OsString};
use utai_crash_format::SOCKET_PATH_MAX_BYTES;
use utai_errors::ErrorCode;
use windows_sys::Win32::{
    Networking::WinSock::WSAEINVAL,
    System::Diagnostics::Debug::{
        GetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX,
        SetErrorMode,
    },
};

/// The path of the dump server's socket. The guardian sets the variable while the server is there.
pub const SOCKET_VARIABLE: &str = "UTAI_CRASH_SOCKET";
/// The error mode of every process of ours, 0x8003: no dialog for a missing disk or file, and no Windows Error Reporting
/// for a crash (ADR-0027 item 1).
pub const ERROR_MODE: u32 = SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX;

/// What a process brings to [`start`].
#[derive(Clone, Debug)]
pub struct Start {
    /// The path of the dump server's socket. `None`: this process has no server.
    pub socket: Option<OsString>,
}

impl Start {
    /// What the guardian left in the environment.
    pub fn from_environment() -> Self {
        Self {
            socket: env::var_os(SOCKET_VARIABLE),
        }
    }
}

/// Prepares this process for a crash. Call it once, as the first statement of `main`.
///
/// It never fails: a process without crash capture is better than none, so the report says what did not work.
pub fn start(options: Start) -> StartReport {
    // A whole value, not added to what the parent handed down: every process of ours has the same mode.
    // SAFETY: The call has no conditions.
    let inherited_error_mode = unsafe { SetErrorMode(ERROR_MODE) };
    let handler = handler::attach();
    let channel = match &options.socket {
        Some(path) => handler::LINK.open(path),
        None => Channel::NotConfigured,
    };
    StartReport {
        inherited_error_mode,
        // SAFETY: The call has no conditions.
        error_mode: unsafe { GetErrorMode() },
        handler,
        channel,
    }
}

/// What [`start`] did, for the event `crash.capture`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartReport {
    /// The mode that the parent handed down.
    pub inherited_error_mode: u32,
    /// The mode that holds now.
    pub error_mode: u32,
    /// Whether the callback is attached, or why not.
    pub handler: Result<(), String>,
    pub channel: Channel,
}

impl StartReport {
    /// Whether everything that was asked for is there. If not, the event is a warning.
    pub fn complete(&self) -> bool {
        // Not `==`: Windows never takes SEM_NOALIGNMENTFAULTEXCEPT (0x4) away from a process that inherited it.
        self.error_mode & ERROR_MODE == ERROR_MODE
            && self.handler.is_ok()
            && matches!(self.channel, Channel::Connected | Channel::NotConfigured)
    }

    /// Whether a crash would leave a dump, as far as can be told now.
    pub fn leaves_dumps(&self) -> bool {
        self.handler.is_ok() && self.channel == Channel::Connected
    }

    /// The fields of the event, with the same names in every process.
    pub fn fields(&self) -> Value {
        json!({
            "inheritedErrorMode": hex(self.inherited_error_mode),
            "errorMode": hex(self.error_mode),
            "handler": match &self.handler {
                Ok(()) => json!({"state": "attached"}),
                Err(detail) => json!({"state": "failed", "detail": detail}),
            },
            "channel": self.channel.fields(),
            "leavesDumps": self.leaves_dumps(),
        })
    }
}

/// The way to the dump server at the start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    Connected,
    /// The process was given no path.
    NotConfigured,
    /// The path cannot name the socket: longer than `SOCKET_PATH_MAX_BYTES`, empty, not Unicode or with a NUL.
    BadPath {
        path: String,
        bytes: usize,
    },
    /// Nobody answered, or Winsock failed. A crash tries again.
    Refused {
        call: &'static str,
        os_error: i32,
    },
}

impl Channel {
    /// Why the process has no connection to the server that it was given, as a code with its parameters. `None` when
    /// nothing is missing. It belongs to the event `crash.channelFailed`.
    pub fn error(&self) -> Option<(ErrorCode, Value)> {
        let failed = |call: &str, os_error: i32| {
            let params = json!({"call": call, "os_error": os_error});
            Some((ErrorCode::CrashChannelFailed, params))
        };
        match self {
            Self::Connected | Self::NotConfigured => None,
            Self::BadPath { path, bytes } if *bytes > SOCKET_PATH_MAX_BYTES => Some((
                ErrorCode::CrashChannelPathTooLong,
                json!({"path": path, "bytes": bytes, "limit": SOCKET_PATH_MAX_BYTES}),
            )),
            // Nobody asked Winsock. The answer is that of `Connection::connect` for such a path.
            Self::BadPath { .. } => failed("connect", WSAEINVAL),
            Self::Refused { call, os_error } => failed(call, *os_error),
        }
    }

    fn fields(&self) -> Value {
        match self {
            Self::Connected => json!({"state": "connected"}),
            Self::NotConfigured => json!({"state": "notConfigured"}),
            Self::BadPath { bytes, .. } => {
                json!({"state": "badPath", "bytes": bytes, "limit": SOCKET_PATH_MAX_BYTES})
            }
            Self::Refused { os_error, .. } => json!({"state": "refused", "osError": os_error}),
        }
    }
}

fn hex(number: u32) -> String {
    format!("0x{number:X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report() -> StartReport {
        StartReport {
            inherited_error_mode: 0x8001,
            error_mode: 0x8003,
            handler: Ok(()),
            channel: Channel::Connected,
        }
    }

    fn bad_path(bytes: usize) -> Channel {
        Channel::BadPath {
            path: "x".repeat(bytes),
            bytes,
        }
    }

    const REFUSED: Channel = Channel::Refused {
        call: "socket",
        os_error: 10047,
    };

    #[test]
    fn report_has_the_fields_of_the_event() {
        assert_eq!(
            report().fields(),
            json!({
                "inheritedErrorMode": "0x8001",
                "errorMode": "0x8003",
                "handler": {"state": "attached"},
                "channel": {"state": "connected"},
                "leavesDumps": true,
            })
        );
        let failed = StartReport {
            handler: Err("why".into()),
            channel: bad_path(108),
            ..report()
        };
        assert_eq!(
            failed.fields(),
            json!({
                "inheritedErrorMode": "0x8001",
                "errorMode": "0x8003",
                "handler": {"state": "failed", "detail": "why"},
                "channel": {"state": "badPath", "bytes": 108, "limit": 107},
                "leavesDumps": false,
            })
        );
        assert_eq!(
            REFUSED.fields(),
            json!({"state": "refused", "osError": 10047})
        );
        assert_eq!(
            Channel::NotConfigured.fields(),
            json!({"state": "notConfigured"})
        );
    }

    #[test]
    fn a_server_that_was_given_and_is_not_there_is_an_error_of_the_table() {
        assert_eq!(Channel::Connected.error(), None);
        assert_eq!(Channel::NotConfigured.error(), None);
        let failed = |call: &str, os_error: i32| {
            let params = json!({"call": call, "os_error": os_error});
            (ErrorCode::CrashChannelFailed, params)
        };
        let too_long = json!({"path": "x".repeat(108), "bytes": 108, "limit": 107});
        for (channel, error) in [
            (REFUSED, failed("socket", 10047)),
            (bad_path(0), failed("connect", 10022)),
            (
                bad_path(108),
                (ErrorCode::CrashChannelPathTooLong, too_long),
            ),
        ] {
            assert_eq!(channel.error(), Some(error.clone()), "{channel:?}");
            let (code, params) = error;
            let params = params.as_object().unwrap();
            assert_eq!(params.len(), code.params().len());
            assert!(code.params().iter().all(|name| params.contains_key(*name)));
        }
    }

    #[test]
    fn only_something_that_was_asked_for_and_is_missing_makes_the_report_incomplete() {
        assert!(report().complete());
        assert!(report().leaves_dumps());
        let without_server = StartReport {
            channel: Channel::NotConfigured,
            ..report()
        };
        assert!(without_server.complete());
        assert!(!without_server.leaves_dumps());
        let with_a_mode_that_stays = StartReport {
            error_mode: 0x8007,
            ..report()
        };
        assert!(with_a_mode_that_stays.complete());
        let changes: [fn(&mut StartReport); 4] = [
            |report| report.error_mode = 0x8001,
            |report| report.handler = Err(String::new()),
            |report| report.channel = bad_path(0),
            |report| report.channel = REFUSED,
        ];
        for (index, change) in changes.into_iter().enumerate() {
            let mut report = report();
            change(&mut report);
            assert!(!report.complete(), "change {index}");
        }
    }

    #[test]
    fn a_crashed_process_is_gone_before_the_guardian_calls_it_hung() {
        assert!(u64::from(DUMP_WAIT_MS) < utai_protocol::constants::HEARTBEAT_TIMEOUT_MS);
    }
}
