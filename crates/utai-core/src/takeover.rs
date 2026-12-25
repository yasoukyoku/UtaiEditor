// SPDX-License-Identifier: GPL-3.0-or-later
//! What core does with an audio process that may have worked for another core before, and what it says when audio is gone
//! (docs/dev/core.md, "Taking audio over" and "While audio is away"). Nothing here has a clock or a link.
use std::time::Duration;
use utai_protocol::types::{TransportChanged, TransportState};

/// How long core says that audio comes back.
const AWAY_LIMIT: Duration = Duration::from_secs(30);
/// After so many ends of audio in a row core does not load the project again by itself.
const LOAD_ENDS: u32 = 2;

/// The project of the recorded document. A document without a format has none.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ours {
    pub revision: u64,
    /// Whether what audio has was an earlier state of this document. A lower revision alone does not say that.
    pub same: bool,
    /// Whether it has ended audio too often, so that core keeps it back.
    pub ends_audio: bool,
}
/// How often audio has ended in a row before it had answered to a load of the recorded document.
#[derive(Default)]
pub(crate) struct LoadEnds {
    count: u32,
    /// Whether that is so of the last link, and nobody knows yet whether audio ended with it.
    is_open: bool,
    /// Whether the user wants to try it once more, whatever was before.
    once_more: bool,
}
impl LoadEnds {
    /// The link has ended before the answer to a load.
    pub fn link_ended(&mut self) {
        self.is_open = true;
    }
    /// Audio is there again. If it is a new process, the one before has ended.
    pub fn audio_came(&mut self, is_new: bool) {
        if std::mem::take(&mut self.is_open) && is_new {
            self.count += 1;
            self.once_more = false;
        }
    }
    /// The user wants the project to be sent again. The next end in a load of it is one too many again, so this costs one
    /// restart of audio at most.
    pub fn try_once_more(&mut self) {
        self.once_more = true;
    }
    /// How often, if that was too often.
    pub fn too_often(&self) -> Option<u32> {
        (self.count >= LOAD_ENDS && !self.once_more).then_some(self.count)
    }
}
/// Where an audio process that is new begins: where the sound of the one before ended, and silent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Resume {
    /// Otherwise it is stopped there.
    pub is_paused: bool,
    pub frame: i64,
}
impl Resume {
    /// `last` is the transport as the windows see it while audio is away, and `audio` what the next audio says of itself.
    /// With the epoch of the last one only the link was gone, and audio knows better than core where it is. And if audio
    /// knows of a Stop of the report window that core has not heard of, it begins as after that Stop: at the beginning.
    pub fn of(last: &TransportChanged, audio: &TransportChanged) -> Option<Self> {
        (audio.epoch != last.epoch && audio.stops <= last.stops).then_some(Self {
            is_paused: last.state != TransportState::Stopped,
            frame: last.frame,
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Step {
    Stop,
    /// A project without tracks. Audio plays what it has until it gets something else, also when it cannot load that.
    Empty,
    Seek(i64),
    Pause,
    Project,
}

/// What core sends to audio, in this order, so that audio plays the recorded document or nothing. The project goes also
/// when its revision is the one that audio has: a revision is a count and does not say what is in it.
///
/// `theirs` is the revision of what audio has. At 0 it has no project yet, but one of the core before can still be on its
/// way in it. Without a revision there is nothing in audio that core has to take away.
///
/// The transport comes back before the project, so that a load that is slow or refused does not hold up the place.
pub(crate) fn plan(ours: Option<Ours>, theirs: Option<u64>, resume: Option<Resume>) -> Vec<Step> {
    let foreign = theirs.is_some_and(|theirs| {
        let goes_on = ours.is_some_and(|ours| ours.same && theirs <= ours.revision);
        !goes_on
    });
    let mut plan = vec![];
    if foreign {
        plan.extend([Step::Stop, Step::Empty]);
    }
    if let Some(resume) = resume {
        plan.push(Step::Seek(resume.frame));
        plan.extend(resume.is_paused.then_some(Step::Pause));
    }
    if ours.is_some_and(|ours| !ours.ends_audio) {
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
        let ours = |revision, same| {
            Some(Ours {
                revision,
                same,
                ends_audio: false,
            })
        };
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
            assert_eq!(plan(ours, theirs, None), expected, "{what}");
            // A new audio process gets the place too, behind what is taken away and before the project.
            for (is_paused, place) in [(true, &[Seek(7), Pause][..]), (false, &[Seek(7)])] {
                let resume = Resume {
                    is_paused,
                    frame: 7,
                };
                let taken = expected.iter().filter(|step| **step != Project);
                let project = expected.iter().filter(|step| **step == Project);
                let all: Vec<_> = taken.chain(place).chain(project).copied().collect();
                assert_eq!(plan(ours, theirs, Some(resume)), all, "{what}");
            }
            // One that ends audio stays away, and what audio has of another document goes all the same.
            let ours = ours.map(|ours| Ours {
                ends_audio: true,
                ..ours
            });
            let taken = expected.iter().filter(|step| **step != Project);
            let taken: Vec<_> = taken.copied().collect();
            assert_eq!(plan(ours, theirs, None), taken, "{what}");
        }
    }

    #[test]
    fn a_project_ends_audio_if_a_new_process_comes_after_a_link_that_ended_in_its_load() {
        let mut ends = LoadEnds::default();
        for (is_open, is_new, expected) in [
            // Only the link was gone, or audio ended for another reason.
            (true, false, None),
            (false, true, None),
            (true, true, None),
            (true, false, None),
            (false, true, None),
            (true, true, Some(2)),
            (false, true, Some(2)),
        ] {
            if is_open {
                ends.link_ended();
            }
            ends.audio_came(is_new);
            assert_eq!(ends.too_often(), expected);
        }
        // The user can try it once more, until audio ends in a load again.
        ends.try_once_more();
        ends.audio_came(true);
        assert_eq!(ends.too_often(), None);
        ends.link_ended();
        ends.audio_came(true);
        assert_eq!(ends.too_often(), Some(3));
    }

    #[test]
    fn only_a_new_audio_process_is_brought_to_the_place_where_the_sound_ended() {
        use TransportState::*;
        let transport = |state, frame, epoch, stops| TransportChanged {
            seq: 0,
            state,
            frame,
            epoch,
            stops,
            hold: None,
        };
        let resume = |is_paused, frame| Some(Resume { is_paused, frame });
        for (state, paused) in [
            (Playing, true),
            (Paused, true),
            (Held, true),
            (Stopped, false),
        ] {
            let last = at_rest(&transport(state, 100, 1, 3), 500);
            for (epoch, stops, expected) in [
                // Audio counts the Stops of the report window from 0, or has been told of them again.
                (2, 0, resume(paused, 500)),
                (2, 3, resume(paused, 500)),
                (2, 4, None),
                // Only the link was gone.
                (1, 3, None),
                (1, 4, None),
            ] {
                let audio = transport(Stopped, 0, epoch, stops);
                assert_eq!(
                    Resume::of(&last, &audio),
                    expected,
                    "{last:?} {epoch} {stops}"
                );
            }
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
