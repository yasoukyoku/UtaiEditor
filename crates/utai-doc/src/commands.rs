// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use wire::{DocCommand, ErrorObject};

pub fn invalid_command(op: &str, detail: impl Into<String>) -> ErrorObject {
    error("DOC_COMMAND_INVALID", json!({"op":op}), detail)
}

pub fn valid_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

/// Windows syntax only: no filesystem access or normalization.
pub fn absolute_windows_path(path: &str) -> bool {
    if path.contains('\0') {
        return false;
    }
    let bytes = path.as_bytes();
    let separator = |b| b == b'\\' || b == b'/';
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && separator(bytes[2])
    {
        return true;
    }
    if let Some(rest) = path.strip_prefix("\\\\?\\") {
        if let Some(unc) = rest.strip_prefix("UNC\\") {
            return unc_root(unc);
        }
        let b = rest.as_bytes();
        return (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && separator(b[2]))
            || (rest.starts_with("Volume{") && rest.contains("}\\"));
    }
    path.strip_prefix("\\\\").is_some_and(unc_root) || path.strip_prefix("//").is_some_and(unc_root)
}

fn unc_root(rest: &str) -> bool {
    let mut parts = rest.split(['\\', '/']);
    let server = parts.next().unwrap_or_default();
    !server.is_empty()
        && server != "."
        && server != "?"
        && parts.next().is_some_and(|share| !share.is_empty())
}

pub(super) struct Fields<'a> {
    command: &'a DocCommand,
}
impl<'a> Fields<'a> {
    pub fn new(command: &'a DocCommand, allowed: &[&str]) -> Result<Self, ErrorObject> {
        for key in command.fields.keys() {
            if !allowed.contains(&key.as_str()) {
                return Err(invalid_command(&command.op, format!("unknown field {key}")));
            }
        }
        Ok(Self { command })
    }
    fn bad(&self, key: &str) -> ErrorObject {
        invalid_command(
            &self.command.op,
            format!("missing, mistyped or out-of-range field {key}"),
        )
    }
    pub fn string(&self, key: &str) -> Result<&str, ErrorObject> {
        self.command
            .fields
            .get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| self.bad(key))
    }
    pub fn integer(&self, key: &str, min: i64) -> Result<i64, ErrorObject> {
        self.command
            .fields
            .get(key)
            .and_then(Value::as_i64)
            .filter(|n| *n >= min && *n <= MAX_SAFE_INTEGER)
            .ok_or_else(|| self.bad(key))
    }
    pub fn number(&self, key: &str, valid: impl Fn(f64) -> bool) -> Result<f64, ErrorObject> {
        self.command
            .fields
            .get(key)
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite() && valid(*n))
            .ok_or_else(|| self.bad(key))
    }
    fn name(&self) -> Result<String, ErrorObject> {
        let name = self.string("name")?;
        if !(1..=128).contains(&name.chars().count()) {
            return Err(self.bad("name"));
        }
        Ok(name.into())
    }
    fn optional_integer(&self, key: &str) -> Result<u64, ErrorObject> {
        if !self.command.fields.contains_key(key) {
            return Ok(0);
        }
        self.command
            .fields
            .get(key)
            .and_then(Value::as_u64)
            .filter(|n| *n <= MAX_SAFE_INTEGER as u64)
            .ok_or_else(|| self.bad(key))
    }
    fn gain(&self) -> Result<f64, ErrorObject> {
        if !self.command.fields.contains_key("gainDb") {
            return Ok(0.0);
        }
        self.number("gainDb", |n| n <= 24.0)
    }
    fn target(&self) -> Result<&str, ErrorObject> {
        self.command
            .target_id
            .as_deref()
            .filter(|id| valid_uuid(id))
            .ok_or_else(|| self.bad("targetId"))
    }
}

/// Every operation of a document command.
pub const OPERATIONS: [&str; 6] = [
    "project.setFormat",
    "track.add",
    "track.remove",
    "track.set",
    "clip.add",
    "clip.remove",
];

/// Whether a document has this id already.
type Taken<'a> = &'a dyn Fn(&Document, &str) -> bool;

