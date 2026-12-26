// SPDX-License-Identifier: GPL-3.0-or-later
//! What waits for audio while there is none (docs/dev/core.md, "While audio is away"). Nothing here has a clock or a link:
//! each time is one since the start of core.
use crate::{
    document::{Asker, Export},
    runtime::FORWARD_LIMIT,
};
use std::{sync::Arc, time::Duration};
use utai_doc::Document;
use utai_protocol::{constants::CORE_AWAY_MS, types::*};

/// How long a request waits for audio.
const PATIENCE: Duration = Duration::from_millis(CORE_AWAY_MS);

/// A request that audio has not got.
pub(crate) enum Waiting {
    /// A `stop` or a `pause` that has its answer already has nobody who waits for one.
    Transport(Option<Asker>, TransportCommand),
    /// With the document that was recorded when it came.
    Export(Export, Arc<Document>),
}
impl Waiting {
    fn is_play(&self) -> bool {
        matches!(self, Self::Transport(_, command) if command.op == TransportOp::Play)
    }
    /// Whether audio can take it now. `project` is whether audio has a project of the document, and nothing before audio is
    /// described. While the journal is being opened, audio without a project has nothing to play yet. A Play has its own
    /// error for an opening that takes longer. `runs` is whether core says that audio runs, which for a new audio process it
    /// does only after the answer to its first project.
    pub fn can_go(&self, now: Duration, project: Option<bool>, opening: bool, runs: bool) -> bool {
        let needs_project = self.is_play() || matches!(self, Self::Export(..));
        project.is_some_and(|has| !needs_project || runs && (has || !opening || now >= PATIENCE))
    }
    /// Who waits for the answer.
    pub fn asker(self) -> Option<Asker> {
        match self {
            Self::Transport(asker, _) => asker,
            Self::Export(export, _) => Some(export.asker),
        }
    }
}

