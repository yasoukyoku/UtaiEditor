// SPDX-License-Identifier: GPL-3.0-or-later
//! Windowless document and task owner.
pub mod config;
mod crash;
// Core does not use it yet. This way the lints still find what no test needs, and the program has nothing of it.
#[cfg(test)]
mod journal;
mod links;
mod logs;
pub mod platform;
mod runtime;
mod settings;
pub use runtime::run;