impl Document {
    pub(super) fn has_id(&self, id: &str) -> bool {
        self.tracks
            .iter()
            .any(|t| t.track_id == id || t.clips.iter().any(|c| c.clip_id == id))
    }
    fn added_id(
        &self,
        command: &DocCommand,
        ids: &mut dyn FnMut() -> String,
        taken: Taken,
    ) -> Result<String, ErrorObject> {
        let id = command.target_id.clone().unwrap_or_else(ids);
        if !valid_uuid(&id) || taken(self, &id) {
            return Err(invalid_command(
                &command.op,
                "targetId must be an unused lowercase UUID",
            ));
        }
        Ok(id)
    }
    pub(super) fn apply_inner(
        &mut self,
        command: &DocCommand,
        ids: &mut dyn FnMut() -> String,
        taken: Taken,
    ) -> Result<DocCommand, ErrorObject> {
        let mut resolved = command.clone();
        // Looked up in the list, so that an operation that is missing there does not work at all.
        let known = OPERATIONS.into_iter().find(|op| *op == command.op);
        match known.unwrap_or_default() {
            "project.setFormat" => {
                let f = Fields::new(command, &["sampleRateHz", "bpm"])?;
                if command.target_id.is_some() {
                    return Err(f.bad("targetId"));
                }
                let rate = f.integer("sampleRateHz", 8000)?;
                if rate > 384000 {
                    return Err(f.bad("sampleRateHz"));
                }
                let bpm = f.number("bpm", |n| n > 0.0 && n <= 1000.0)?;
                if self.tracks.iter().any(|t| !t.clips.is_empty()) {
                    return Err(invalid_command(
                        &command.op,
                        "format cannot change while clips exist",
                    ));
                }
                self.sample_rate_hz = Some(rate as u32);
                self.tempo_map = vec![wire::Tempo { tick: 0, bpm }];
            }
            "track.add" => {
                let f = Fields::new(command, &["name", "kind"])?;
                let name = f.name()?;
                let kind = f.string("kind")?;
                if !TRACK_KINDS.iter().any(|k| k.name == kind) {
                    return Err(f.bad("kind"));
                }
                let id = self.added_id(command, ids, taken)?;
                self.tracks.push(Track {
                    track_id: id.clone(),
                    name,
                    kind: kind.into(),
                    gain_db: 0.0,
                    pan: 0.0,
                    mute: false,
                    clips: vec![],
                });
                resolved.target_id = Some(id);
            }
            "track.remove" => {
                let f = Fields::new(command, &[])?;
                let id = f.target()?;
                let index = self
                    .tracks
                    .iter()
                    .position(|t| t.track_id == id)
                    .ok_or_else(|| target_not_found(id))?;
                self.tracks.remove(index);
            }
            "track.set" => {
                let f = Fields::new(command, &["name", "gainDb", "pan", "mute"])?;
                let id = f.target()?;
                let track = self
                    .tracks
                    .iter_mut()
                    .find(|t| t.track_id == id)
                    .ok_or_else(|| target_not_found(id))?;
                if command.fields.is_empty() {
                    return Err(invalid_command(
                        &command.op,
                        "track.set needs at least one field",
                    ));
                }
                if command.fields.contains_key("name") {
                    track.name = f.name()?;
                }
                if command.fields.contains_key("gainDb") {
                    track.gain_db = f.gain()?;
                }
                if command.fields.contains_key("pan") {
                    track.pan = f.number("pan", |n| (-1.0..=1.0).contains(&n))?;
                }
                if let Some(value) = command.fields.get("mute") {
                    track.mute = value.as_bool().ok_or_else(|| f.bad("mute"))?;
                }
            }
            "clip.add" => {
                let f = Fields::new(
                    command,
                    &[
                        "trackId",
                        "sourcePath",
                        "sourceStartFrame",
                        "timelineStartTick",
                        "lengthFrames",
                        "gainDb",
                        "fadeInFrames",
                        "fadeOutFrames",
                    ],
                )?;
                let track_id = f.string("trackId")?;
                if !valid_uuid(track_id) {
                    return Err(f.bad("trackId"));
                }
                let index = self
                    .tracks
                    .iter()
                    .position(|t| t.track_id == track_id)
                    .ok_or_else(|| target_not_found(track_id))?;
                if self.sample_rate_hz.is_none() {
                    return Err(invalid_command(
                        &command.op,
                        "format must be set before adding a clip",
                    ));
                }
                if !TRACK_KINDS
                    .iter()
                    .any(|k| k.name == self.tracks[index].kind && k.holds_clips)
                {
                    return Err(invalid_command(&command.op, "track kind cannot hold clips"));
                }
                let source_path = f.string("sourcePath")?;
                if !absolute_windows_path(source_path) {
                    return Err(f.bad("sourcePath"));
                }
                let source_start_frame = f.integer("sourceStartFrame", 0)?;
                let timeline_start_tick = f.integer("timelineStartTick", 0)?;
                let length_frames = f.integer("lengthFrames", 1)?;
                let start_frame = tick_to_frame(
                    timeline_start_tick,
                    &self.tempo_map,
                    self.sample_rate_hz.expect("checked format"),
                )
                .ok_or_else(|| f.bad("timelineStartTick"))?;
                if start_frame
                    .checked_add(length_frames)
                    .is_none_or(|end| end > MAX_SAFE_INTEGER)
                {
                    return Err(invalid_command(
                        &command.op,
                        "clip end exceeds the largest safe integer of the contract",
                    ));
                }
                let gain_db = f.gain()?;
                let fade_in_frames = f.optional_integer("fadeInFrames")?;
                let fade_out_frames = f.optional_integer("fadeOutFrames")?;
                if fade_in_frames
                    .checked_add(fade_out_frames)
                    .is_none_or(|n| n > length_frames as u64)
                {
                    return Err(invalid_command(
                        &command.op,
                        "fade sum exceeds lengthFrames",
                    ));
                }
                let id = self.added_id(command, ids, taken)?;
                self.tracks[index].clips.push(Clip {
                    clip_id: id.clone(),
                    source_path: source_path.into(),
                    source_start_frame,
                    timeline_start_tick,
                    length_frames,
                    gain_db,
                    fade_in_frames,
                    fade_out_frames,
                });
                resolved.target_id = Some(id);
                resolved.fields.insert("gainDb".into(), json!(gain_db));
                resolved
                    .fields
                    .insert("fadeInFrames".into(), json!(fade_in_frames));
                resolved
                    .fields
                    .insert("fadeOutFrames".into(), json!(fade_out_frames));
            }
            "clip.remove" => {
                let f = Fields::new(command, &[])?;
                let id = f.target()?;
                let (track, clip) = self
                    .tracks
                    .iter()
                    .enumerate()
                    .find_map(|(t, track)| {
                        track
                            .clips
                            .iter()
                            .position(|c| c.clip_id == id)
                            .map(|c| (t, c))
                    })
                    .ok_or_else(|| target_not_found(id))?;
                self.tracks[track].clips.remove(clip);
            }
            _ => return Err(invalid_command(&command.op, "unknown document operation")),
        }
        Ok(resolved)
    }
}
