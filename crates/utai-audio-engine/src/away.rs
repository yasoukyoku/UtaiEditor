// SPDX-License-Identifier: GPL-3.0-or-later
//! How long playback goes on without core (docs/dev/audio.md, "Sessions and shutdown"). Nothing here has a clock.
use crate::runtime::app_error;
use serde_json::json;
use std::time::{Duration, Instant};
use utai_errors::ErrorCode;
use utai_protocol::{constants::CORE_AWAY_MS, types::*};

/// When the last session ended, while there is no next one that is ready.
#[derive(Default)]
pub(crate) struct Away(Option<Instant>);
impl Away {
    /// A connection that never became ready was no core, so its end changes nothing.
    pub fn ended(&mut self, was_ready: bool, now: Instant) {
        if was_ready {
            self.0 = Some(now);
        }
    }
    pub fn ready(&mut self) {
        self.0 = None;
    }
    /// Why playback has to wait now. Only a playing transport is held, so this happens once.
    pub fn decide(&self, state: &TransportState, now: Instant) -> Option<Hold> {
        let since = self.0?;
        let limit = Duration::from_millis(CORE_AWAY_MS);
        let over = *state == TransportState::Playing && now.duration_since(since) >= limit;
        over.then(|| Hold {
            error: app_error(
                ErrorCode::AudioCoreAway,
                json!({"seconds":limit.as_secs()}),
                "No core was connected for so long, so playback waits for the next Play.",
            ),
            progress: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TransportState::*;

    const LIMIT: Duration = Duration::from_millis(CORE_AWAY_MS);
    const SHORT: Duration = Duration::from_millis(1);

    #[test]
    fn playback_is_held_when_core_was_away_for_the_whole_time() {
        let end = Instant::now();
        let mut away = Away::default();
        assert_eq!(away.decide(&Playing, end + LIMIT), None);
        away.ended(true, end);
        assert_eq!(away.decide(&Playing, end + LIMIT - SHORT), None);
        let hold = away.decide(&Playing, end + LIMIT).unwrap();
        assert_eq!(hold.error.code, "AUDIO_CORE_AWAY");
        assert_eq!(json!(hold.error.params), json!({"seconds":5}));
        for state in [Stopped, Paused, Held] {
            assert_eq!(away.decide(&state, end + 2 * LIMIT), None, "{state:?}");
        }
    }

    #[test]
    fn a_core_that_is_ready_in_time_ends_the_time_and_its_own_end_begins_a_new_one() {
        let end = Instant::now();
        let back = end + LIMIT - 100 * SHORT;
        let mut away = Away::default();
        away.ended(true, end);
        away.ready();
        assert_eq!(away.decide(&Playing, end + 2 * LIMIT), None);
        away.ended(true, back);
        assert_eq!(away.decide(&Playing, back + LIMIT - SHORT), None);
        assert!(away.decide(&Playing, back + LIMIT).is_some());
    }

    #[test]
    fn a_connection_that_never_was_ready_does_not_count() {
        let end = Instant::now();
        let mut away = Away::default();
        away.ended(false, end);
        assert_eq!(away.decide(&Playing, end + LIMIT), None);
        away.ended(true, end);
        away.ended(false, end + LIMIT - SHORT);
        assert!(away.decide(&Playing, end + LIMIT).is_some());
    }
}
