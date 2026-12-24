// SPDX-License-Identifier: GPL-3.0-or-later
//! What the main thread does one after the other, and the steps of it that wait for the engine. WebView2 answers through
//! the message loop, so such a step runs a loop of its own, in which the other windows go on.
use crate::log;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, SetTimer, TIMERPROC, WM_QUIT,
};

/// The step that waits for the engine now.
#[derive(Clone, Copy)]
struct Step {
    /// The timer of its limit, or 0.
    timer: usize,
    given_up: bool,
}
thread_local! {
    static WAITING: RefCell<VecDeque<Box<dyn FnOnce()>>> = const { RefCell::new(VecDeque::new()) };
    static WORKS: Cell<bool> = const { Cell::new(false) };
    static STEP: Cell<Option<Step>> = const { Cell::new(None) };
}

/// Runs `f` on the main thread after the current event handler has returned, in the order of the calls and one after the
/// other. A timer calls it, and not Tauri: that hands out no event while a function that it has called still runs, so all
/// windows would stand still for as long as the engine needs for another one.
pub fn later(f: impl FnOnce() + 'static) {
    WAITING.with_borrow_mut(|waiting| waiting.push_back(Box::new(f)));
    set_timer(0, Some(run_next));
}
unsafe extern "system" fn run_next(_: HWND, _: u32, timer: usize, _: u32) {
    stop_timer(timer);
    // The work that waits for the engine handles this message too. What comes after it waits.
    if WORKS.replace(true) {
        return;
    }
    if let Some(next) = WAITING.with_borrow_mut(VecDeque::pop_front) {
        next();
    }
    WORKS.set(false);
    if !WAITING.with_borrow(VecDeque::is_empty) {
        set_timer(0, Some(run_next));
    }
}

/// Runs a step that waits for the engine. If one of the engine's processes ends at the wrong moment, the engine never says
/// that the step has failed, so the step is given up after `limit`, or by `give_up`. Its wait then fails. Returns whether
/// that was so; the step can have succeeded all the same.
pub fn step<T>(limit: Option<Duration>, run: impl FnOnce() -> T) -> (T, bool) {
    let timer = limit.map_or(0, |limit| set_timer(limit.as_millis() as u32, Some(late)));
    let given_up = false;
    STEP.set(Some(Step { timer, given_up }));
    let result = run();
    let given_up = STEP.take().is_some_and(|step| step.given_up);
    if timer != 0 {
        stop_timer(timer);
    }
    if given_up {
        // Windows hands the message out only when no other one waits, so the step can have ended before it came. Tauri's
        // loop would take it for the end of the program.
        let mut message = MSG::default();
        // SAFETY: a valid out pointer; the call takes nothing but this message.
        let _ = unsafe { PeekMessageW(&mut message, None, WM_QUIT, WM_QUIT, PM_REMOVE) };
    }
    (result, given_up)
}
/// Whether a step waits for the engine now.
pub fn is_waiting() -> bool {
    STEP.get().is_some()
}
/// Ends the wait of the step that waits for the engine, if there is one.
pub fn give_up() {
    if let Some(step) = STEP.get().filter(|step| !step.given_up) {
        STEP.set(Some(Step {
            given_up: true,
            ..step
        }));
        // SAFETY: no arguments that could be wrong. Each loop of the step ends with this message.
        unsafe { PostQuitMessage(0) };
    }
}
unsafe extern "system" fn late(_: HWND, _: u32, timer: usize, _: u32) {
    // The last message of a timer can come after its step.
    if STEP.get().is_some_and(|step| step.timer == timer) {
        give_up();
    }
}

fn set_timer(ms: u32, call: TIMERPROC) -> usize {
    // SAFETY: a timer of this thread without a window; `call` lives as long as the program.
    let timer = unsafe { SetTimer(None, 0, ms, call) };
    if timer == 0 {
        let error = log::english(&windows::core::Error::from_thread());
        log::event("shell.notPosted", json!({"error": error}));
    }
    timer
}
fn stop_timer(timer: usize) {
    // SAFETY: a timer of this thread. One that is gone already is no harm.
    let _ = unsafe { KillTimer(None, timer) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use webview2_com::wait_with_pump;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

    /// Waits as wry and WebView2 do, for an answer that `answer` sends or that never comes. A wait that nobody ends fails
    /// after half a minute.
    fn wait(answer: impl FnOnce(mpsc::Sender<()>)) -> bool {
        // SAFETY: no arguments.
        let thread = unsafe { GetCurrentThreadId() };
        let (over, watched) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if watched.recv_timeout(Duration::from_secs(30)) == Err(mpsc::RecvTimeoutError::Timeout)
            {
                // SAFETY: posts to a thread; nothing is lent.
                let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
        });
        let (sender, receiver) = mpsc::channel();
        let kept = sender.clone();
        answer(sender);
        let answered = wait_with_pump(receiver).is_ok();
        drop((over, kept));
        answered
    }
    /// Whether the next loop of this thread would end at once.
    fn a_loop_would_end() -> bool {
        let mut message = MSG::default();
        // SAFETY: a valid out pointer.
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            if message.message == WM_QUIT {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_step_without_an_answer_is_given_up_and_costs_nothing_else() {
        let short = Some(Duration::from_millis(50));
        assert_eq!(step(short, || wait(|_| {})), (false, true));
        assert!(!a_loop_would_end());
        // The next one has its own time.
        let answer = |sender: mpsc::Sender<()>| sender.send(()).unwrap();
        assert_eq!(step(short, || wait(answer)), (true, false));
        assert!(!a_loop_would_end());
    }

    #[test]
    fn a_step_that_succeeds_while_it_is_given_up_does_not_end_the_program() {
        let answer = |sender: mpsc::Sender<()>| {
            give_up();
            give_up();
            sender.send(()).unwrap();
        };
        assert_eq!(step(None, || wait(answer)), (true, true));
        assert!(!a_loop_would_end());
        // Without a step there is nothing to give up.
        give_up();
        assert!(!a_loop_would_end());
    }

    #[test]
    fn work_waits_for_the_work_before_it_and_that_one_handles_messages() {
        let (says, said) = mpsc::channel();
        let [first, second, third] = [(); 3].map(|()| says.clone());
        later(move || {
            // The second one is called while this one waits, and once more after it.
            later(move || third.send("third").unwrap());
            let (_, given_up) = step(Some(Duration::from_millis(200)), || wait(|_| {}));
            first
                .send(if given_up { "first" } else { "failed" })
                .unwrap();
        });
        later(move || second.send("second").unwrap());
        let done = |sender: mpsc::Sender<()>| {
            // Each one that is done calls the next, so the third is the last.
            std::thread::spawn(move || {
                let all: Vec<_> = said.iter().take(3).collect();
                assert_eq!(all, ["first", "second", "third"]);
                sender.send(()).unwrap();
            });
        };
        // The loop looks for the answer with each message, and the timer of a further call is the message.
        set_timer(10, None);
        assert!(wait(done));
    }
}
