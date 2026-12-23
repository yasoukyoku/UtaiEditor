// SPDX-License-Identifier: GPL-3.0-or-later
//! What the report window says, and when it asks for attention. Pure: it reads no clock and calls nothing of Windows.
use serde::{Deserialize, Serialize};
use std::time::Duration;
use utai_protocol::types::ErrorObject;

/// How long the interface may be silent, or its start take, before the user hears of it.
const PATIENCE_MS: u64 = 10_000;
/// A window that has come up stays at least that long, so that it can be read.
const READING_TIME: Duration = Duration::from_secs(3);

/// How it stands with the interface, which is the shell's main process.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "is",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Shell {
    /// The guardian itself could not start, so there is none.
    Never {
        log_folder: bool,
        /// A file of the program itself is missing or damaged.
        incomplete: bool,
    },
    /// It is being started since then. The first start counts from that of the guardian.
    Starting { for_ms: u64 },
    /// Its window is open.
    Open { silent_ms: u64 },
    /// It has ended, and its next start is due.
    Waiting,
    /// Too many of its processes have failed, so it is not started again by itself.
    Off {
        /// Its last starts in a row that failed or showed no window. The windows of earlier ones may have opened.
        starts: u32,
        /// How often it was started again within so many minutes.
        restarts: u32,
        minutes: u32,
    },
    /// It has refused its start, which no other start would change.
    Refused,
}

/// How far a Stop from the report window is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stop {
    /// It cannot be asked for.
    None,
    #[default]
    Offered,
    Asked,
    Stopped,
    Failed,
}

/// Where the main window was, in pixels of the whole desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Everything on which the report depends.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Facts {
    pub shell: Shell,
    /// A window of the interface was open in this run.
    #[serde(default)]
    pub was_open: bool,
    /// The last start of the interface failed, or ended before its window was open.
    #[serde(default)]
    pub start_failed: bool,
    /// The audio process runs.
    #[serde(default)]
    pub audio_runs: bool,
    /// The end of the program has begun.
    #[serde(default)]
    pub ending: bool,
    /// A report is on the screen.
    #[serde(default)]
    pub shown: bool,
    #[serde(default)]
    pub stop: Stop,
    /// Why the interface or the guardian did not start.
    #[serde(default)]
    pub error: Option<ErrorObject>,
    #[serde(default)]
    pub place: Option<Place>,
}

impl From<Shell> for Facts {
    fn from(shell: Shell) -> Self {
        Self {
            shell,
            was_open: false,
            start_failed: false,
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
            Self::KeepsClosing { .. } => "keeps-closing",
            Self::Off { .. } => "off",
            Self::Refused => "refused",
            Self::NotStarted { .. } => "not-started",
            Self::Ending => "ending",
        }
    }

