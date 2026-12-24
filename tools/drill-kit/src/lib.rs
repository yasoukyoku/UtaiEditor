// SPDX-License-Identifier: GPL-3.0-or-later
//! Test-only kit that judges the assembled application with its windows and its sound.

#[cfg(windows)]
pub mod app_case;
#[cfg(windows)]
pub mod app_judge;
#[cfg(windows)]
pub mod application;
#[cfg(windows)]
pub mod audio_ends;
#[cfg(windows)]
pub mod clock;
#[cfg(windows)]
pub mod crash;
pub mod desktop;
#[cfg(windows)]
pub mod driver;
pub mod dump;
#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod held;
#[cfg(windows)]
pub mod interface;
#[cfg(windows)]
pub mod launch;
#[cfg(windows)]
pub mod leave;
#[cfg(windows)]
pub mod matrix;
pub mod page_links;
pub mod processes;
pub mod readings;
pub mod recorder;
#[cfg(windows)]
pub mod sessions;
#[cfg(windows)]
pub mod shell_layout;
#[cfg(windows)]
pub mod silence;
pub mod sound;
#[cfg(windows)]
pub mod stacked;
pub mod watch;

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pass,
    Finding,
    CouldNotJudge,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub code: &'static str,
    pub status: Status,
    pub detail: String,
    pub numbers: serde_json::Value,
}

impl Check {
    pub fn new(code: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self {
            code,
            status,
            detail: detail.into(),
            numbers: serde_json::Value::Null,
        }
    }
}

/// How `slice-e2e engine` prints one check of a result: its result, its code and, when the check says where it
/// applies (the stacked case: round, order, wait and window; the crash case: window), that place.
pub fn check_line(check: &serde_json::Value) -> String {
    let mut line = format!(
        "{} {}",
        check["result"].as_str().unwrap_or("could not judge"),
        check["code"].as_str().unwrap_or("UNKNOWN")
    );
    if let Some(place) = check["where"].as_str() {
        line.push(' ');
        line.push_str(place);
    }
    line
}

/// How `slice-e2e engine` prints the findings of a result, and those that a clock case withholds.
pub fn finding_lines(result: &serde_json::Value) -> Vec<String> {
    let of = |findings: &serde_json::Value, how: &str| -> Vec<String> {
        let findings = findings.as_array().into_iter().flatten();
        let line = |finding: &serde_json::Value| {
            let code = finding["code"].as_str().unwrap_or("UNKNOWN");
            let detail = finding["detail"].as_str().unwrap_or("");
            format!("{how} {code} {detail}")
        };
        findings.map(line).collect()
    };
    let mut lines = of(&result["findings"], "finding");
    lines.extend(of(&result["withheld"]["findings"], "withheld finding"));
    lines
}

#[derive(Clone, Debug)]
pub struct Error {
    pub step: &'static str,
    pub expected: &'static str,
    pub limit_ms: u64,
    pub call: Option<&'static str>,
    pub number: Option<u32>,
}

impl Error {
    pub fn data(step: &'static str, expected: &'static str) -> Self {
        Self {
            step,
            expected,
            limit_ms: 0,
            call: None,
            number: None,
        }
    }
    pub fn os(step: &'static str, call: &'static str, number: u32) -> Self {
        Self {
            step,
            expected: "successful call",
            limit_ms: 0,
            call: Some(call),
            number: Some(number),
        }
    }
    pub fn timeout(step: &'static str, expected: &'static str, limit_ms: u64) -> Self {
        Self {
            step,
            expected,
            limit_ms,
            call: None,
            number: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            output,
            "{}: waiting for {}; limit {} ms",
            self.step, self.expected, self.limit_ms
        )?;
        if let (Some(call), Some(number)) = (self.call, self.number) {
            write!(output, "; {call}: OS {number}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Error {}
