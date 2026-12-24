// SPDX-License-Identifier: GPL-3.0-or-later
//! The audio process.
#![windows_subsystem = "windows"]
use utai_crash::shutdown::{self, ShutdownLevel};

fn main() {
    // First, so that a crash from here on leaves a dump.
    let capture = utai_crash::start(utai_crash::Start::from_environment());
    let level = ShutdownLevel::set(shutdown::CORE_AND_AUDIO);
    let config = utai_audio_engine::config::Config::read().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(1);
    });
    std::process::exit(utai_audio_engine::run(config, &capture, level));
}
