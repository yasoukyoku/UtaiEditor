// SPDX-License-Identifier: GPL-3.0-or-later
//! What the user has to hear about the interface, the first shell of the launch plan (docs/dev/report-window.md). This part
//! knows no process and reads no clock: the loop in `runtime.rs` says what happened, and every time is the one since the
//! guardian started.
use crate::{
    report::{Facts, Shell},
    restart::{End, Off, Why},
};
use std::time::Duration;
use utai_protocol::types::{ErrorObject, ShellWindows};
use utai_supervise::{Beat, Stopped, Watch};

enum Stage {
    /// It is being started since then, or waits for its first turn.
    Starting {
        since: Duration,
    },
    /// Its window is open, and it has to beat.
    Open(Watch),
    /// Its next start is due.
    Waiting,
    Off(Off),
    Refused,
}

pub struct Interface {
    /// Its place in the launch plan.
    pub place: usize,
    /// How long a start or a silence may last before the user hears of it.
    patience: Duration,
    stage: Stage,
    /// A window of it was open in this run.
    was_open: bool,
    /// Its last start failed, or ended before its window was open.
    start_failed: bool,
    /// How many of its last starts in a row did, since the user last asked for one.
    failed_starts: u32,
    /// Why its last start failed, as far as somebody knows it.
    error: Option<ErrorObject>,
    /// The windows that it had open last, or that its next start opens again.
    windows: ShellWindows,
}

/// What the first start of a run opens again. The number 1 is that of the main window.
pub fn no_windows() -> ShellWindows {
    ShellWindows {
        windows: Vec::new(),
        next: 2,
    }
}

impl Interface {
    /// The user waits for it since the guardian started.
    pub fn new(place: usize, patience: Duration) -> Self {
        Self {
            place,
            patience,
            stage: Stage::Starting {
                since: Duration::ZERO,
            },
            was_open: false,
            start_failed: false,
            failed_starts: 0,
            error: None,
            windows: no_windows(),
        }
    }

    /// Its process has told which windows are open now. That counts from when its main window is on the screen: before that
    /// nobody has seen them, and those of the process before it have not come back yet.
    pub fn told(&mut self, windows: ShellWindows) {
        if matches!(self.stage, Stage::Open(_)) {
            self.windows = windows;
        }
    }

    /// What its next start opens again.
    pub fn windows(&self) -> &ShellWindows {
        &self.windows
    }

    /// Its next start is the restart with this number within the time in which they count. From the second one on it opens
    /// the main window alone, because another one may be the cause of its ends.
    pub fn restarts(&mut self, attempt: u32) {
        if attempt > 1 {
            self.windows.windows.truncate(1);
        }
    }

    /// A start of it begins: its process is being created.
    pub fn starting(&mut self, now: Duration) {
        // The first start began before.
        if !matches!(self.stage, Stage::Starting { .. }) {
            self.stage = Stage::Starting { since: now };
        }
    }

    /// Its window is on the screen.
    pub fn shown(&mut self) {
        self.was_open = true;
        // The user hears of a silence at one time, whatever the process computes meanwhile. An end needs more patience.
        self.stage = Stage::Open(Watch::with_fixed_start(self.patience));
    }

    /// One look at its process, `elapsed` after the one before. `beat` is what came meanwhile.
    pub fn look(
        &mut self,
        elapsed: Duration,
        beat: Option<Beat>,
        stopped: impl FnOnce() -> Option<Stopped>,
    ) {
        if let Stage::Open(watch) = &mut self.stage {
            watch.step(elapsed, beat, None, stopped);
        }
    }

    /// Its process has ended, or could not start. `shown`: its window was open before. `off`: it is not started again. If
    /// nobody knew its end at first, this comes once more when the process has gone, and then says only what comes next.
    pub fn ended(&mut self, end: &End, shown: bool, off: Option<Off>, error: Option<ErrorObject>) {
        if !matches!(&self.stage, Stage::Off(off) if !off.can_start) {
            self.was_open |= shown;
            self.start_failed = !shown;
            self.failed_starts = if shown { 0 } else { self.failed_starts + 1 };
            self.error = error;
        }
        self.stage = match off {
            None => Stage::Waiting,
            Some(_) if *end == End::Refused => Stage::Refused,
            Some(off) => Stage::Off(off),
        };
    }

    /// The user has asked for one more start of it, which is due now. It opens the main window alone too.
    pub fn start_again(&mut self) {
        self.windows.windows.truncate(1);
        self.failed_starts = 0;
        self.stage = Stage::Waiting;
    }

