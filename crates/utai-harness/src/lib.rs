// SPDX-License-Identifier: GPL-3.0-or-later
//! Test-only harness that drives the real processes from outside.
#![deny(clippy::undocumented_unsafe_blocks)]

pub mod audit;
#[cfg(windows)]
pub mod client;
#[cfg(windows)]
pub mod end;
pub mod error;
pub mod finding;
pub mod logs;
#[cfg(windows)]
pub mod members;
pub mod plan;
#[cfg(windows)]
pub mod process;
#[cfg(windows)]
pub mod run;
#[cfg(windows)]
pub mod smoke;
pub mod verdict;
pub mod wav;

pub use error::{Deadline, Error, HANG, Result};
