// SPDX-License-Identifier: GPL-3.0-or-later
//! The first start of the web engine, which is tried again after two errors of WebView2.
//!
//! `ERROR_TIMEOUT`: WebView2 gives up by itself when its processes need too long, however long the shell would wait. A slow
//! disk is no reason to end the program, and the next try finds more of the files in memory.
//!
//! `ERROR_BUSY`: the browser processes ended before they had answered. They do so at once while another engine holds the
//! data folder, and the engine of the last run holds it for some seconds after the end of the program.
use crate::pins::Refusal;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_BUSY, ERROR_TIMEOUT};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT, TranslateMessage,
};
use windows::core::HRESULT;

const SLOW: HRESULT = HRESULT::from_win32(ERROR_TIMEOUT.0);
const BUSY: HRESULT = HRESULT::from_win32(ERROR_BUSY.0);
/// The time before the next try after `BUSY`, which comes at once. It doubles from the first to the last value.
const FIRST_PAUSE: Duration = Duration::from_millis(200);
const LAST_PAUSE: Duration = Duration::from_secs(1);
/// So many tries of a start may end with `BUSY` although nobody holds the data folder. The one who held it may just have
/// let it go; if it goes on, the processes of the engine end for another reason, and that one stays.
const BUSY_WITHOUT_HOLDER: u32 = 3;
/// So many may end with it while an engine holds the data folder. With the pauses that is more than a minute. An engine
/// that ends has let its folder go long before, so this one runs on, and no more tries would open the window.
const BUSY_WITH_HOLDER: u32 = 60;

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
    /// Whether an engine holds the data folder. After the cleaning up it is not one of this shell.
    fn is_held(&mut self) -> bool;
    /// Logs a try after which comes another one.
    fn log(&mut self, event: &str, fields: Value);
    /// Passes the time until the next try.
    fn wait(&mut self, pause: Duration);
}

/// Makes one try after the other until one has opened the main window or has failed for a reason that stays.
///
/// `SLOW` has no limit, because no time is too long for a slow disk. The messages of this thread are served during a try,
/// and with them the heartbeats.
pub fn until_open(first: &mut impl FirstStart) -> Result<(), Refusal> {
    let (mut number, mut pause) = (1, FIRST_PAUSE);
    let (mut without_holder, mut with_holder) = (0, 0);
    loop {
        let begun = Instant::now();
        let Err(failure) = first.open(number) else {
            return Ok(());
        };
        let took = begun.elapsed().as_millis() as u64;
        first.clean_up();
        let mut refusal = failure.refusal;
        let error = &refusal.error.english_detail;
        let mut fields = json!({"attempt": number, "tookMs": took, "error": error});
        match failure.code {
            Some(SLOW) => first.log("shell.engineSlow", fields),
            Some(BUSY) => {
                let is_held = first.is_held();
                if is_held {
                    with_holder += 1;
                } else {
                    without_holder += 1;
                }
                if with_holder > BUSY_WITH_HOLDER {
                    refusal.error.english_detail =
                        format!("another web engine holds the data folder: {error}");
                    return Err(refusal);
                }
                if without_holder > BUSY_WITHOUT_HOLDER {
                    return Err(refusal);
                }
                fields["dataFolderHeld"] = json!(is_held);
                first.log("shell.engineBusy", fields);
                first.wait(pause);
                pause = LAST_PAUSE.min(2 * pause);
            }
            _ => return Err(refusal),
        }
        number += 1;
    }
}

