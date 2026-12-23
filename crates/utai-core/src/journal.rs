// SPDX-License-Identifier: GPL-3.0-or-later
//! The command journal: every change of the document in one file, from which the next core makes the document again
//! (docs/dev/core.md, "The command journal").
mod format;
// Core does not use it yet.
#[cfg(test)]
mod mark;
mod store;
mod thread;

pub(crate) use format::{Group, entry};
pub(crate) use store::{Files, Store};
pub(crate) use thread::{Answer, Fault, Job, Outcome, Refused, start};

#[cfg(test)]
pub(crate) mod tests;
