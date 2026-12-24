// SPDX-License-Identifier: GPL-3.0-or-later
//! What core does with an audio process that may have worked for another core before, and what it says when audio is gone
//! (docs/dev/core.md, "Taking audio over" and "While audio is away"). Nothing here has a clock or a link.
use std::time::Duration;
use utai_protocol::types::{TransportChanged, TransportState};

/// How long core says that audio comes back.
const AWAY_LIMIT: Duration = Duration::from_secs(30);

/// The project of the recorded document. A document without a format has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ours {
    pub revision: u64,
    /// Whether what audio has was an earlier state of this document. A lower revision alone does not say that.
    pub same: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Step {
    Stop,
    /// A project without tracks. Audio plays what it has until it gets something else, also when it cannot load that.
    Empty,
    Project,
}

/// What core sends to audio, in this order, so that audio plays the recorded document or nothing. The project goes also
/// when its revision is the one that audio has: a revision is a count and does not say what is in it.
///
/// `theirs` is the revision of what audio has. At 0 it has no project yet, but one of the core before can still be on its
/// way in it. Without a revision there is nothing in audio that core has to take away.
pub(crate) fn plan(ours: Option<Ours>, theirs: Option<u64>) -> Vec<Step> {
    let foreign = theirs.is_some_and(|theirs| {
        let goes_on = ours.is_some_and(|ours| ours.same && theirs <= ours.revision);
        !goes_on
    });
    let mut plan = vec![];
    if foreign {
        plan.extend([Step::Stop, Step::Empty]);
    }
    if ours.is_some() {
        plan.push(Step::Project);
    }
    plan
}

/// Whether audio has been away for so long that core no longer says that it comes back. `since` is when it went, or when
/// the guardian started it last.
pub(crate) fn is_overdue(now: Duration, since: Duration) -> bool {
    now.saturating_sub(since) >= AWAY_LIMIT
}
/// The transport as the windows see it while audio is away: it stands at `frame`, where audio told of the sound last.
pub(crate) fn at_rest(last: &TransportChanged, frame: i64) -> TransportChanged {
    let state = match last.state {
        TransportState::Stopped => TransportState::Stopped,
        TransportState::Playing | TransportState::Paused | TransportState::Held => {
            TransportState::Paused
        }
    };
    TransportChanged {
        state,
        frame,
        hold: None,
        ..last.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_gets_the_document_and_never_goes_on_with_another_one() {
        use Step::*;
        type Row<'a> = (&'a str, Option<Ours>, Option<u64>, &'a [Step]);
        let ours = |revision, same| Some(Ours { revision, same });
        let all = [Stop, Empty, Project];
        let table: [Row; 11] = [
            ("nothing to take away", ours(5, true), None, &[Project]),
            ("nor of another one", ours(5, false), None, &[Project]),
            ("one on its way", ours(5, true), Some(0), &[Project]),
            ("another one on its way", ours(5, false), Some(0), &all),
            ("the same revision", ours(5, true), Some(5), &[Project]),
            ("a lower one", ours(5, true), Some(4), &[Project]),
            // The end of the document was lost, or the user goes on without the last steps.
            ("a higher one", ours(5, true), Some(6), &all),
            ("another document", ours(5, false), Some(5), &all),
            ("no document", None, Some(5), &[Stop, Empty]),
            ("none, and one on its way", None, Some(0), &[Stop, Empty]),
            ("nothing at all", None, None, &[]),
        ];
        for (what, ours, theirs, expected) in table {
            assert_eq!(plan(ours, theirs), expected, "{what}");
        }
    }

    #[test]
    fn core_believes_for_thirty_seconds_that_audio_comes_back() {
        for (now, since, expected) in [
            (29_999, 0, false),
            (30_000, 0, true),
            (100_000, 70_001, false),
            (100_000, 70_000, true),
        ] {
            let [now, since] = [now, since].map(Duration::from_millis);
            assert_eq!(is_overdue(now, since), expected, "{now:?} {since:?}");
        }
    }
}
