// SPDX-License-Identifier: GPL-3.0-or-later
//! The core process.
#![windows_subsystem = "windows"]

fn main() {
    let config = utai_core::config::Config::read().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(1);
    });
    std::process::exit(utai_core::run(config));
}
