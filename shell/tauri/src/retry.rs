// SPDX-License-Identifier: GPL-3.0-or-later
//! The first start of the web engine. WebView2 gives up by itself when its processes need too long, however long the
//! shell would wait. A slow disk is no reason to end the program, and the next try finds more of the files in memory, so
//! the shell then tries again.
use crate::pins::Refusal;
use serde_json::{Value, json};
use std::time::Instant;
use windows::Win32::Foundation::ERROR_TIMEOUT;
use windows::core::HRESULT;

const SLOW: HRESULT = HRESULT::from_win32(ERROR_TIMEOUT.0);

/// Why there is no engine or no window.
pub struct Failure {
    pub refusal: Refusal,
    /// The answer of WebView2, if it was WebView2 that failed.
    code: Option<HRESULT>,
}
impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        Self {
            refusal,
            code: None,
        }
    }
}
impl From<Failure> for Refusal {
    fn from(failure: Failure) -> Self {
        failure.refusal
    }
}
impl Failure {
    /// The environment was not made.
    pub fn engine(error: &windows::core::Error, refusal: Refusal) -> Self {
        Self {
            refusal,
            code: Some(error.code()),
        }
    }
    /// The window was not made, and that includes its view.
    pub fn window(error: &tauri::Error, refusal: Refusal) -> Self {
        Self {
            refusal,
            code: answer(error),
        }
    }
}

/// What WebView2 answered when Tauri asked it for the view of a window.
fn answer(error: &tauri::Error) -> Option<HRESULT> {
    let tauri::Error::Runtime(tauri_runtime::Error::CreateWebview(error)) = error else {
        return None;
    };
    match error.downcast_ref()? {
        wry::Error::WebView2Error(webview2_com::Error::WindowsError(error)) => Some(error.code()),
        _ => None,
    }
}

/// The parts of the first start, so that the tests need no web engine; views.rs has the real ones.
pub trait FirstStart {
    /// Makes an engine and opens the main window on it. The tries are numbered from 1.
    fn open(&mut self, number: u32) -> Result<(), Failure>;
    /// Takes away what a try that failed has left. The next one makes an engine of its own and must meet nothing of it.
    fn clean_up(&mut self);
    /// Logs a try after which comes another one.
    fn log(&mut self, event: &str, fields: Value);
}

/// Makes one try after the other until one has opened the main window or has failed for a reason that stays.
///
/// There is no limit, because no time is too long for a slow disk. The messages of this thread are served during a try,
/// and with them the heartbeats.
pub fn until_open(first: &mut impl FirstStart) -> Result<(), Refusal> {
    let mut number = 1;
    loop {
        let begun = Instant::now();
        let Err(failure) = first.open(number) else {
            return Ok(());
        };
        let took = begun.elapsed().as_millis() as u64;
        first.clean_up();
        if failure.code != Some(SLOW) {
            return Err(failure.refusal);
        }
        let error = failure.refusal.error.english_detail;
        let fields = json!({"attempt": number, "tookMs": took, "error": error});
        first.log("shell.engineSlow", fields);
        number += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_FAIL, ERROR_ACCESS_DENIED};
    use windows::core::Error;

    /// As Tauri gives the error of a view.
    fn no_view(code: HRESULT) -> tauri::Error {
        let error = webview2_com::Error::WindowsError(code.into());
        let error = wry::Error::WebView2Error(error);
        tauri::Error::Runtime(tauri_runtime::Error::CreateWebview(Box::new(error)))
    }
    fn engine(code: HRESULT) -> Failure {
        Failure::engine(&Error::from(code), Refusal::window("the web engine"))
    }
    fn window(error: tauri::Error) -> Failure {
        Failure::window(&error, Refusal::window("window"))
    }
    fn view(code: HRESULT) -> Failure {
        window(no_view(code))
    }

    /// Fails in these ways, one after the other, and then opens the window. Writes down what it is asked to do.
    struct Planned {
        failures: std::vec::IntoIter<Failure>,
        seen: Vec<String>,
    }
    impl FirstStart for Planned {
        fn open(&mut self, number: u32) -> Result<(), Failure> {
            self.seen.push(format!("open {number}"));
            self.failures.next().map_or(Ok(()), Err)
        }
        fn clean_up(&mut self) {
            self.seen.push("clean up".into());
        }
        fn log(&mut self, event: &str, fields: Value) {
            assert!(fields["tookMs"].is_u64(), "{fields}");
            let (attempt, error) = (&fields["attempt"], &fields["error"]);
            self.seen.push(format!("{event} {attempt} {error}"));
        }
    }
    fn tried(failures: Vec<Failure>) -> (Result<(), Refusal>, Vec<String>) {
        let failures = failures.into_iter();
        let mut first = Planned {
            failures,
            seen: vec![],
        };
        (until_open(&mut first), first.seen)
    }

    #[test]
    fn a_start_that_the_engine_gave_up_is_tried_again_until_one_opens_the_window() {
        let (result, seen) = tried(vec![engine(SLOW), view(SLOW), view(SLOW)]);
        assert!(result.is_ok());
        let expected = [
            "open 1",
            "clean up",
            r#"shell.engineSlow 1 "the web engine""#,
            "open 2",
            "clean up",
            r#"shell.engineSlow 2 "window""#,
            "open 3",
            "clean up",
            r#"shell.engineSlow 3 "window""#,
            "open 4",
        ];
        assert_eq!(seen, expected);
    }

    #[test]
    fn any_other_failure_ends_the_start() {
        let denied = HRESULT::from_win32(ERROR_ACCESS_DENIED.0);
        for (name, failure) in [
            ("engine", engine(denied)),
            ("view", view(E_FAIL)),
            (
                "no window",
                window(tauri::Error::Runtime(tauri_runtime::Error::CreateWindow)),
            ),
            // The wrong engine, for example.
            ("check", Refusal::pin("module", "x").into()),
        ] {
            let expected = failure.refusal.error.clone();
            let (result, seen) = tried(vec![engine(SLOW), failure]);
            assert_eq!(result.unwrap_err().error, expected, "{name}");
            assert_eq!(seen[3..], ["open 2", "clean up"], "{name}");
        }
    }
}
