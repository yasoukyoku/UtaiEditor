// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure document model. All mutation passes through validated commands.
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use utai_protocol::{constants::TEST_SAMPLE_RATE_HZ, types as wire};

mod commands;
mod replay;
mod template;
pub use commands::{OPERATIONS, absolute_windows_path, invalid_command, valid_uuid};
pub use replay::Replay;

/// Document tick resolution (ADR-0007 item 16).
pub const TICKS_PER_QUARTER: i64 = 480;
/// Largest integer represented exactly by the JSON contract's number type.
pub const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
/// Candidate initial tempo and test-project default.
pub const DEFAULT_BPM: f64 = 120.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackKind {
    pub name: &'static str,
    pub holds_clips: bool,
}
pub const TRACK_KINDS: &[TrackKind] = &[
    TrackKind {
        name: "audio",
        holds_clips: true,
    },
    TrackKind {
        name: "vocal",
        holds_clips: false,
    },
];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub clip_id: String,
    pub source_path: String,
    pub source_start_frame: i64,
    pub length_frames: i64,
    pub timeline_start_tick: i64,
    pub gain_db: f64,
    pub fade_in_frames: u64,
    pub fade_out_frames: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub track_id: String,
    pub name: String,
    pub kind: String,
    pub gain_db: f64,
    pub pan: f64,
    pub mute: bool,
    pub clips: Vec<Clip>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample_rate_hz: Option<u32>,
    tempo_map: Vec<wire::Tempo>,
    meter_map: Vec<wire::Meter>,
    tracks: Vec<Track>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            revision: 0,
            sample_rate_hz: None,
            tempo_map: vec![wire::Tempo {
                tick: 0,
                bpm: DEFAULT_BPM,
            }],
            meter_map: vec![wire::Meter {
                bar: 0,
                num: 4,
                den: 4,
            }],
            tracks: vec![],
        }
    }
}

/// The only tick-to-frame conversion. Candidate rounding is half away from zero.
pub fn tick_to_frame(tick: i64, tempo_map: &[wire::Tempo], sample_rate_hz: u32) -> Option<i64> {
    let [tempo] = tempo_map else { return None };
    if tempo.tick != 0 || !tempo.bpm.is_finite() || tempo.bpm <= 0.0 || sample_rate_hz == 0 {
        return None;
    }
    let frame = (tick as f64 * 60.0 * f64::from(sample_rate_hz)
        / (TICKS_PER_QUARTER as f64 * tempo.bpm))
        .round();
    if !frame.is_finite() || frame.abs() > MAX_SAFE_INTEGER as f64 {
        return None;
    }
    Some(frame as i64)
}

impl Document {
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn sample_rate_hz(&self) -> Option<u32> {
        self.sample_rate_hz
    }
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }
    pub fn tempo_map(&self) -> &[wire::Tempo] {
        &self.tempo_map
    }
    pub fn meter_map(&self) -> &[wire::Meter] {
        &self.meter_map
    }

    /// Applies atomically, including validation of caller-supplied or generated ids.
    /// Resolved commands replay without consulting the id source.
    pub fn apply(
        &mut self,
        command: &wire::DocCommand,
        ids: &mut dyn FnMut() -> String,
    ) -> Result<wire::DocCommand, wire::ErrorObject> {
        let (next, resolved) = self.after(command, ids)?;
        *self = next;
        Ok(resolved)
    }

    /// The document after this command, and the resolved command, as `apply` makes them. This one stays as it is.
    pub fn after(
        &self,
        command: &wire::DocCommand,
        ids: &mut dyn FnMut() -> String,
    ) -> Result<(Self, wire::DocCommand), wire::ErrorObject> {
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| invalid_command(&command.op, "revision space exhausted"))?;
        let mut next = self.clone();
        let resolved = next.apply_inner(command, ids, &Document::has_id)?;
        next.revision = revision;
        Ok((next, resolved))
    }

    pub fn snapshot(&self) -> wire::DocSnapshot {
        wire::DocSnapshot {
            revision: self.revision,
            tracks: self
                .tracks
                .iter()
                .map(|t| wire::TrackSummary {
                    track_id: t.track_id.clone(),
                    name: t.name.clone(),
                })
                .collect(),
            // Who keeps the document in a file fills it in.
            set_aside: None,
        }
    }

    /// Frame views exist once a project format is available.
    pub fn graph(&self) -> Option<wire::Graph> {
        let rate = self.sample_rate_hz?;
        Some(wire::Graph {
            tracks: self
                .tracks
                .iter()
                .map(|t| {
                    Some(wire::Track {
                        track_id: t.track_id.clone(),
                        gain_db: t.gain_db,
                        pan: t.pan,
                        mute: t.mute,
                        clips: t
                            .clips
                            .iter()
                            .map(|c| {
                                Some(wire::Clip {
                                    clip_id: c.clip_id.clone(),
                                    source_path: c.source_path.clone(),
                                    source_start_frame: c.source_start_frame,
                                    timeline_start_frame: tick_to_frame(
                                        c.timeline_start_tick,
                                        &self.tempo_map,
                                        rate,
                                    )?,
                                    length_frames: c.length_frames,
                                    gain_db: c.gain_db,
                                    fade_in_frames: c.fade_in_frames,
                                    fade_out_frames: c.fade_out_frames,
                                })
                            })
                            .collect::<Option<Vec<_>>>()?,
                    })
                })
                .collect::<Option<Vec<_>>>()?,
            buses: vec![],
            sends: vec![],
            inserts: vec![],
        })
    }

    pub fn load_project(&self) -> Option<wire::LoadProject> {
        Some(wire::LoadProject {
            revision: self.revision,
            sample_rate_hz: self.sample_rate_hz?,
            tempo_map: self.tempo_map.clone(),
            meter_map: self.meter_map.clone(),
            graph: self.graph()?,
            metronome: wire::Metronome {
                enabled: false,
                include_in_export: false,
            },
        })
    }

    pub fn content_end(&self) -> i64 {
        self.graph()
            .into_iter()
            .flat_map(|g| g.tracks)
            .flat_map(|t| t.clips)
            .map(|c| c.timeline_start_frame + c.length_frames)
            .max()
            .unwrap_or(0)
    }

    /// Replaces content atomically through the same command path, preserving revision monotonicity.
    pub fn new_test_project(
        &mut self,
        request: &wire::TestProject,
    ) -> Result<(), wire::ErrorObject> {
        template::replace(self, request)
    }
}

fn error(code: &str, params: Value, detail: impl Into<String>) -> wire::ErrorObject {
    wire::ErrorObject {
        code: code.into(),
        params: serde_json::from_value::<BTreeMap<String, Value>>(params)
            .expect("object parameters"),
        english_detail: detail.into(),
    }
}

fn target_not_found(target: &str) -> wire::ErrorObject {
    error(
        "DOC_TARGET_NOT_FOUND",
        json!({"target": target}),
        "The document target does not exist.",
    )
}

#[cfg(test)]
mod tests;