/// The requests in the order in which they came, each with the end of its time.
pub(crate) struct Line {
    waiting: Vec<(Duration, Waiting)>,
    patience: Duration,
}
impl Default for Line {
    fn default() -> Self {
        Self::new(PATIENCE)
    }
}
impl Line {
    /// Only a test of the whole core gives another time than `PATIENCE`.
    pub fn new(patience: Duration) -> Self {
        let waiting = Vec::new();
        Self { waiting, patience }
    }
    /// Until when a request waits that comes now. The shells keep one for a core that is away no longer either, so one that
    /// comes to a young core can have waited there already.
    pub fn until(&self, now: Duration) -> Duration {
        if now < self.patience {
            self.patience
        } else {
            now + self.patience
        }
    }
    /// Gives the request back if there is no room.
    pub fn add(&mut self, until: Duration, request: Waiting) -> Result<(), Waiting> {
        if self.waiting.len() >= FORWARD_LIMIT {
            return Err(request);
        }
        self.waiting.push((until, request));
        Ok(())
    }
    /// Keeps a `stop` or a `pause` that has its answer until some audio takes it, however long that is: the one that was
    /// there can live on. It takes the place of one before it that it makes needless.
    pub fn keep(&mut self, command: TransportCommand) {
        let stops = command.op == TransportOp::Stop;
        self.waiting.retain(|(_, waiting)| {
            !matches!(waiting, Waiting::Transport(None, before) if stops || before.op == command.op)
        });
        let kept = Waiting::Transport(None, command);
        self.waiting.push((Duration::MAX, kept));
    }
    /// The same for one that was lost on its way to audio. It came before all that waits.
    pub fn keep_again(&mut self, command: TransportCommand) {
        let kept = Waiting::Transport(None, command);
        self.waiting.insert(0, (Duration::MAX, kept));
    }
    /// Audio tells a new core the count of the Stops, which a Play before that can lack.
    pub fn know_stops(&mut self, stops: u32) {
        for (_, waiting) in &mut self.waiting {
            if let Waiting::Transport(_, command) = waiting {
                command.stops.get_or_insert(stops);
            }
        }
    }
    /// The Plays, which a `stop` or a `pause` after them takes back.
    pub fn take_plays(&mut self) -> Vec<Waiting> {
        self.take_if(|_, waiting| waiting.is_play())
    }
    /// What is asked of the transport, whose document is gone. A `stop` or a `pause` that has its answer stays.
    pub fn take_commands(&mut self) -> Vec<Waiting> {
        self.take_if(|_, waiting| matches!(waiting, Waiting::Transport(Some(_), _)))
    }
    /// The exports, whose document is gone.
    pub fn take_exports(&mut self) -> Vec<Waiting> {
        self.take_if(|_, waiting| matches!(waiting, Waiting::Export(..)))
    }
    /// What has waited too long. Nobody wants to hear a Play that was pressed long ago.
    pub fn take_late(&mut self, now: Duration) -> Vec<Waiting> {
        self.take_if(|until, _| until <= now)
    }
    /// Everything, with the times.
    pub fn take(&mut self) -> Vec<(Duration, Waiting)> {
        std::mem::take(&mut self.waiting)
    }
    fn take_if(&mut self, goes: impl Fn(Duration, &Waiting) -> bool) -> Vec<Waiting> {
        let gone = self
            .waiting
            .extract_if(.., |(until, waiting)| goes(*until, waiting));
        gone.map(|(_, waiting)| waiting).collect()
    }
    /// A session has ended, and with it everybody who waits for what it asked for. Returns the exports that nobody gets now.
    pub fn leave(&mut self, session: u64) -> Vec<Export> {
        let gone = self.take_if(|_, waiting| {
            let asker = match waiting {
                Waiting::Transport(asker, _) => asker.as_ref(),
                Waiting::Export(export, _) => Some(&export.asker),
            };
            asker.is_some_and(|asker| asker.session == session)
        });
        let exports = gone.into_iter().filter_map(|waiting| match waiting {
            Waiting::Transport(..) => None,
            Waiting::Export(export, _) => Some(export),
        });
        exports.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use utai_ipc::Id;

    fn ms(time: u64) -> Duration {
        Duration::from_millis(time)
    }
    fn asker(session: u64) -> Asker {
        let id = Id::Number(1);
        Asker { session, id }
    }
    fn command(op: TransportOp) -> TransportCommand {
        TransportCommand {
            seq: 0,
            op,
            frame: None,
            r#loop: None,
            stops: None,
        }
    }
    fn request(session: u64, op: TransportOp) -> Waiting {
        Waiting::Transport(Some(asker(session)), command(op))
    }
    fn export(session: u64) -> Waiting {
        let request = ExportStart {
            output_path: String::new(),
            format: ExportFormat::Wav,
            bit_depth: 24,
            sample_format: SampleFormat::Int,
            range_frames: None,
            include_metronome: false,
        };
        let export = Export {
            asker: asker(session),
            at: Instant::now(),
            request,
        };
        Waiting::Export(export, Arc::default())
    }
    /// Who waits for what; a kept command has no session.
    fn says(waiting: Vec<Waiting>) -> Vec<String> {
        let word = |waiting: Waiting| match waiting {
            Waiting::Transport(Some(asker), command) => {
                format!("{:?} {}", command.op, asker.session)
            }
            Waiting::Transport(None, command) => format!("{:?} kept", command.op),
            Waiting::Export(export, _) => format!("export {}", export.asker.session),
        };
        waiting.into_iter().map(word).collect()
    }
    fn all(line: &mut Line) -> Vec<String> {
        says(
            line.take()
                .into_iter()
                .map(|(_, waiting)| waiting)
                .collect(),
        )
    }

    #[test]
    fn a_play_and_an_export_wait_for_something_to_play_and_the_rest_only_for_audio() {
        for (project, opening, others, before, after) in [
            (Some(true), true, true, true, true),
            (Some(true), false, true, true, true),
            (Some(false), false, true, true, true),
            (Some(false), true, true, false, true),
            (None, true, false, false, false),
            (None, false, false, false, false),
        ] {
            for now in [0, 4999, 5000] {
                let expected = if now < 5000 { before } else { after };
                let can_go =
                    |waiting: Waiting, runs| waiting.can_go(ms(now), project, opening, runs);
                for waiting in [|| request(1, TransportOp::Play), || export(1)] {
                    assert_eq!(can_go(waiting(), true), expected);
                    assert!(!can_go(waiting(), false));
                }
                for op in [TransportOp::Stop, TransportOp::Pause, TransportOp::Seek] {
                    for runs in [true, false] {
                        assert_eq!(can_go(request(1, op.clone()), runs), others);
                    }
                }
            }
        }
    }

    #[test]
    fn a_request_waits_five_seconds_and_in_a_young_core_until_it_is_five_seconds_old() {
        for (now, until) in [
            (0, 5000),
            (4000, 5000),
            (4999, 5000),
            (5000, 10_000),
            (7000, 12_000),
        ] {
            assert_eq!(Line::default().until(ms(now)), ms(until), "{now}");
        }
        let mut line = Line::default();
        for (session, now) in [(1, 4000), (2, 5000)] {
            let play = request(session, TransportOp::Play);
            assert!(line.add(line.until(ms(now)), play).is_ok());
        }
        assert_eq!(says(line.take_late(ms(4999))), [""; 0]);
        assert_eq!(says(line.take_late(ms(5000))), ["Play 1"]);
        assert_eq!(says(line.take_late(ms(9999))), [""; 0]);
        assert_eq!(says(line.take_late(ms(10_000))), ["Play 2"]);
    }

    #[test]
    fn a_stop_takes_back_the_plays_before_it_and_is_kept_until_audio_takes_it() {
        use TransportOp::*;
        let line_of = |ops: &[TransportOp]| {
            let mut line = Line::default();
            for op in ops {
                if matches!(op, Stop | Pause) {
                    line.take_plays();
                    line.keep(command(op.clone()));
                } else {
                    assert!(line.add(ms(5000), request(1, op.clone())).is_ok());
                }
            }
            line
        };
        for (ops, expected) in [
            (&[Play, Seek, Stop][..], &["Seek 1", "Stop kept"][..]),
            (&[Stop, Play], &["Stop kept", "Play 1"]),
            (&[Play, Pause, Play], &["Pause kept", "Play 1"]),
            // Pause after Stop leaves the transport paused at the place of the Stop.
            (&[Stop, Pause], &["Stop kept", "Pause kept"]),
            (&[Pause, Seek, Stop, Stop], &["Seek 1", "Stop kept"]),
            (&[Pause, Pause], &["Pause kept"]),
        ] {
            assert_eq!(all(&mut line_of(ops)), expected, "{ops:?}");
        }
        let mut line = line_of(&[Seek, Stop, Seek]);
        line.keep_again(command(Pause));
        assert_eq!(says(line.take_late(ms(5000))), ["Seek 1", "Seek 1"]);
        assert_eq!(says(line.take_late(ms(3_600_000))), [""; 0]);
        assert_eq!(all(&mut line), ["Pause kept", "Stop kept"]);
    }

    #[test]
    fn a_session_that_ends_takes_what_it_asked_for_with_it_but_not_a_kept_stop() {
        let mut line = Line::default();
        line.keep(command(TransportOp::Stop));
        for waiting in [
            request(1, TransportOp::Play),
            request(2, TransportOp::Seek),
            export(1),
            export(2),
        ] {
            assert!(line.add(ms(5000), waiting).is_ok());
        }
        let dropped = line.leave(1).into_iter();
        let dropped = dropped.map(|export| Waiting::Export(export, Arc::default()));
        assert_eq!(says(dropped.collect()), ["export 1"]);
        assert_eq!(says(line.take_exports()), ["export 2"]);
        assert_eq!(all(&mut line), ["Stop kept", "Seek 2"]);
    }

    #[test]
    fn another_document_takes_the_commands_out_but_neither_a_kept_stop_nor_an_export() {
        let mut line = Line::default();
        for waiting in [
            request(1, TransportOp::Play),
            export(1),
            request(2, TransportOp::Seek),
        ] {
            assert!(line.add(ms(5000), waiting).is_ok());
        }
        line.keep(command(TransportOp::Pause));
        assert_eq!(says(line.take_commands()), ["Play 1", "Seek 2"]);
        assert_eq!(all(&mut line), ["export 1", "Pause kept"]);
    }

    #[test]
    fn a_full_line_takes_nothing_more_but_a_stop() {
        let mut line = Line::default();
        let seek = || request(1, TransportOp::Seek);
        for _ in 0..FORWARD_LIMIT {
            assert!(line.add(ms(5000), seek()).is_ok());
        }
        assert!(line.add(ms(5000), seek()).is_err());
        line.keep(command(TransportOp::Stop));
        assert_eq!(all(&mut line)[FORWARD_LIMIT..], ["Stop kept"]);
    }
}
