// SPDX-License-Identifier: GPL-3.0-or-later
//! What asked for a dump, and why one is missing.

/// What asked the guardian for a dump.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// The crash callback of a dying process.
    CrashHandler,
    /// The panic hook. The process may live on.
    PanicHook,
}

impl Trigger {
    pub const ALL: [Self; 2] = [Self::CrashHandler, Self::PanicHook];

    /// The number in an announcement.
    pub const fn code(self) -> u32 {
        match self {
            Self::CrashHandler => 1,
            Self::PanicHook => 2,
        }
    }

    pub fn from_code(code: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|trigger| trigger.code() == code)
    }

    /// The name in the contract's `DumpTrigger`, which also names the hang watchdog; that one sends no announcement.
    pub const fn name(self) -> &'static str {
        match self {
            Self::CrashHandler => "crashHandler",
            Self::PanicHook => "panicHook",
        }
    }
}

/// Why a crash has no dump.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DumpAbsence {
    /// The run had no dump server, or the server was down.
    NoChannel,
    /// The server was up and the process sent no request, for example because it ended with a fast-fail, which runs no
    /// code in the process.
    NotRequested,
    /// The server refused the request.
    Refused,
    /// The process ended before its dump was finished. The dump of a process that hangs was stopped: by its limit, by the
    /// end of the process, or for a process that asked for its own dump.
    Interrupted,
    /// Windows could not write the dump.
    WriteFailed,
    /// The program never started: the loader ended it, for example because a DLL was missing or refused to load.
    NotStarted,
}

impl DumpAbsence {
    pub const ALL: [Self; 6] = [
        Self::NoChannel,
        Self::NotRequested,
        Self::Refused,
        Self::Interrupted,
        Self::WriteFailed,
        Self::NotStarted,
    ];

    /// The name in the contract's `DumpAbsence`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::NoChannel => "noChannel",
            Self::NotRequested => "notRequested",
            Self::Refused => "refused",
            Self::Interrupted => "interrupted",
            Self::WriteFailed => "writeFailed",
            Self::NotStarted => "notStarted",
        }
    }
}
