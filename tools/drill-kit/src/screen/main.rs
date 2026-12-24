// SPDX-License-Identifier: GPL-3.0-or-later
//! `shell-screen`: the checks that need the shown desktop of a test machine, such as keys for an input method. It is a
//! program of its own, so that `slice-e2e` can never send a key (docs/dev/drill-kit.md).
mod compose;
mod facts;
mod guard;
mod ime;
mod keys;
mod methods;
mod page;
mod typing;
mod window;

use methods::Language;
use serde_json::{Value, json};
use std::{ffi::OsString, fmt, panic};
use windows_sys::Win32::Foundation::GetLastError;

const USAGE: &str = "arguments: facts [--pid PID], compose --machine NAME --language ja|zh or ime --machine NAME --app-root ROOT --shell tauri|electron --language ja|zh [--trial|--control] is required";

/// A call of Windows that failed, with its Win32 error or its HRESULT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub call: &'static str,
    pub number: u32,
}
impl Failure {
    /// Reads the error of the call that this thread has just made.
    pub fn last(call: &'static str) -> Self {
        Self {
            call,
            // SAFETY: Reads a value of this thread.
            number: unsafe { GetLastError() },
        }
    }
}
impl fmt::Display for Failure {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.number {
            number @ 0..=0xFFFF => write!(output, "{}: {number}", self.call),
            number => write!(output, "{}: 0x{number:08X}", self.call),
        }
    }
}

/// The text in a buffer up to its first zero.
pub fn text(buffer: &[u16]) -> String {
    String::from_utf16_lossy(buffer.split(|unit| *unit == 0).next().unwrap_or(&[]))
}

/// How a command ends. The numbers are the exit codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass = 0,
    Finding = 1,
    CouldNotBegin = 3,
    CouldNotJudge = 4,
}

/// The verdict with one sentence that says why.
pub type End = (Verdict, String);

fn run(arguments: &[OsString], print: &mut dyn FnMut(Value)) -> End {
    // An argument that is not Unicode is a wrong one. It is not repeated, because it can hold the name of a machine.
    let unicode: Option<Vec<_>> = arguments.iter().map(|it| it.to_str()).collect();
    let Some(arguments) = unicode else {
        return (Verdict::CouldNotBegin, USAGE.into());
    };
    match arguments[..] {
        ["facts"] => facts::run(None, print),
        ["facts", "--pid", pid] => match pid.parse() {
            Ok(pid) => facts::run(Some(pid), print),
            Err(_) => (Verdict::CouldNotBegin, USAGE.into()),
        },
        ["compose", "--machine", machine, "--language", language]
        | ["compose", "--language", language, "--machine", machine] => {
            match Language::parse(language) {
                Some(language) => compose::run(machine, language, print),
                None => (Verdict::CouldNotBegin, USAGE.into()),
            }
        }
        ["ime", ref rest @ ..] => match ime::Order::parse(rest) {
            Some(order) => ime::run(order, print),
            None => (Verdict::CouldNotBegin, USAGE.into()),
        },
        _ => (Verdict::CouldNotBegin, USAGE.into()),
    }
}

fn main() {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    // A panic unwinds, so a key that is down comes up before the program ends.
    let (verdict, mut reason) =
        panic::catch_unwind(|| run(&arguments, &mut |line| println!("{line}")))
            .unwrap_or_else(|_| (Verdict::CouldNotJudge, "the program panicked".into()));
    if let Some(key) = keys::stuck() {
        reason += &format!("; the key 0x{key:02X} is still down");
    }
    println!(
        "{}",
        json!({"verdict": format!("{verdict:?}"), "exitCode": verdict as i32, "reason": reason})
    );
    std::process::exit(verdict as i32);
}
