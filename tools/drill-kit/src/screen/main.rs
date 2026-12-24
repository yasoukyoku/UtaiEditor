// SPDX-License-Identifier: GPL-3.0-or-later
//! `shell-screen`: the checks that need the shown desktop of a test machine, such as keys for an input method. It is a
//! program of its own, so that `slice-e2e` can never send a key (docs/dev/drill-kit.md).
mod alt;
mod capture;
mod compose;
mod display;
mod facts;
mod frames;
mod guard;
mod ime;
mod keys;
mod methods;
mod page;
mod picture;
mod sounds;
mod typing;
mod window;

use methods::Language;
use serde_json::{Value, json};
use std::{ffi::OsString, fmt, panic};
use windows_sys::Win32::{
    Foundation::GetLastError,
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
};

const USAGE: &str = "arguments: facts [--pid PID], compose --machine NAME --language ja|zh, ime --machine NAME --app-root ROOT --shell tauri|electron --language ja|zh [--trial|--control], alt --machine NAME --app-root ROOT --shell tauri|electron or picture --app-root ROOT --card VENDOR:DEVICE --rounds NUMBER (--i-was-told-to YYYY-MM-DD|--rehearsal --machine NAME) is required";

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

/// The values behind these names, in the order of the names. Each name must be there once, and nothing else.
fn named<'a, const N: usize>(arguments: &[&'a str], names: [&str; N]) -> Option<[&'a str; N]> {
    let (pairs, rest) = arguments.as_chunks::<2>();
    if !rest.is_empty() || pairs.len() != N {
        return None;
    }
    let mut values = [""; N];
    for (value, name) in values.iter_mut().zip(names) {
        // As many pairs as names, and one for each name: so none is there twice.
        *value = pairs.iter().find(|pair| pair[0] == name)?[1];
    }
    Some(values)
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
        ["alt", ref rest @ ..] => match alt::Order::parse(rest) {
            Some(order) => alt::run(order, print),
            None => (Verdict::CouldNotBegin, USAGE.into()),
        },
        ["picture", ref rest @ ..] => match picture::Order::parse(rest) {
            Some(order) => picture::run(order, print),
            None => (Verdict::CouldNotBegin, USAGE.into()),
        },
        _ => (Verdict::CouldNotBegin, USAGE.into()),
    }
}

fn main() {
    // SAFETY: Set before the first window of the program, and before it asks for the place of another one.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_values_are_all_there_and_none_twice() {
        let parse = |line: &str| {
            let words: Vec<_> = line.split_whitespace().collect();
            named(&words, ["--a", "--b"]).map(|values| values.map(str::to_string))
        };
        assert_eq!(parse("--b 2 --a 1"), Some(["1", "2"].map(String::from)));
        for wrong in [
            "",
            "--a 1",
            "--a 1 --b",
            "--a 1 --a 1",
            "--a 1 --b 2 --a 1",
            "--a 1 --c 2",
        ] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }
}
