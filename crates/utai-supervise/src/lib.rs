// SPDX-License-Identifier: GPL-3.0-or-later
//! Handle-based Windows process supervision. The job handle never leaves its owner.
pub mod environment;
mod exit;
mod output;
mod process;
pub mod quoting;
mod snapshot;
mod watch;
pub use exit::{
    FAST_FAIL, RUST_PANIC_EXIT, classify, exit_code_name, exit_code_text, is_crash, never_started,
};
pub use output::{DRAIN_GRACE, LAST_LINES, MAX_EVENT_BYTES, MAX_LINE_BYTES};
pub use process::{
    Child, EndFailure, EndReport, ErrorModes, GIVEN_UP, Job, Member, MemberSkip, MemberSnapshot,
    Process, RepairedErrorMode, Spawn, Suspended, TargetError,
};
pub use snapshot::{
    DumpChoice, DumpError, DumpKind, DumpReason, DumpSource, LIVE_DUMP_FROM_BYTES,
    SNAPSHOT_RESERVE_BYTES,
};
use std::{fmt, io};
pub use watch::{Beat, LATE, Stopped, Verdict, Watch};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub call: &'static str,
    pub os_error: u32,
    pub cleanup: Vec<Error>,
}
pub type Result<T> = std::result::Result<T, Error>;
impl Error {
    pub(crate) fn last(call: &'static str) -> Self {
        Self::io(call, io::Error::last_os_error())
    }
    pub(crate) fn io(call: &'static str, error: io::Error) -> Self {
        Self {
            call,
            os_error: error.raw_os_error().unwrap_or(0) as u32,
            cleanup: vec![],
        }
    }
    pub(crate) fn invalid(call: &'static str) -> Self {
        Self {
            call,
            os_error: 87,
            cleanup: vec![],
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}: Win32 {}", self.call, self.os_error)?;
        for error in &self.cleanup {
            write!(out, "; cleanup {error}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Error {}
