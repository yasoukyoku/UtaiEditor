// SPDX-License-Identifier: GPL-3.0-or-later
//! Windowless document and task owner.
pub mod config;
mod crash;
mod document;
mod exports;
mod journal;
mod line;
mod links;
mod logs;
pub mod platform;
mod records;
mod runtime;
mod settings;
mod takeover;
pub use runtime::run;

// The tests in this crate use the same peers as the tests of the program (tests/support/peers.rs).
#[cfg(test)]
extern crate self as utai_core;
