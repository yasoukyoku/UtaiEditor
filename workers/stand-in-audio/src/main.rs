// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs the stand-in audio process.
#![windows_subsystem = "windows"]

fn main() {
    let config = utai_stand_in_audio::Config::read().unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(2);
    });
    let _server = utai_stand_in_audio::start(
        config.run,
        utai_stand_in_audio::Options {
            export_steps: config.steps,
            export_interval: config.interval,
            ..Default::default()
        },
    )
    .unwrap_or_else(|error| {
        eprintln!("{}", error.english_detail);
        std::process::exit(1);
    });
    loop {
        std::thread::park();
    }
}
