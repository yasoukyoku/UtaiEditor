// SPDX-License-Identifier: GPL-3.0-or-later
//! A document as commands, and back.
use super::*;
use std::collections::HashSet;
use wire::{DocCommand, ErrorObject};

/// Makes a document out of the commands that `Document::apply` and `Document::commands` give out, by the rules of
/// `apply`. For the sake of long journals it works in place, without a copy for each command, and has the used ids in
/// a set.
#[derive(Default)]
pub struct Replay {
    document: Document,
    used: HashSet<String>,
}

impl Replay {
    /// A command that adds something without an id fails: a new id would make another document.
    ///
    /// A command that fails can leave a part of itself behind. The caller then drops this `Replay`.
    pub fn apply(&mut self, command: &DocCommand) -> Result<(), ErrorObject> {
        let Self { document, used } = self;
        let id = command.target_id.as_deref().unwrap_or_default();
        match command.op.as_str() {
            "track.remove" => {
                for track in document.tracks.iter().filter(|t| t.track_id == id) {
                    used.remove(id);
                    for clip in &track.clips {
                        used.remove(&clip.clip_id);
                    }
                }
            }
            "clip.remove" => {
                used.remove(id);
            }
            _ => {}
        }
        document.apply_inner(command, &mut String::new, &|_, id| used.contains(id))?;
        if matches!(command.op.as_str(), "track.add" | "clip.add") {
            used.insert(id.into());
        }
        Ok(())
    }

    /// The document, with the revision that it had after the last command: a replay does not count.
    pub fn finish(self, revision: u64) -> Document {
        Document {
            revision,
            ..self.document
        }
    }
}

impl Document {
    /// The commands that make this document out of an empty one, all but its revision.
    ///
    /// Each struct is taken apart by all of its fields, so that a new field does not compile until somebody decides
    /// here how it comes back.
    pub fn commands(&self) -> impl Iterator<Item = DocCommand> {
        let Document {
            revision: _,
            sample_rate_hz,
            tempo_map,
            // No command changes the meter.
            meter_map: _,
            tracks,
        } = self;
        // Rate and tempo come from one command, which sets one tempo at tick 0.
        let format = sample_rate_hz.iter().zip(tempo_map).map(|(rate, tempo)| {
            let wire::Tempo { tick: _, bpm } = tempo;
            command(
                "project.setFormat",
                None,
                json!({"sampleRateHz": rate, "bpm": bpm}),
            )
        });
        format.chain(tracks.iter().flat_map(track_commands))
    }
}

fn track_commands(track: &Track) -> impl Iterator<Item = DocCommand> {
    let Track {
        track_id,
        name,
        kind,
        gain_db,
        pan,
        mute,
        clips,
    } = track;
    let add = json!({"name": name, "kind": kind});
    let set = json!({"gainDb": gain_db, "pan": pan, "mute": mute});
    [
        command("track.add", Some(track_id), add),
        command("track.set", Some(track_id), set),
    ]
    .into_iter()
    .chain(clips.iter().map(move |clip| {
        let Clip {
            clip_id,
            source_path,
            source_start_frame,
            length_frames,
            timeline_start_tick,
            gain_db,
            fade_in_frames,
            fade_out_frames,
        } = clip;
        command(
            "clip.add",
            Some(clip_id),
            json!({
                "trackId": track_id,
                "sourcePath": source_path,
                "sourceStartFrame": source_start_frame,
                "timelineStartTick": timeline_start_tick,
                "lengthFrames": length_frames,
                "gainDb": gain_db,
                "fadeInFrames": fade_in_frames,
                "fadeOutFrames": fade_out_frames,
            }),
        )
    }))
}

fn command(op: &str, target_id: Option<&String>, fields: Value) -> DocCommand {
    DocCommand {
        op: op.into(),
        target_id: target_id.cloned(),
        fields: serde_json::from_value(fields).expect("command fields"),
    }
}
