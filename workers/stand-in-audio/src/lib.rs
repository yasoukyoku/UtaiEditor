//! A stand-in for the audio process, for tests and hand runs only.
// SPDX-License-Identifier: GPL-3.0-or-later
//! Test-only audio process with no device or decoder.
use std::time::Duration;
use utai_ipc::RunId;
use utai_protocol::constants::*;

mod server;
pub use server::{Handle, Options, Received, hello, start};

pub const DEFAULT_EXPORT_STEPS: u64 = 4;
pub const DEFAULT_EXPORT_STEP_MS: u64 = 100;

pub struct Config {
    pub run: RunId,
    pub steps: u64,
    pub interval: Duration,
}

impl Config {
    pub fn read() -> Result<Self, String> {
        let run =
            RunId::parse(&std::env::var("UTAI_RUN_ID").map_err(|_| "UTAI_RUN_ID is required")?)
                .map_err(|_| "UTAI_RUN_ID is invalid")?;
        let pipe = std::env::var("UTAI_PIPE_AUDIO").map_err(|_| "UTAI_PIPE_AUDIO is required")?;
        if pipe != format!("{PIPE_PREFIX}{run}-{PIPE_AUDIO_SUFFIX}") {
            return Err("UTAI_PIPE_AUDIO does not match UTAI_RUN_ID".into());
        }
        let (mut steps, mut interval) = (None, None);
        let mut args = std::env::args_os().skip(1);
        while let Some(flag) = args.next() {
            let flag = flag
                .into_string()
                .map_err(|_| "option is not valid Unicode")?;
            let value: u64 = args
                .next()
                .ok_or("option needs a value")?
                .into_string()
                .map_err(|_| "option value is not valid Unicode")?
                .parse()
                .map_err(|_| "option needs an unsigned integer")?;
            match flag.as_str() {
                "--export-steps" if steps.is_none() && value > 0 => steps = Some(value),
                "--export-step-ms" if interval.is_none() => interval = Some(value),
                _ => return Err("unknown, repeated or invalid option".into()),
            }
        }
        let interval = Duration::from_millis(interval.unwrap_or(DEFAULT_EXPORT_STEP_MS));
        std::time::Instant::now()
            .checked_add(interval)
            .ok_or("export interval is too large")?;
        Ok(Self {
            run,
            steps: steps.unwrap_or(DEFAULT_EXPORT_STEPS),
            interval,
        })
    }
}