    pub fn facts(&self, now: Duration) -> Facts {
        let shell = match &self.stage {
            Stage::Starting { since } => Shell::Starting {
                long: now.saturating_sub(*since) >= self.patience,
            },
            Stage::Open(watch) => Shell::Open {
                silent: watch.is_hung(),
            },
            Stage::Waiting => Shell::Waiting,
            Stage::Off(off) => Shell::Off {
                starts: self.failed_starts,
                spent: off.why == Some(Why::Spent),
                can_start: off.can_start,
            },
            Stage::Refused => Shell::Refused,
        };
        let main = self.windows.windows.first();
        Facts {
            was_open: self.was_open,
            start_failed: self.start_failed,
            error: self.error.clone(),
            place: main.and_then(|main| main.place.clone()),
            ..shell.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::{State, View, refusal, state};
    use utai_protocol::types::{ShellWindowState, WindowPlace};

    const PATIENCE: Duration = Duration::from_secs(10);
    const LOOK: Duration = Duration::from_millis(500);
    const FAILED: End = End::Exited {
        code: 1,
        done: false,
    };

    fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }
    fn off(why: Why) -> Option<Off> {
        Some(Off {
            why: Some(why),
            can_start: why != Why::Unknown,
        })
    }
    fn running() -> Option<Stopped> {
        None
    }
    fn view(interface: &Interface, now: Duration) -> Option<View> {
        state(&interface.facts(now))
    }
    fn shows(interface: &Interface, now: Duration) -> Option<State> {
        view(interface, now).map(|view| view.state)
    }
    /// One whose window is open.
    fn open() -> Interface {
        let mut interface = Interface::new(2, PATIENCE);
        interface.starting(ms(500));
        interface.shown();
        interface
    }

    #[test]
    fn the_first_start_is_slow_ten_seconds_after_the_guardian_started() {
        let mut interface = Interface::new(2, PATIENCE);
        // Its turn has not come yet, or its process is still being created: the user waits all the same.
        assert_eq!(shows(&interface, ms(9_999)), None);
        assert_eq!(shows(&interface, ms(10_000)), Some(State::Slow));
        interface.starting(ms(8_000));
        assert_eq!(shows(&interface, ms(9_999)), None);
        assert_eq!(shows(&interface, ms(10_000)), Some(State::Slow));
        interface.shown();
        assert_eq!(shows(&interface, ms(300_000)), None);
    }

    #[test]
    fn a_later_start_counts_from_when_it_begins() {
        let mut interface = open();
        interface.ended(&FAILED, true, None, None);
        assert_eq!(shows(&interface, ms(60_000)), Some(State::Away));
        interface.starting(ms(65_000));
        assert_eq!(shows(&interface, ms(74_999)), Some(State::Away));
        assert_eq!(shows(&interface, ms(75_000)), Some(State::Slow));
        interface.shown();
        assert_eq!(shows(&interface, ms(75_000)), None);
        // One that failed is slow at once, also while the next one waits.
        interface.ended(&FAILED, true, None, None);
        interface.starting(ms(80_000));
        interface.ended(&FAILED, false, None, None);
        assert_eq!(shows(&interface, ms(80_000)), Some(State::Slow));
        interface.starting(ms(81_000));
        assert_eq!(shows(&interface, ms(81_000)), Some(State::Slow));
    }

    #[test]
    fn an_open_window_that_does_not_beat_hangs_after_ten_seconds() {
        let mut interface = open();
        interface.look(LOOK, None, running);
        for _ in 0..19 {
            interface.look(LOOK, None, running);
        }
        assert_eq!(shows(&interface, ms(0)), None);
        interface.look(LOOK, None, running);
        assert_eq!(shows(&interface, ms(0)), Some(State::Hung));
        // It stays so until a beat comes.
        interface.look(LOOK, None, running);
        assert_eq!(shows(&interface, ms(0)), Some(State::Hung));
        interface.look(LOOK, Some(Beat::default()), running);
        assert_eq!(shows(&interface, ms(0)), None);
        // One that somebody looks at in a debugger, or holds, does not hang.
        for why in [Stopped::Debugger, Stopped::Suspended] {
            for _ in 0..100 {
                interface.look(LOOK, None, || Some(why));
            }
            assert_eq!(shows(&interface, ms(0)), None, "{why:?}");
        }
        // Before its window is open it cannot beat.
        let mut interface = Interface::new(2, PATIENCE);
        for _ in 0..100 {
            interface.look(LOOK, None, running);
        }
        assert_eq!(shows(&interface, ms(0)), None);
    }

    #[test]
    fn what_it_says_once_it_stays_off_depends_on_its_windows() {
        let told = |interface: &Interface| {
            let view = view(interface, ms(0)).unwrap();
            (view.state, view.try_again)
        };
        // Its window was open, and nothing starts it again by itself, or nothing may.
        for (why, can_start) in [(Why::Policy, true), (Why::Unknown, false)] {
            let mut interface = open();
            interface.ended(&FAILED, true, off(why), None);
            assert_eq!(told(&interface), (State::Closed, can_start), "{why:?}");
        }
        let mut interface = open();
        interface.ended(&FAILED, true, off(Why::Spent), None);
        let keeps_closing = State::KeepsClosing {
            restarts: 3,
            minutes: 5,
        };
        assert_eq!(told(&interface), (keeps_closing, true));
        // Its last starts showed no window, also after some that did.
        let mut interface = open();
        interface.ended(&FAILED, true, None, None);
        interface.ended(&End::StartFailed, false, None, None);
        interface.ended(&FAILED, false, off(Why::Spent), Some(refusal()));
        assert_eq!(told(&interface), (State::Off { starts: 2 }, true));
        assert_eq!(view(&interface, ms(0)).unwrap().error, Some(refusal()));
        // A refusal is one under every policy, and the error of an earlier start is not that of this one.
        for why in [Why::Policy, Why::Refused] {
            interface.ended(&End::Refused, false, off(why), None);
            assert_eq!(told(&interface), (State::Refused, true));
            assert_eq!(view(&interface, ms(0)).unwrap().error, None);
        }
    }

    #[test]
    fn a_process_that_goes_late_is_one_end_and_then_the_interface_is_on_its_way_back() {
        let told = |interface: &Interface| {
            let view = view(interface, ms(0)).unwrap();
            (view.state, view.try_again)
        };
        // Its window was open.
        let mut interface = open();
        interface.ended(&End::Unknown, true, off(Why::Unknown), None);
        assert_eq!(told(&interface), (State::Closed, false));
        interface.ended(&FAILED, true, None, None);
        assert_eq!(told(&interface), (State::Away, false));
        // It never was, and its fourth start was the last one.
        let mut interface = Interface::new(2, PATIENCE);
        for start in 1..=4 {
            interface.starting(ms(0));
            interface.ended(&End::Unknown, false, off(Why::Unknown), None);
            assert_eq!(told(&interface), (State::Off { starts: start }, false));
            let next = off(Why::NeverReady).filter(|_| start == 4);
            interface.ended(&FAILED, false, next, None);
            let expected = match start {
                4 => (State::Off { starts: 4 }, true),
                _ => (State::Slow, false),
            };
            assert_eq!(told(&interface), expected);
        }
        // It ended because it refused its start.
        let mut interface = open();
        interface.ended(&End::Unknown, true, off(Why::Unknown), None);
        interface.ended(&End::Refused, true, off(Why::Refused), None);
        assert_eq!(told(&interface), (State::Refused, true));
    }

    #[test]
    fn one_more_start_forgets_the_starts_before_it() {
        let mut interface = Interface::new(2, PATIENCE);
        for _ in 0..3 {
            interface.ended(&FAILED, false, None, None);
        }
        interface.ended(&FAILED, false, off(Why::NeverReady), None);
        assert_eq!(shows(&interface, ms(0)), Some(State::Off { starts: 4 }));
        interface.start_again();
        // There is no moment without a report before its window is open.
        assert_eq!(shows(&interface, ms(0)), Some(State::Slow));
        interface.starting(ms(0));
        assert_eq!(shows(&interface, ms(0)), Some(State::Slow));
        interface.ended(&FAILED, false, off(Why::Policy), None);
        assert_eq!(shows(&interface, ms(0)), Some(State::Off { starts: 1 }));
        // After a window that was open it is on its way back.
        let mut interface = open();
        interface.ended(&FAILED, true, off(Why::Policy), None);
        interface.start_again();
        assert_eq!(shows(&interface, ms(0)), Some(State::Away));
    }

    #[test]
    fn the_first_restart_opens_every_window_again_and_a_later_one_the_main_window_alone() {
        let window = |number, x| ShellWindowState {
            number,
            kind: "main".into(),
            params: Default::default(),
            place: Some(WindowPlace {
                x,
                y: 0,
                width: 800,
                height: 600,
                maximized: false,
            }),
        };
        let numbers = |interface: &Interface| {
            let windows = interface.windows();
            let numbers = windows.windows.iter().map(|window| window.number);
            (numbers.collect::<Vec<_>>(), windows.next)
        };
        let place = |interface: &Interface| view(interface, ms(0)).unwrap().place.map(|at| at.x);
        let told = ShellWindows {
            windows: vec![window(1, -1500), window(3, 0), window(2, 0)],
            next: 4,
        };
        let mut interface = Interface::new(2, PATIENCE);
        interface.told(told.clone());
        assert_eq!(numbers(&interface), (vec![], 2), "nobody has seen them");
        interface.shown();
        interface.told(told.clone());
        interface.ended(&FAILED, true, None, None);
        interface.restarts(1);
        assert_eq!(interface.windows(), &told);
        // The report comes up where the main window was.
        assert_eq!(place(&interface), Some(-1500));
        // Another one may be the cause of its ends. The numbers go on all the same.
        interface.restarts(2);
        assert_eq!(numbers(&interface), (vec![1], 4));
        assert_eq!(place(&interface), Some(-1500));
        // A start that fails before its main window is there forgets none.
        interface.starting(ms(0));
        interface.told(no_windows());
        interface.ended(&FAILED, false, None, None);
        assert_eq!(numbers(&interface), (vec![1], 4));
        // The start that the user asks for opens the main window alone too.
        interface.starting(ms(0));
        interface.shown();
        interface.told(told);
        interface.ended(&FAILED, true, off(Why::Spent), None);
        assert_eq!(numbers(&interface), (vec![1, 3, 2], 4));
        interface.start_again();
        assert_eq!(numbers(&interface), (vec![1], 4));
    }
}
