// SPDX-License-Identifier: GPL-3.0-or-later
//! Windowless document and task owner.
pub mod config;
mod crash;
mod links;
pub mod platform;
mod runtime;
mod settings;
pub use runtime::run;