    /// It stays until the user does something. Every other one goes by itself.
    pub fn lasts(self) -> bool {
        matches!(
            self,
            Self::KeepsClosing { .. } | Self::Off { .. } | Self::Refused | Self::NotStarted { .. }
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
    pub logs: bool,
    /// Playback and exports go on, and an exit would end them.
    pub goes_on: bool,
    pub error: Option<ErrorObject>,
    pub place: Option<Place>,
}

impl View {
    /// The buttons in their order.
    pub fn buttons(&self) -> Vec<Button> {
        let try_again = self.state.lasts() && !matches!(self.state, State::NotStarted { .. });
        [
            (Button::Stop, self.stop != Stop::None),
            (Button::TryAgain, try_again),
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

/// The report that fits the facts, or nothing if the interface is well or may still become so.
pub fn state(facts: &Facts) -> Option<View> {
    let slow = facts.start_failed;
    let state = match facts.shell {
        // No report comes up any more, and one that is there says why nothing else happens.
        _ if facts.ending && !facts.shown => return None,
        _ if facts.ending => State::Ending,
        Shell::Never { incomplete, .. } => State::NotStarted { incomplete },
        Shell::Open { silent_ms } if silent_ms >= PATIENCE_MS => State::Hung,
        Shell::Open { .. } => return None,
        Shell::Starting { for_ms } if slow || for_ms >= PATIENCE_MS => State::Slow,
        Shell::Waiting if slow => State::Slow,
        Shell::Starting { .. } | Shell::Waiting if facts.was_open => State::Away,
        Shell::Starting { .. } | Shell::Waiting => return None,
        Shell::Off { starts, .. } if facts.start_failed => State::Off { starts },
        Shell::Off {
            restarts, minutes, ..
        } => State::KeepsClosing { restarts, minutes },
        Shell::Refused => State::Refused,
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
        logs: match facts.shell {
            Shell::Never { log_folder, .. } => log_folder && state.lasts(),
            _ => state.lasts(),
        },
        goes_on: may_sound && facts.audio_runs,
        error: facts.error.clone().filter(|_| has_error),
        place: facts.place,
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
            minimised: false,
            opens,
            flashes,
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
        shell.into()
    }
    /// A window was open, and the audio process runs.
    fn playing(shell: Shell) -> Facts {
        Facts {
            was_open: true,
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
        restarts: 3,
        minutes: 5,
    };
    fn starting(for_ms: u64) -> Shell {
        Shell::Starting { for_ms }
    }
    fn open(silent_ms: u64) -> Shell {
        Shell::Open { silent_ms }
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
            ..playing(open(0))
        };
        vec![
            playing(Shell::Waiting),
            playing(open(PATIENCE_MS)),
            playing(starting(PATIENCE_MS)),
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
                restarts: 3,
                minutes: 5,
            })),
            facts(NEVER),
            facts(Shell::Never {
                log_folder: true,
                incomplete: true,
            }),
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
            (playing(starting(0)), State::Away, &[STOP, Exit], true),
            (playing(open(10_000)), State::Hung, &[STOP, Exit], true),
            (facts(starting(10_000)), State::Slow, &[Exit], false),
            (playing(starting(10_000)), State::Slow, &[STOP, Exit], true),
            (failed(facts(Shell::Waiting)), State::Slow, &[Exit], false),
            (failed(facts(starting(0))), State::Slow, &[Exit], false),
            (
                failed(playing(Shell::Waiting)),
                State::Slow,
                &[STOP, Exit],
                true,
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
            assert_eq!(view.goes_on, goes_on, "{facts:?}");
        }
    }

    #[test]
    fn nothing_is_said_while_the_interface_is_well_or_may_become_so() {
        for quiet in [
            facts(starting(9_999)),
            facts(Shell::Waiting),
            playing(open(9_999)),
        ] {
            assert_eq!(state(&quiet), None, "{quiet:?}");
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
    fn without_audio_nothing_goes_on_but_stop_can_be_asked_for() {
        for facts in fullest() {
            let silent = Facts {
                audio_runs: false,
                ..facts.clone()
            };
            let (view, loud) = (state(&silent).unwrap(), state(&facts).unwrap());
            assert!(!view.goes_on, "{silent:?}");
            assert_eq!(view.buttons(), loud.buttons(), "{silent:?}");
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
            assert!(!view.goes_on && view.error.is_none());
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
            assert_eq!(asked(facts(starting(10_000))), Stop::None);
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
        for facts in fullest() {
            for audio_runs in [true, false] {
                let view = state(&Facts {
                    audio_runs,
                    ..facts.clone()
                })
                .unwrap();
                let expected = match view.state {
                    State::Away | State::Hung => audio_runs,
                    State::Slow | State::Ending => false,
                    _ => true,
                };
                let notice = Attention::default().shown(&view, true, Situation::AtWork);
                assert_eq!(
                    notice,
                    Notice {
                        flashes: expected,
                        ..Notice::default()
                    },
                    "{view:?}"
                );
            }
        }
    }

    #[test]
    fn a_full_screen_program_keeps_the_window_in_the_taskbar_until_it_is_over() {
        let slow = state(&facts(starting(10_000))).unwrap();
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