/// Waits this long. The messages of this thread are served meanwhile, and with them the heartbeats.
pub fn wait(duration: Duration) {
    let until = Instant::now() + duration;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        // SAFETY: the message outlives the calls; it was made for a window or a timer of this thread.
        unsafe {
            let limit_ms = left.as_millis() as u32 + 1;
            MsgWaitForMultipleObjectsEx(None, limit_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut message = MSG::default();
            if PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if Instant::now() >= until {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use windows::Win32::Foundation::{E_FAIL, ERROR_ACCESS_DENIED, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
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

    /// Fails in these ways, one after the other, and then opens the window. The second value of each says whether the data
    /// folder is held then. Writes down what it is asked to do.
    struct Planned {
        failures: std::vec::IntoIter<(Failure, bool)>,
        is_held: bool,
        seen: Vec<String>,
    }
    impl FirstStart for Planned {
        fn open(&mut self, number: u32) -> Result<(), Failure> {
            self.seen.push(format!("open {number}"));
            let Some((failure, is_held)) = self.failures.next() else {
                return Ok(());
            };
            self.is_held = is_held;
            Err(failure)
        }
        fn clean_up(&mut self) {
            self.seen.push("clean up".into());
        }
        fn is_held(&mut self) -> bool {
            // An engine of this shell would be taken for another one.
            assert_eq!(self.seen.last().unwrap(), "clean up");
            self.is_held
        }
        fn log(&mut self, event: &str, fields: Value) {
            assert!(fields["tookMs"].is_u64(), "{fields}");
            let (attempt, error) = (&fields["attempt"], &fields["error"]);
            let held = fields.get("dataFolderHeld");
            let held = held.map_or(String::new(), |held| format!(" held {held}"));
            self.seen.push(format!("{event} {attempt} {error}{held}"));
        }
        fn wait(&mut self, pause: Duration) {
            self.seen.push(format!("wait {}", pause.as_millis()));
        }
    }
    fn tried(failures: Vec<(Failure, bool)>) -> (Result<(), Refusal>, Vec<String>) {
        let mut first = Planned {
            failures: failures.into_iter(),
            is_held: false,
            seen: vec![],
        };
        (until_open(&mut first), first.seen)
    }
    /// How many tries were made, and the pauses between them in milliseconds.
    fn tries_and_pauses(seen: &[String]) -> (usize, Vec<u64>) {
        let tries = seen.iter().filter(|each| each.starts_with("open "));
        let pauses = seen.iter().filter_map(|each| each.strip_prefix("wait "));
        (
            tries.count(),
            pauses.map(|ms| ms.parse().unwrap()).collect(),
        )
    }

    #[test]
    fn a_start_that_the_engine_gave_up_is_tried_again_at_once_until_one_opens_the_window() {
        let failures = [engine(SLOW), view(SLOW), view(SLOW)].map(|failure| (failure, false));
        let (result, seen) = tried(failures.into());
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
    fn while_another_engine_holds_the_data_folder_the_start_is_tried_again_after_a_pause() {
        let mut failures: Vec<_> = (0..6).map(|_| (view(BUSY), true)).collect();
        failures.insert(1, (view(SLOW), false));
        // It was let go between the failure and the look.
        failures.push((view(BUSY), false));
        let (result, seen) = tried(failures);
        assert!(result.is_ok());
        let expected = [
            "open 1",
            "clean up",
            r#"shell.engineBusy 1 "window" held true"#,
            "wait 200",
            "open 2",
            "clean up",
            r#"shell.engineSlow 2 "window""#,
            "open 3",
        ];
        assert_eq!(seen[..8], expected);
        let last = [
            r#"shell.engineBusy 8 "window" held false"#,
            "wait 1000",
            "open 9",
        ];
        assert_eq!(seen[seen.len() - 3..], last);
        let (tries, pauses) = tries_and_pauses(&seen);
        assert_eq!(tries, 9);
        assert_eq!(pauses, [200, 400, 800, 1000, 1000, 1000, 1000]);
    }

    #[test]
    fn a_data_folder_that_stays_held_ends_the_start_after_more_than_a_minute() {
        let (result, seen) = tried((0..100).map(|_| (view(BUSY), true)).collect());
        let detail = result.unwrap_err().error.english_detail;
        assert_eq!(detail, "another web engine holds the data folder: window");
        let (tries, pauses) = tries_and_pauses(&seen);
        // Each try takes some time too.
        assert_eq!((tries, pauses.iter().sum::<u64>()), (61, 58_400));
    }

    #[test]
    fn an_engine_that_ends_again_and_again_in_a_free_data_folder_ends_the_start() {
        // What comes between them does not begin the count again.
        let failures = vec![
            (view(BUSY), false),
            (view(BUSY), true),
            (view(BUSY), false),
            (view(SLOW), false),
            (view(BUSY), false),
            (engine(BUSY), false),
            (view(BUSY), false),
        ];
        let (result, seen) = tried(failures);
        assert_eq!(result.unwrap_err().error.english_detail, "the web engine");
        let (tries, pauses) = tries_and_pauses(&seen);
        assert_eq!((tries, pauses.len()), (6, 4));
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
            let (result, seen) = tried(vec![(engine(SLOW), false), (failure, true)]);
            assert_eq!(result.unwrap_err().error, expected, "{name}");
            assert_eq!(seen[3..], ["open 2", "clean up"], "{name}");
        }
    }

    #[test]
    fn timers_go_on_during_a_pause() {
        thread_local!(static TICKS: Cell<u32> = const { Cell::new(0) });
        unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
            TICKS.set(TICKS.get() + 1);
        }
        // SAFETY: a timer of this thread without a window, which ends below.
        let timer = unsafe { SetTimer(None, 0, 10, Some(tick)) };
        assert_ne!(timer, 0);
        // The timer is due then, however slow the machine is.
        std::thread::sleep(Duration::from_millis(50));
        let begun = Instant::now();
        wait(Duration::from_millis(100));
        assert!(begun.elapsed() >= Duration::from_millis(100));
        assert!(TICKS.get() > 0);
        // SAFETY: the timer from above.
        unsafe { KillTimer(None, timer) }.unwrap();
    }
}
