// SPDX-License-Identifier: GPL-3.0-or-later
//! When audio tells core where it plays (docs/dev/audio.md, "Transport, generations and positions"). Nothing here has a
//! clock.
use std::time::{Duration, Instant};
use utai_protocol::types::TransportState;

const INTERVAL: Duration = Duration::from_millis(100);

/// The frame that audio told last, with a state or as a position, and when.
pub(crate) struct Told {
    pub frame: i64,
    pub at: Instant,
}

/// Whether core has to hear of this frame now.
pub(crate) fn position_due(state: &TransportState, frame: i64, last: &Told, now: Instant) -> bool {
    *state == TransportState::Playing
        && frame != last.frame
        && now.duration_since(last.at) >= INTERVAL
}

#[cfg(test)]
mod tests {
    use super::*;
    use TransportState::*;

    #[test]
    fn a_position_is_due_every_100_ms_while_it_plays_and_moves() {
        let at = Instant::now();
        let last = Told { frame: 500, at };
        let short = Duration::from_millis(1);
        assert!(!position_due(&Playing, 5300, &last, at + INTERVAL - short));
        assert!(position_due(&Playing, 5300, &last, at + INTERVAL));
        // A loop goes back.
        assert!(position_due(&Playing, 0, &last, at + INTERVAL));
        assert!(!position_due(&Playing, 500, &last, at + 10 * INTERVAL));
        for state in [Stopped, Paused, Held] {
            assert!(
                !position_due(&state, 5300, &last, at + 10 * INTERVAL),
                "{state:?}"
            );
        }
    }
}
