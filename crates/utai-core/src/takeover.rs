// SPDX-License-Identifier: GPL-3.0-or-later
//! What core does with an audio process that may have worked for another core before (docs/dev/core.md, "Taking audio
//! over"). Nothing here has a clock or a link.
use std::time::Duration;
use utai_protocol::constants::CORE_AWAY_MS;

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

/// What becomes of a request for audio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Way {
    Go,
    Wait,
    /// There is no audio.
    Gone,
}
/// `started` is how long core has been running. `project` is whether audio has a project of the document, and nothing
/// before audio is described. While the journal is being opened, audio without a project has nothing to play yet.
pub(crate) fn way(started: Duration, project: Option<bool>, opening: bool) -> Way {
    match project {
        Some(project) if project || !opening => Way::Go,
        // Nobody wants to hear a Play that was pressed long ago.
        _ if started < Duration::from_millis(CORE_AWAY_MS) => Way::Wait,
        Some(_) => Way::Go,
        None => Way::Gone,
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
    fn a_request_waits_for_audio_and_for_something_to_play_five_seconds_from_the_start_of_core() {
        let (last, over) = (Duration::from_millis(4999), Duration::from_secs(5));
        for (project, opening, then, later) in [
            (Some(true), true, Way::Go, Way::Go),
            (Some(true), false, Way::Go, Way::Go),
            (Some(false), false, Way::Go, Way::Go),
            (Some(false), true, Way::Wait, Way::Go),
            (None, true, Way::Wait, Way::Gone),
            (None, false, Way::Wait, Way::Gone),
        ] {
            assert_eq!(way(Duration::ZERO, project, opening), then);
            assert_eq!(way(last, project, opening), then);
            assert_eq!(way(over, project, opening), later);
        }
    }
}
