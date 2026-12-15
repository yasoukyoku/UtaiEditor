// SPDX-License-Identifier: GPL-3.0-or-later
//! Prepared graph and deterministic frame-domain mixer.
use std::sync::Arc;
use utai_audio_decode::Decoded;
pub struct Project {
    pub revision: u64,
    pub sample_rate: u32,
    pub tracks: Vec<Track>,
}
pub struct Track {
    pub id: String,
    pub gain: f32,
    pub pan: [f32; 2],
    pub mute: bool,
    pub clips: Vec<Clip>,
}
pub struct Clip {
    pub id: String,
    pub source: Arc<Decoded>,
    pub source_start: i64,
    pub start: i64,
    pub length: i64,
    pub gain: f32,
    pub fade_in: u64,
    pub fade_out: u64,
}
pub fn gain(db: f64) -> f32 {
    if db == 0.0 {
        1.0
    } else {
        10_f64.powf(db.min(24.0) / 20.0) as f32
    }
}
pub fn pan(value: f64) -> [f32; 2] {
    let p = value.clamp(-1.0, 1.0);
    [
        if p >= 0.0 { (1.0 - p) as f32 } else { 1.0 },
        if p <= 0.0 { (1.0 + p) as f32 } else { 1.0 },
    ]
}
/// Renders complete stereo frames. An odd trailing sample is set to silence.
pub fn render(project: &Project, start: i64, dest: &mut [f32]) {
    dest.fill(0.0);
    for (offset, frame) in dest.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let Some(t) = start.checked_add(offset as i64) else {
            continue;
        };
        if !(0..i64::MAX - crate::rt::BLOCK_FRAMES as i64).contains(&t) {
            continue;
        }
        let mut master = [0.0_f32; 2];
        for track in &project.tracks {
            if track.mute {
                continue;
            }
            let mut bus = [0.0_f32; 2];
            for clip in &track.clips {
                let Some(k) = t.checked_sub(clip.start) else {
                    continue;
                };
                if k < 0 || k >= clip.length {
                    continue;
                }
                let fade_in = if clip.fade_in == 0 {
                    1.0
                } else {
                    (k as f64 / clip.fade_in as f64).min(1.0)
                };
                let fade_out = if clip.fade_out == 0 {
                    1.0
                } else {
                    ((clip.length - 1 - k) as f64 / clip.fade_out as f64).min(1.0)
                };
                let fade = (fade_in * fade_out) as f32;
                let Some(source_frame) = clip
                    .source_start
                    .checked_add(k)
                    .and_then(|v| usize::try_from(v).ok())
                else {
                    continue;
                };
                let channels = usize::from(clip.source.channels);
                let Some(index) = source_frame.checked_mul(channels) else {
                    continue;
                };
                let Some(&left) = clip.source.samples.get(index) else {
                    continue;
                };
                let right = if channels == 1 {
                    left
                } else {
                    *clip.source.samples.get(index + 1).unwrap_or(&0.0)
                };
                bus[0] += left * clip.gain * fade;
                bus[1] += right * clip.gain * fade;
            }
            master[0] += bus[0] * track.gain * track.pan[0];
            master[1] += bus[1] * track.gain * track.pan[1];
        }
        frame.copy_from_slice(&master);
    }
}
/// Every playback block covers consecutive frames and ends before a loop wrap.
pub fn playback_span(frame: i64, range: Option<&utai_protocol::types::Loop>) -> (i64, usize, i64) {
    if let Some(range) = range.filter(|r| {
        r.enabled && r.start_frame >= 0 && r.start_frame < r.end_frame && frame < r.end_frame
    }) {
        let frames = range
            .end_frame
            .saturating_sub(frame)
            .min(crate::rt::BLOCK_FRAMES as i64) as usize;
        let end = frame.saturating_add(frames as i64);
        return (
            frame,
            frames,
            if end == range.end_frame {
                range.start_frame
            } else {
                end
            },
        );
    }
    (
        frame,
        crate::rt::BLOCK_FRAMES,
        frame.saturating_add(crate::rt::BLOCK_FRAMES as i64),
    )
}
#[cfg(test)]
mod tests;
