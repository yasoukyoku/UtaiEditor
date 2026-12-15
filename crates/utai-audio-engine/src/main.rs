// SPDX-License-Identifier: GPL-3.0-or-later
//! The audio process.
#![windows_subsystem = "windows"]
fn main() {
    let config = utai_audio_engine::config::Config::read().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(1);
    });
    std::process::exit(utai_audio_engine::run(config));
}
