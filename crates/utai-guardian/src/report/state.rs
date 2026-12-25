// SPDX-License-Identifier: GPL-3.0-or-later
//! What the report window says, and when it asks for attention. Pure: it reads no clock and calls nothing of Windows.
use serde::Serialize;
use std::time::Duration;
use utai_protocol::{
    constants::{RESTART_MAX, RESTART_WINDOW_SEC},
    types::{ErrorObject, ReportShow, ReportState, ReportStop, WindowPlace},
};

/// A window that has come up stays at least that long, so that it can be read.
const READING_TIME: Duration = Duration::from_secs(3);

/// How it stands with the interface, which is the shell's main process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    /// The guardian itself could not start, so there is none.
    Never {
        log_folder: bool,
        /// A file of the program itself is missing or damaged.
        incomplete: bool,
    },
    /// It is being started. `long`: for longer than the user should wait without a word.
    Starting { long: bool },
    /// Its window is open. `silent`: it has not beaten for so long that it hangs.
    Open { silent: bool },
    /// It has ended, and its next start is due.
    Waiting,
    /// No next start is due.
    Off {
        /// Its last starts in a row that failed or showed no window. The windows of earlier ones may have opened.
        starts: u32,
        /// It was started again as often as the budget allows.
        spent: bool,
        /// It can be started once more: nothing of its last process is left.
        can_start: bool,
    },
    /// It has refused its start, which no other start would change.
    Refused,
}

/// How far a Stop from the report window is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stop {
    /// It cannot be asked for.
    #[default]
    None,
    Offered,
    Asked,
    Stopped,
    Failed,
}

/// Everything on which the report depends.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub shell: Shell,
    /// A window of the interface was open in this run.
    pub was_open: bool,
    /// The last start of the interface failed, or ended before its window was open.
    pub start_failed: bool,
    /// Core and audio run. Without core audio holds the playback before long.
    pub can_play: bool,
    /// Audio runs, with core or without it. Its exports go on in both cases.
    pub audio_runs: bool,
    /// The end of the program has begun.
    pub ending: bool,
    /// A report is on the screen.
    pub shown: bool,
    pub stop: Stop,
    /// Why the interface or the guardian did not start.
    pub error: Option<ErrorObject>,
    /// Where the main window was last.
    pub place: Option<WindowPlace>,
}

