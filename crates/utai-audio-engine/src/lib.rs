// SPDX-License-Identifier: GPL-3.0-or-later
//! Native graph rendering, output and process control.
#[cfg(all(feature = "leak-samples", not(debug_assertions)))]
compile_error!(
    "The leak-samples control deliberately sends audio over IPC and must never be built for release."
);
mod away;
pub mod config;
mod control;
pub mod convert;
mod crash;
mod export;
#[cfg(feature = "leak-samples")]
mod leak;
mod links;
mod loader;
mod outcomes;
pub mod platform;
mod position;
pub mod project;
pub mod render;
pub mod rt;
mod runtime;
pub mod unwind;
pub use runtime::run;
