// SPDX-License-Identifier: GPL-3.0-or-later
//! An independent float32 stereo WAV reader and exact sample-bit judge.
use crate::{Deadline, Result};
use std::{fs, path::Path};
use utai_audio_wav::{Encoder, SampleFormat, Spec, WavWriter};

pub const RATE: u32 = 48_000;

/// SplitMix64's signed 24-bit integer part, scaled by exactly 2^-29.
pub fn noise(frames: usize) -> Vec<f32> {
    let mut state = 1_u64;
    let mut samples = Vec::new();
    let mut previous: Option<[i32; 2]> = None;
    for _ in 0..frames {
        let mut frame = [0_i32; 2];
        for sample in &mut frame {
            state = state.wrapping_add(0x9e3779b97f4a7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
            z ^= z >> 31;
            *sample = (z >> 40) as i32 - 8_388_608;
        }
        if previous == Some(frame) {
            frame[1] ^= 1;
        }
        previous = Some(frame);
        samples.extend(frame.map(|n| n as f32 * (1.0 / 536_870_912.0)));
    }
    samples
}

pub fn write(path: &Path, rate: u32, samples: &[f32], wait: &Deadline) -> Result<()> {
    if !samples.len().is_multiple_of(2) {
        return Err(wait.fail("stereo sample count is odd"));
    }
    let mut writer = WavWriter::create(
        path,
        Spec {
            sample_rate: rate,
            channels: 2,
            format: SampleFormat::Float32,
        },
        (samples.len() / 2) as u64,
    )
    .map_err(|e| wait.os("create WAV", e))?;
    writer
        .write_frames(samples)
        .map_err(|e| wait.os("write WAV frames", e))?;
    writer.finish().map_err(|e| wait.os("finish WAV", e))
}
pub fn fixture(path: &Path, frames: usize, wait: &Deadline) -> Result<()> {
    write(path, RATE, &noise(frames), wait)
}

/// Float32 stereo only: the reader accepts no other layout.
#[derive(Clone, Debug)]
pub struct Wav {
    pub rate: u32,
    pub bits: Vec<u32>,
}
impl Wav {
    pub fn frames(&self) -> usize {
        self.bits.len() / 2
    }
    pub fn read(path: &Path, wait: &Deadline) -> Result<Self> {
        let bytes = fs::read(path).map_err(|e| wait.os("read WAV", e))?;
        Self::parse(&bytes, wait)
    }
    /// Each check has its own message. Every read lies in a range that an earlier check found
    /// inside the file, so a short or lying header is an error and never a panic.
    pub fn parse(bytes: &[u8], wait: &Deadline) -> Result<Self> {
        let u16_at = |offset: usize| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        let u32_at = |offset: usize| {
            u32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ])
        };
        if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err(wait.fail("not a RIFF WAVE file"));
        }
        let riff = u64::from(u32_at(4)) + 8;
        if riff != bytes.len() as u64 {
            return Err(wait.fail(format!(
                "RIFF size gives {riff} bytes, the file has {}: unfinished or truncated",
                bytes.len()
            )));
        }
        let (mut format, mut fact, mut data) = (None, None, None);
        let mut offset = 12;
        while offset + 8 <= bytes.len() {
            let length = u32_at(offset + 4) as usize;
            let start = offset + 8;
            let Some(end) = start.checked_add(length).filter(|end| *end <= bytes.len()) else {
                return Err(wait.fail(format!(
                    "chunk at byte {offset} with {length} bytes runs past the end of the file"
                )));
            };
            match &bytes[offset..offset + 4] {
                b"fmt " => {
                    if format.is_some() {
                        return Err(wait.fail("second fmt chunk"));
                    }
                    if length < 16 {
                        return Err(
                            wait.fail(format!("fmt chunk of {length} bytes, expected at least 16"))
                        );
                    }
                    let (tag, channels, rate) =
                        (u16_at(start), u16_at(start + 2), u32_at(start + 4));
                    let (byte_rate, align, bits) =
                        (u32_at(start + 8), u16_at(start + 12), u16_at(start + 14));
                    if tag != 3 {
                        return Err(wait.fail(format!("format tag {tag}, expected 3 (float)")));
                    }
                    if channels != 2 {
                        return Err(wait.fail(format!("{channels} channels, expected 2")));
                    }
                    if rate == 0 {
                        return Err(wait.fail("sample rate 0"));
                    }
                    if rate.checked_mul(8) != Some(byte_rate) {
                        return Err(wait.fail(format!(
                            "byte rate {byte_rate}, expected 8 bytes per frame at {rate} Hz"
                        )));
                    }
                    if align != 8 {
                        return Err(wait.fail(format!("block align {align}, expected 8")));
                    }
                    if bits != 32 {
                        return Err(wait.fail(format!("{bits} bits per sample, expected 32")));
                    }
                    format = Some(rate);
                }
                b"fact" => {
                    if fact.is_some() {
                        return Err(wait.fail("second fact chunk"));
                    }
                    if length != 4 {
                        return Err(wait.fail(format!("fact chunk of {length} bytes, expected 4")));
                    }
                    fact = Some(u32_at(start));
                }
                b"data" => {
                    if data.is_some() {
                        return Err(wait.fail("second data chunk"));
                    }
                    if !length.is_multiple_of(8) {
                        return Err(wait.fail(format!(
                            "data chunk of {length} bytes is not whole stereo float32 frames"
                        )));
                    }
                    data = Some(&bytes[start..end]);
                }
                _ => {}
            }
            offset = end + (length & 1);
        }
        if offset != bytes.len() {
            return Err(wait.fail(format!(
                "the chunks end at byte {offset}, the file at byte {}",
                bytes.len()
            )));
        }
        let rate = format.ok_or_else(|| wait.fail("no fmt chunk"))?;
        let data = data.ok_or_else(|| wait.fail("no data chunk"))?;
        let fact = fact.ok_or_else(|| wait.fail("no fact chunk"))?;
        let frames = data.len() / 8;
        if u64::from(fact) != frames as u64 {
            return Err(wait.fail(format!("fact gives {fact} frames, the data holds {frames}")));
        }
        let bits = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|sample| u32::from_le_bytes(*sample))
            .collect();
        Ok(Self { rate, bits })
    }
    fn frame(&self, frame: usize) -> [u32; 2] {
        if frame >= self.frames() {
            [0, 0]
        } else {
            [self.bits[frame * 2], self.bits[frame * 2 + 1]]
        }
    }
}
fn same_format(source: &Wav, recording: &Wav, wait: &Deadline) -> Result<()> {
    if source.rate != recording.rate {
        return Err(wait.fail(format!(
            "WAV rate {} Hz, expected {} Hz",
            recording.rate, source.rate
        )));
    }
    if recording.frames() == 0 {
        return Err(wait.fail("empty recording"));
    }
    Ok(())
}
fn mismatch(
    part: usize,
    frame: usize,
    source_frame: usize,
    expected: [u32; 2],
    actual: [u32; 2],
    wait: &Deadline,
) -> crate::Error {
    let channel = usize::from(expected[0] == actual[0]);
    wait.fail(format!("part {part}, file frame {frame}, expected source frame {source_frame}, channel {channel}: expected 0x{:08X}, actual 0x{:08X}", expected[channel], actual[channel]))
}
pub fn compare_export(source: &Wav, export: &Wav, wait: &Deadline) -> Result<()> {
    same_format(source, export, wait)?;
    if source.frames() != export.frames() {
        return Err(wait.fail(format!(
            "export frame count {}, expected {}",
            export.frames(),
            source.frames()
        )));
    }
    for frame in 0..source.frames() {
        if source.frame(frame) != export.frame(frame) {
            return Err(mismatch(
                0,
                frame,
                frame,
                source.frame(frame),
                export.frame(frame),
                wait,
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub source_frame: usize,
    pub minimum_frames: usize,
}
/// The boundary is the first frame of the next known start, after the preceding minimum.
pub fn compare_tap(source: &Wav, tap: &Wav, parts: &[Part], wait: &Deadline) -> Result<Vec<usize>> {
    same_format(source, tap, wait)?;
    if parts.is_empty() || parts.iter().any(|p| p.minimum_frames == 0) {
        return Err(wait.fail("tap parts need positive minimum lengths"));
    }
    let mut lengths = vec![0_usize; parts.len()];
    let mut part = 0;
    for frame in 0..tap.frames() {
        let source_frame = parts[part]
            .source_frame
            .checked_add(lengths[part])
            .ok_or_else(|| wait.fail("source frame overflow"))?;
        let actual = tap.frame(frame);
        let expected = source.frame(source_frame);
        if actual != expected {
            if part + 1 < parts.len()
                && lengths[part] >= parts[part].minimum_frames
                && actual == source.frame(parts[part + 1].source_frame)
            {
                part += 1;
            } else {
                return Err(mismatch(part, frame, source_frame, expected, actual, wait));
            }
        }
        lengths[part] += 1;
    }
    for (part, (length, spec)) in lengths.iter().zip(parts).enumerate() {
        if *length < spec.minimum_frames {
            return Err(wait.fail(format!(
                "part {part} has {length} frames, minimum {}",
                spec.minimum_frames
            )));
        }
    }
    Ok(lengths)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_has_pinned_bits_safe_peak_positive_zero_and_distinct_neighbors() {
        let samples = noise(16);
        // FNV-1a over each sample's four little-endian bit bytes. No hash crate is shared.
        let mut checksum = 2_166_136_261_u32;
        for sample in &samples {
            for byte in sample.to_bits().to_le_bytes() {
                checksum = (checksum ^ u32::from(byte)).wrapping_mul(16_777_619);
            }
        }
        assert_eq!(checksum, 0xfcd4c346);
        let long = noise(100_000);
        for sample in &long {
            assert!(sample.abs() <= 1.0 / 64.0);
            assert_ne!(sample.to_bits(), 0x80000000);
        }
        assert!(
            long.as_chunks::<2>()
                .0
                .iter()
                .zip(long[2..].as_chunks::<2>().0.iter())
                .all(|(a, b)| a != b)
        );
    }
}