impl From<Shell> for Facts {
    fn from(shell: Shell) -> Self {
        Self {
            shell,
            was_open: false,
            start_failed: false,
            can_play: false,
            audio_runs: false,
            ending: false,
            shown: false,
            stop: Stop::default(),
            error: None,
            place: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Away,
    Hung,
    Slow,
    Closed,
    KeepsClosing { restarts: u32, minutes: u32 },
    Off { starts: u32 },
    Refused,
    NotStarted { incomplete: bool },
    Ending,
}

impl State {
    /// Its name in the catalogue and in the log.
    pub fn id(self) -> &'static str {
        match self {
            Self::Away => "away",
            Self::Hung => "hung",
            Self::Slow => "slow",
            Self::Closed => "closed",
            Self::KeepsClosing { .. } => "keeps-closing",
            Self::Off { .. } => "off",
            Self::Refused => "refused",
            Self::NotStarted { .. } => "not-started",
            Self::Ending => "ending",
        }
    }

    /// It stays until the user does something, or until the last process of the interface, which may still run, has gone.
    /// Every other one goes by itself.
    pub fn lasts(self) -> bool {
        matches!(
            self,
            Self::Closed
                | Self::KeepsClosing { .. }
                | Self::Off { .. }
                | Self::Refused
                | Self::NotStarted { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Button {
    Stop,
    TryAgain,
    Logs,
    Exit,
}

/// What the window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub state: State,
    pub stop: Stop,
    /// The interface can be started once more.
    pub try_again: bool,
    pub logs: bool,
    /// Playback and exports go on.
    pub goes_on: bool,
    /// Exports go on, and an exit would end them and what still sounds.
    pub audio_runs: bool,
    pub error: Option<ErrorObject>,
    /// The window comes up on the screen of this place.
    pub place: Option<WindowPlace>,
}

impl View {
    /// What the guardian sends for it to its report process, or nothing for the state that the guardian shows itself.
    pub fn message(&self, number: u32) -> Option<ReportShow> {
        let (mut restarts, mut minutes, mut starts) = (None, None, None);
        let state = match self.state {
            State::Away => ReportState::Away,
            State::Hung => ReportState::Hung,
            State::Slow => ReportState::Slow,
            State::Closed => ReportState::Closed,
            State::KeepsClosing {
                restarts: count,
                minutes: within,
            } => {
                (restarts, minutes) = (Some(count), Some(within));
                ReportState::KeepsClosing
            }
            State::Off { starts: count } => {
                starts = Some(count);
                ReportState::Off
            }
            State::Refused => ReportState::Refused,
            State::NotStarted { .. } => return None,
            State::Ending => ReportState::Ending,
        };
        Some(ReportShow {
            number,
            state,
            stop: match self.stop {
                Stop::None => ReportStop::None,
                Stop::Offered => ReportStop::Offered,
                Stop::Asked => ReportStop::Asked,
                Stop::Stopped => ReportStop::Stopped,
                Stop::Failed => ReportStop::Failed,
            },
            try_again: self.try_again,
            goes_on: self.goes_on,
            audio_runs: self.audio_runs,
            error: self.error.clone(),
            restarts,
            minutes,
            starts,
            place: self.place.clone(),
        })
    }

    /// The buttons in their order.
    pub fn buttons(&self) -> Vec<Button> {
        [
            (Button::Stop, self.stop != Stop::None),
            (Button::TryAgain, self.try_again),
            (Button::Logs, self.logs),
            (Button::Exit, self.state != State::Ending),
        ]
        .into_iter()
        .filter_map(|(button, there)| there.then_some(button))
        .collect()
    }

    /// Whether the user should look at it now: something waits for an answer, or sounds without an interface.
    fn is_urgent(&self) -> bool {
        self.state.lasts() || (matches!(self.state, State::Away | State::Hung) && self.goes_on)
    }
}

impl From<ReportShow> for View {
    fn from(show: ReportShow) -> Self {
        let state = match show.state {
            ReportState::Away => State::Away,
            ReportState::Hung => State::Hung,
            ReportState::Slow => State::Slow,
            ReportState::Closed => State::Closed,
            ReportState::KeepsClosing => State::KeepsClosing {
                restarts: show.restarts.unwrap_or_default(),
                minutes: show.minutes.unwrap_or_default(),
            },
            ReportState::Off => State::Off {
                starts: show.starts.unwrap_or_default(),
            },
            ReportState::Refused => State::Refused,
            ReportState::Ending => State::Ending,
        };
        Self {
            state,
            stop: match show.stop {
                ReportStop::None => Stop::None,
                ReportStop::Offered => Stop::Offered,
                ReportStop::Asked => Stop::Asked,
                ReportStop::Stopped => Stop::Stopped,
                ReportStop::Failed => Stop::Failed,
            },
            try_again: show.try_again,
            logs: state.lasts(),
            goes_on: show.goes_on,
            audio_runs: show.audio_runs,
            error: show.error,
            place: show.place,
        }
    }
}

/// The report that fits the facts, or nothing if the interface is well or may still become so.
pub fn state(facts: &Facts) -> Option<View> {
    let slow = facts.start_failed;
    let state = match facts.shell {
        // No report comes up any more, and one that is there says why nothing else happens.
        _ if facts.ending && !facts.shown => return None,
        _ if facts.ending => State::Ending,
        Shell::Never { incomplete, .. } => State::NotStarted { incomplete },
        Shell::Open { silent: true } => State::Hung,
        Shell::Open { silent: false } => return None,
        Shell::Starting { long } if slow || long => State::Slow,
        Shell::Waiting if slow => State::Slow,
        Shell::Starting { .. } | Shell::Waiting if facts.was_open => State::Away,
        Shell::Starting { .. } | Shell::Waiting => return None,
        Shell::Off { starts, .. } if facts.start_failed => State::Off { starts },
        Shell::Off { spent: true, .. } => State::KeepsClosing {
            restarts: RESTART_MAX as u32,
            minutes: (RESTART_WINDOW_SEC / 60) as u32,
        },
        Shell::Off { spent: false, .. } => State::Closed,
        Shell::Refused => State::Refused,
    };
    let can_start = match facts.shell {
        Shell::Off { can_start, .. } => can_start,
        Shell::Refused => true,
        _ => false,
    };
    let may_sound = facts.was_open && !matches!(state, State::NotStarted { .. } | State::Ending);
    // The errors about files give advice for the files of a user, which does not help with one of the program.
    let has_error = matches!(
        state,
        State::Off { .. } | State::Refused | State::NotStarted { incomplete: false }
    );
    Some(View {
        state,
        stop: if may_sound { facts.stop } else { Stop::None },
        try_again: can_start && state.lasts(),
        logs: match facts.shell {
            Shell::Never { log_folder, .. } => log_folder && state.lasts(),
            _ => state.lasts(),
        },
        goes_on: may_sound && facts.can_play,
        audio_runs: may_sound && facts.audio_runs,
        error: facts.error.clone().filter(|_| has_error),
        place: facts.place.clone(),
    })
}

/// Whether a window that came up `shown_for` ago may go when nothing is left to say.
pub fn could_be_read(shown_for: Duration) -> bool {
    shown_for >= READING_TIME
}

/// What the user does, as far as Windows tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Situation {
    AtWork,
    /// A program fills the screen, or a presentation runs.
    FullScreen,
    /// The machine is locked, or somebody else uses it.
    Away,
}

/// What to do so that the user notices the window without being disturbed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Notice {
    /// Only its taskbar button comes up.
    pub minimised: bool,
    /// The window opens from its taskbar button.
    pub opens: bool,
    pub flashes: bool,
    /// The window comes to the front and gets the keyboard: the user has just started the program and waits for it.
    pub to_the_front: bool,
}

/// What still has to be done when the situation changes.
#[derive(Debug, Default)]
pub struct Attention {
    /// The window waits in the taskbar until the screen is free again.
    minimised: bool,
    /// It has to flash once the user is back.
    flash_due: bool,
}

impl Attention {
    /// A new state is shown, in a window that `comes_up` for it or was there before.
    pub fn shown(&mut self, view: &View, comes_up: bool, now: Situation) -> Notice {
        self.minimised |= comes_up && now == Situation::FullScreen;
        self.flash_due = view.is_urgent() && now == Situation::Away;
        Notice {
            minimised: comes_up && self.minimised,
            opens: false,
            flashes: view.is_urgent() || (comes_up && self.minimised),
            to_the_front: matches!(view.state, State::NotStarted { .. }) && !self.minimised,
        }
    }

    /// Whether [`Self::looked`] has something to do.
    pub fn waits(&self) -> bool {
        self.minimised || self.flash_due
    }

    pub fn looked(&mut self, now: Situation) -> Notice {
        let opens = self.minimised && now != Situation::FullScreen;
        let flashes = self.flash_due && now != Situation::Away;
        self.minimised &= !opens;
        self.flash_due &= !flashes;
        Notice {
            opens,
            flashes,
            ..Notice::default()
        }
    }

    /// The window has gone.
    pub fn gone(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;

    fn facts(shell: Shell) -> Facts {
        Facts {
            stop: Stop::Offered,
            ..shell.into()
        }
    }
    /// A window was open, and core and audio run.
    fn playing(shell: Shell) -> Facts {
        Facts {
            was_open: true,
            can_play: true,
            audio_runs: true,
            ..facts(shell)
        }
    }
    fn failed(facts: Facts) -> Facts {
        Facts {
            start_failed: true,
            ..facts
        }
    }
    const OFF: Shell = Shell::Off {
        starts: 4,
        spent: true,
        can_start: true,
    };
    /// Off after a window that was open, without a restart.
    fn closed(can_start: bool) -> Shell {
        Shell::Off {
            starts: 0,
            spent: false,
            can_start,
        }
    }
    fn starting(long: bool) -> Shell {
        Shell::Starting { long }
    }
    fn open(silent: bool) -> Shell {
        Shell::Open { silent }
    }
    const NEVER: Shell = Shell::Never {
        log_folder: true,
        incomplete: false,
    };
    /// One set of facts for each state, with as much to say as the state can have, and one for each other text.
    pub fn fullest() -> Vec<Facts> {
        let error = Some(refusal());
        let ending = Facts {
            ending: true,
            shown: true,
            ..playing(open(false))
        };
        vec![
            playing(Shell::Waiting),
            playing(open(true)),
            playing(starting(true)),
            playing(OFF),
            Facts {
                error: error.clone(),
                ..failed(playing(OFF))
            },
            Facts {
                error: error.clone(),
                ..playing(Shell::Refused)
            },
            Facts {
                error,
                ..facts(NEVER)
            },
            ending,
            // After windows that had opened.
            failed(playing(Shell::Off {
                starts: 1,
                spent: false,
                can_start: true,
            })),
            facts(NEVER),
            facts(Shell::Never {
                log_folder: true,
                incomplete: true,
            }),
            playing(closed(true)),
            playing(closed(false)),
        ]
    }
    pub fn refusal() -> ErrorObject {
        serde_json::from_value(json!({
            "code": "SHELL_RUNTIME_MISSING",
            "params": {"path": r"UtaiEditor\webview2"},
            "englishDetail": "A test.",
        }))
        .unwrap()
    }

    use Button::{Exit, Logs, TryAgain};
    const STOP: Button = Button::Stop;

    #[test]
    fn each_state_has_its_buttons_and_lines() {
        let keeps_closing = State::KeepsClosing {
            restarts: 3,
            minutes: 5,
        };
        let off = State::Off { starts: 4 };
        let never = |log_folder| {
            facts(Shell::Never {
                log_folder,
                incomplete: false,
            })
        };
        let not_started = State::NotStarted { incomplete: false };
        for (facts, expected, buttons, goes_on) in [
            (
                playing(Shell::Waiting),
                State::Away,
                &[STOP, Exit][..],
                true,
            ),
            (playing(starting(false)), State::Away, &[STOP, Exit], true),
            (playing(open(true)), State::Hung, &[STOP, Exit], true),
            (facts(starting(true)), State::Slow, &[Exit], false),
            (playing(starting(true)), State::Slow, &[STOP, Exit], true),
            (failed(facts(Shell::Waiting)), State::Slow, &[Exit], false),
            (failed(facts(starting(false))), State::Slow, &[Exit], false),
            (
                failed(playing(Shell::Waiting)),
                State::Slow,
                &[STOP, Exit],
                true,
            ),
            (
                playing(closed(true)),
                State::Closed,
                &[STOP, TryAgain, Logs, Exit],
                true,
            ),
            // Its last process may still run, so another start is not offered, whatever the state is.
            (
                playing(closed(false)),
                State::Closed,
                &[STOP, Logs, Exit],
                true,
            ),
            (
                failed(facts(Shell::Off {
                    starts: 4,
                    spent: false,
                    can_start: false,
                })),
                off,
                &[Logs, Exit],
                false,
            ),
            (
                playing(OFF),
                keeps_closing,
                &[STOP, TryAgain, Logs, Exit],
                true,
            ),
            (failed(facts(OFF)), off, &[TryAgain, Logs, Exit], false),
            (
                failed(playing(OFF)),
                off,
                &[STOP, TryAgain, Logs, Exit],
                true,
            ),
            (
                facts(Shell::Refused),
                State::Refused,
                &[TryAgain, Logs, Exit],
                false,
            ),
            (
                playing(Shell::Refused),
                State::Refused,
                &[STOP, TryAgain, Logs, Exit],
                true,
            ),
            (never(true), not_started, &[Logs, Exit], false),
            (never(false), not_started, &[Exit], false),
        ] {
            let view = state(&facts).unwrap_or_else(|| panic!("no report for {facts:?}"));
            assert_eq!(view.state, expected, "{facts:?}");
            assert_eq!(view.buttons(), buttons, "{facts:?}");
            assert_eq!(
                (view.goes_on, view.audio_runs),
                (goes_on, goes_on),
                "{facts:?}"
            );
        }
    }

    #[test]
    fn nothing_is_said_while_the_interface_is_well_or_may_become_so() {
        for quiet in [
            facts(starting(false)),
            facts(Shell::Waiting),
            playing(open(false)),
        ] {
            assert_eq!(state(&quiet), None, "{quiet:?}");
        }
    }

    #[test]
    fn the_report_process_shows_what_the_guardian_found() {
        for facts in fullest() {
            for stop in [Stop::Offered, Stop::Asked, Stop::Stopped, Stop::Failed] {
                let view = state(&Facts {
                    stop,
                    place: Some(WindowPlace {
                        x: -1920,
                        y: 40,
                        width: 1280,
                        height: 800,
                        maximized: true,
                    }),
                    ..facts.clone()
                })
                .unwrap();
                let sent = view.message(7);
                if matches!(view.state, State::NotStarted { .. }) {
                    assert_eq!(sent, None);
                    continue;
                }
                let line = serde_json::to_string(&sent.unwrap()).unwrap();
                let came: ReportShow = serde_json::from_str(&line).unwrap();
                assert_eq!((came.number, View::from(came)), (7, view), "{line}");
            }
        }
    }

    #[test]
    fn a_failed_start_after_a_window_says_that_it_takes_longer() {
        // What the close box does to Slow is the window's affair: the next state is the same, whatever it did.
        let away = state(&playing(Shell::Waiting)).unwrap();
        let slow = state(&failed(playing(Shell::Waiting))).unwrap();
        assert_eq!((away.state, slow.state), (State::Away, State::Slow));
        assert_eq!(
            state(&failed(playing(OFF))).unwrap().state,
            State::Off { starts: 4 }
        );
    }

    #[test]
    fn without_core_only_exports_go_on_and_without_audio_nothing_but_stop_can_be_asked_for() {
        for facts in fullest() {
            let loud = state(&facts).unwrap();
            for audio_runs in [true, false] {
                let alone = Facts {
                    can_play: false,
                    audio_runs,
                    ..facts.clone()
                };
                let view = state(&alone).unwrap();
                assert!(!view.goes_on, "{alone:?}");
                assert_eq!(view.audio_runs, audio_runs && loud.audio_runs, "{alone:?}");
                assert_eq!(view.buttons(), loud.buttons(), "{alone:?}");
            }
        }
    }

    #[test]
    fn once_the_end_has_begun_only_a_report_on_the_screen_says_so() {
        for facts in fullest() {
            let ending = |shown| Facts {
                ending: true,
                shown,
                ..facts.clone()
            };
            assert_eq!(state(&ending(false)), None);
            let view = state(&ending(true)).unwrap();
            assert_eq!(view.state, State::Ending);
            assert_eq!(view.buttons(), []);
            assert!(!view.goes_on && !view.audio_runs && view.error.is_none());
        }
    }

    #[test]
    fn only_a_start_that_failed_shows_its_error() {
        for facts in fullest() {
            let facts = Facts {
                error: Some(refusal()),
                ..facts
            };
            let view = state(&facts).unwrap();
            let fits = matches!(
                view.state,
                State::Off { .. } | State::Refused | State::NotStarted { incomplete: false }
            );
            assert_eq!(view.error.is_some(), fits, "{facts:?}");
        }
    }

    #[test]
    fn a_stop_is_followed_only_where_it_can_be_asked_for() {
        for stop in [Stop::Offered, Stop::Asked, Stop::Stopped, Stop::Failed] {
            let asked = |facts| state(&Facts { stop, ..facts }).unwrap().stop;
            assert_eq!(asked(playing(Shell::Waiting)), stop);
            assert_eq!(asked(facts(starting(true))), Stop::None);
            assert_eq!(asked(facts(NEVER)), Stop::None);
        }
    }

    #[test]
    fn a_window_can_be_read_before_it_goes() {
        for (milliseconds, expected) in [(0, false), (2_999, false), (3_000, true), (60_000, true)]
        {
            assert_eq!(could_be_read(Duration::from_millis(milliseconds)), expected);
        }
    }

    #[test]
    fn the_taskbar_button_flashes_when_the_user_should_look() {
        let mut to_the_front = 0;
        for facts in fullest() {
            for can_play in [true, false] {
                let view = state(&Facts {
                    can_play,
                    ..facts.clone()
                })
                .unwrap();
                let expected = match view.state {
                    State::Away | State::Hung => can_play,
                    State::Slow | State::Ending => false,
                    _ => true,
                };
                // Only this window belongs to a start that the user waits for.
                let is_awaited = matches!(view.state, State::NotStarted { .. });
                to_the_front += u32::from(is_awaited);
                let notice = Attention::default().shown(&view, true, Situation::AtWork);
                assert_eq!(
                    notice,
                    Notice {
                        flashes: expected,
                        to_the_front: is_awaited,
                        ..Notice::default()
                    },
                    "{view:?}"
                );
                let notice = Attention::default().shown(&view, true, Situation::FullScreen);
                assert!(notice.minimised && !notice.to_the_front, "{view:?}");
            }
        }
        assert_ne!(to_the_front, 0);
    }

    #[test]
    fn a_full_screen_program_keeps_the_window_in_the_taskbar_until_it_is_over() {
        let slow = state(&facts(starting(true))).unwrap();
        let mut attention = Attention::default();
        let notice = attention.shown(&slow, true, Situation::FullScreen);
        assert!(notice.minimised && notice.flashes);
        assert_eq!(attention.looked(Situation::FullScreen), Notice::default());
        // A state that follows meanwhile leaves the window where it is.
        let away = state(&playing(Shell::Waiting)).unwrap();
        let notice = attention.shown(&away, false, Situation::FullScreen);
        assert!(!notice.minimised && notice.flashes);
        assert!(attention.waits() && attention.looked(Situation::AtWork).opens);
        assert!(!attention.waits());
        assert_eq!(attention.looked(Situation::AtWork), Notice::default());
        // One that was open before a program took the screen is not touched.
        assert!(
            !attention
                .shown(&away, false, Situation::FullScreen)
                .minimised
        );
        assert!(!attention.waits());
    }

    #[test]
    fn a_window_that_came_while_nobody_was_there_flashes_once_somebody_is() {
        let off = state(&failed(facts(OFF))).unwrap();
        let mut attention = Attention::default();
        assert!(!attention.shown(&off, true, Situation::Away).minimised);
        assert_eq!(attention.looked(Situation::Away), Notice::default());
        assert!(attention.looked(Situation::AtWork).flashes);
        assert!(!attention.waits());
        // One that went before anybody came has nothing left to do.
        attention.shown(&off, true, Situation::Away);
        attention.gone();
        assert!(!attention.waits());
    }
}
