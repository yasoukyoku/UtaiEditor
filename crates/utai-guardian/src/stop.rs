// SPDX-License-Identifier: GPL-3.0-or-later
//! The Stop of the report window (docs/dev/report-window.md, "Stop"): what the guardian tells audio, or core if no audio
//! process takes it, and how far the last Stop is. The loop in `runtime.rs` says what happened, and every time is the one
//! since the guardian started.
use crate::report::Stop;
use std::time::Duration;
use utai_ipc::{Id, SendError, SendWait, Sender};
use utai_protocol::{methods::TransportStopAllMethod, types::StopAll};

/// How long audio may take to answer before the user hears that the playback did not stop.
pub const ANSWER_WAIT: Duration = Duration::from_secs(3);

/// Tells audio or core how many Stops there were in this run, without waiting. Returns the id that the answer has.
pub fn send(link: &Sender, stops: u32) -> Result<Id, SendError> {
    let id = link.allocate_request_id().map_err(SendError::Error)?;
    let request = StopAll { stops };
    link.send_request::<TransportStopAllMethod>(id.clone(), &request, SendWait::NoWait)?;
    Ok(id)
}

/// Whether a Stop of the user has reached audio, or core.
pub enum Asked {
    /// No such process runs that is linked. If it is audio, nothing sounds, and the next one hears the count before it lets
    /// core in.
    Nobody,
    /// It takes no more messages, or it is an audio process that was given up and may still sound.
    InVain,
    /// The id of the request.
    Sent(Id),
}

/// The last Stop.
pub struct LastStop {
    /// What the report window says of it.
    pub stage: Stop,
    /// The request without an answer, and when the user hears that there is none.
    asked: Option<(Id, Option<Duration>)>,
}

impl LastStop {
    pub fn none() -> Self {
        Self {
            stage: Stop::Offered,
            asked: None,
        }
    }

    /// The user wants silence, and audio has until then to answer.
    pub fn pressed(&mut self, asked: Asked, until: Duration) {
        (self.stage, self.asked) = match asked {
            Asked::Nobody => (Stop::Stopped, None),
            Asked::InVain => (Stop::Failed, None),
            Asked::Sent(id) => (Stop::Asked, Some((id, Some(until)))),
        };
    }

    /// The answer to a request. Returns whether it was the one that is waited for, also if it comes too late.
    pub fn answered(&mut self, answer: &Id, stopped: bool) -> bool {
        let is_awaited = matches!(&self.asked, Some((id, _)) if id == answer);
        if is_awaited {
            self.asked = None;
            self.stage = if stopped { Stop::Stopped } else { Stop::Failed };
        }
        is_awaited
    }

    /// Returns whether the time for the answer has just run out.
    pub fn look(&mut self, now: Duration) -> bool {
        let Some((_, until)) = &mut self.asked else {
            return false;
        };
        let is_late = until.is_some_and(|until| now >= until);
        if is_late {
            *until = None;
            self.stage = Stop::Failed;
        }
        is_late
    }

    /// The process of audio has ended, and whatever became of the request, nothing sounds. Returns whether it had no answer,
    /// so that nobody knows whether audio has told core of the Stop.
    pub fn audio_ended(&mut self) -> bool {
        let had_no_answer = self.asked.take().is_some();
        if had_no_answer || self.stage == Stop::Failed {
            self.stage = Stop::Stopped;
        }
        had_no_answer
    }

    /// The interface is well again, so the next report offers a new Stop.
    pub fn interface_is_back(&mut self) {
        if self.stage != Stop::Asked {
            self.stage = Stop::Offered;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNTIL: Duration = Duration::from_secs(10);
    const BEFORE: Duration = Duration::from_millis(9_999);

    fn asked(id: i64) -> LastStop {
        let mut stop = LastStop::none();
        stop.pressed(Asked::Sent(Id::Number(id)), UNTIL);
        assert_eq!(stop.stage, Stop::Asked);
        stop
    }

    #[test]
    fn a_stop_is_over_with_the_answer_to_it_and_no_other() {
        let mut stop = asked(2);
        assert!(!stop.answered(&Id::Number(1), true));
        assert_eq!(stop.stage, Stop::Asked);
        assert!(!stop.look(BEFORE));
        assert!(stop.answered(&Id::Number(2), true));
        assert_eq!(stop.stage, Stop::Stopped);
        assert!(!stop.look(UNTIL));
        assert_eq!(stop.stage, Stop::Stopped);
        // An error of audio, and a count that was no news to it.
        let mut stop = asked(2);
        stop.answered(&Id::Number(2), false);
        assert_eq!(stop.stage, Stop::Failed);
    }

    #[test]
    fn without_an_answer_it_has_failed_until_audio_says_or_shows_otherwise() {
        let late = || {
            let mut stop = asked(2);
            assert!(!stop.look(BEFORE) && stop.look(UNTIL));
            assert_eq!(stop.stage, Stop::Failed);
            // It is said once.
            assert!(!stop.look(2 * UNTIL));
            stop
        };
        let mut stop = late();
        assert!(stop.answered(&Id::Number(2), true));
        assert_eq!(stop.stage, Stop::Stopped);
        assert!(!stop.audio_ended());
        let mut stop = late();
        assert!(stop.audio_ended());
        assert_eq!(stop.stage, Stop::Stopped);
        // The user asks again.
        let mut stop = late();
        stop.pressed(Asked::Sent(Id::Number(3)), 2 * UNTIL);
        assert!(!stop.answered(&Id::Number(2), true));
        assert!(!stop.look(UNTIL));
        assert_eq!(stop.stage, Stop::Asked);
        assert!(stop.look(2 * UNTIL));
    }

    #[test]
    fn where_nothing_sounds_it_is_over_at_once_and_a_request_that_could_not_go_has_failed() {
        let mut stop = LastStop::none();
        assert!(!stop.audio_ended());
        assert_eq!(stop.stage, Stop::Offered);
        stop.pressed(Asked::Nobody, UNTIL);
        assert_eq!(stop.stage, Stop::Stopped);
        assert!(!stop.look(UNTIL));
        stop.pressed(Asked::InVain, UNTIL);
        assert_eq!(stop.stage, Stop::Failed);
        assert!(!stop.look(UNTIL));
        // Core knows of that one already.
        assert!(!stop.audio_ended());
        let mut stop = asked(2);
        assert!(stop.audio_ended());
        assert!(!stop.look(UNTIL));
        assert_eq!(stop.stage, Stop::Stopped);
    }

    #[test]
    fn the_next_report_offers_a_new_one_but_a_request_on_its_way_stays() {
        let mut stop = asked(2);
        stop.interface_is_back();
        assert_eq!(stop.stage, Stop::Asked);
        stop.answered(&Id::Number(2), true);
        stop.interface_is_back();
        assert_eq!(stop.stage, Stop::Offered);
    }
}
