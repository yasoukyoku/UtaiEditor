// SPDX-License-Identifier: GPL-3.0-or-later
//! Streaming RIFF/WAVE encoding. No implicit rate, normalization or dither.
use std::{
    fs::File,
    io::{self, Seek, SeekFrom, Write},
    path::Path,
};

pub const RIFF_LIMIT: u64 = u32::MAX as u64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    Int16,
    Int24,
    Int32,
    Float32,
}
impl SampleFormat {
    pub fn bits(self) -> u16 {
        match self {
            Self::Int16 => 16,
            Self::Int24 => 24,
            _ => 32,
        }
    }
    pub fn header_bytes(self) -> u64 {
        match self {
            Self::Int16 => 44,
            Self::Float32 => 56,
            _ => 68,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub sample_rate: u32,
    pub channels: u16,
    pub format: SampleFormat,
}
/// Includes RIFF padding. Checks the entire size before a file is opened.
pub fn file_size(frames: u64, spec: Spec) -> io::Result<u64> {
    if !matches!(spec.channels, 1 | 2)
        || spec.sample_rate == 0
        || spec
            .sample_rate
            .checked_mul(u32::from(spec.channels) * u32::from(spec.format.bits() / 8))
            .is_none()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid WAV format",
        ));
    }
    let data = frames.checked_mul(u64::from(spec.channels) * u64::from(spec.format.bits() / 8));
    let size = data
        .and_then(|n| n.checked_add(n & 1))
        .and_then(|n| n.checked_add(spec.format.header_bytes()));
    match size {
        Some(size) if size - 8 <= RIFF_LIMIT => Ok(size),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "RIFF size exceeds limit",
        )),
    }
}
pub fn integer_to_float(value: i32, bits: u16) -> f32 {
    (f64::from(value) / 2_f64.powi(i32::from(bits) - 1)) as f32
}
pub fn float_to_integer(value: f32, bits: u16) -> i32 {
    let scale = 2_f64.powi(i32::from(bits) - 1);
    (f64::from(value) * scale)
        .round()
        .clamp(-scale, scale - 1.0) as i32
}
/// Other encoders can implement this block interface without changing export.
pub trait Encoder {
    fn write_frames(&mut self, samples: &[f32]) -> io::Result<()>;
    fn finish(&mut self) -> io::Result<()>;
}
pub struct WavWriter {
    file: File,
    spec: Spec,
    expected: u64,
    written: u64,
    finished: bool,
    streaming: bool,
}
impl WavWriter {
    pub fn create(path: impl AsRef<Path>, spec: Spec, frames: u64) -> io::Result<Self> {
        file_size(frames, spec)?;
        let mut file = File::create(path)?;
        file.write_all(&header(spec, 0, false))?;
        Ok(Self {
            file,
            spec,
            expected: frames,
            written: 0,
            finished: false,
            streaming: false,
        })
    }
    /// Streaming diagnostics know their final frame count only when recording ends.
    pub fn create_streaming(path: impl AsRef<Path>, spec: Spec) -> io::Result<Self> {
        let align = u64::from(spec.channels) * u64::from(spec.format.bits() / 8);
        if align == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid WAV format",
            ));
        }
        let mut maximum = (RIFF_LIMIT + 8 - spec.format.header_bytes()) / align;
        if file_size(maximum, spec).is_err() {
            maximum = maximum.saturating_sub(1);
        }
        let mut writer = Self::create(path, spec, maximum)?;
        writer.streaming = true;
        Ok(writer)
    }
    /// For renaming the file while it is still open.
    pub fn file(&self) -> &File {
        &self.file
    }
}
impl Encoder for WavWriter {
    fn write_frames(&mut self, samples: &[f32]) -> io::Result<()> {
        if self.finished
            || !samples
                .len()
                .is_multiple_of(usize::from(self.spec.channels))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid frame block",
            ));
        }
        let frames = (samples.len() / usize::from(self.spec.channels)) as u64;
        if frames > self.expected.saturating_sub(self.written) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many frames",
            ));
        }
        let width = usize::from(self.spec.format.bits() / 8);
        let mut bytes = [0_u8; 8192];
        for block in samples.chunks(bytes.len() / width) {
            for (sample, dest) in block.iter().zip(bytes.chunks_exact_mut(width)) {
                let encoded = if self.spec.format == SampleFormat::Float32 {
                    sample.to_le_bytes()
                } else {
                    float_to_integer(*sample, self.spec.format.bits()).to_le_bytes()
                };
                dest.copy_from_slice(&encoded[..width]);
            }
            self.file.write_all(&bytes[..block.len() * width])?;
        }
        self.written += frames;
        Ok(())
    }
    fn finish(&mut self) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        if !self.streaming && self.written != self.expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "incomplete WAV frames",
            ));
        }
        let data =
            self.written * u64::from(self.spec.channels) * u64::from(self.spec.format.bits() / 8);
        if data & 1 != 0 {
            self.file.write_all(&[0])?;
        }
        self.file.seek(SeekFrom::Start(0))?;
        self.file
            .write_all(&header(self.spec, self.written, true))?;
        self.file.flush()?;
        self.file.sync_all()?;
        self.finished = true;
        Ok(())
    }
}
fn header(spec: Spec, frames: u64, complete: bool) -> Vec<u8> {
    let bits = spec.format.bits();
    let align = spec.channels * (bits / 8);
    let data = (frames * u64::from(align)) as u32;
    let mut out = Vec::with_capacity(spec.format.header_bytes() as usize);
    out.extend(b"RIFF");
    let size = if complete {
        (spec.format.header_bytes() - 8) as u32 + data + (data & 1)
    } else {
        0
    };
    out.extend(size.to_le_bytes());
    out.extend(b"WAVEfmt ");
    let extensible = matches!(spec.format, SampleFormat::Int24 | SampleFormat::Int32);
    out.extend((if extensible { 40_u32 } else { 16 }).to_le_bytes());
    let tag = if extensible {
        0xfffe_u16
    } else if spec.format == SampleFormat::Float32 {
        3
    } else {
        1
    };
    out.extend(tag.to_le_bytes());
    out.extend(spec.channels.to_le_bytes());
    out.extend(spec.sample_rate.to_le_bytes());
    out.extend((spec.sample_rate * u32::from(align)).to_le_bytes());
    out.extend(align.to_le_bytes());
    out.extend(bits.to_le_bytes());
    if extensible {
        out.extend(22_u16.to_le_bytes());
        out.extend(bits.to_le_bytes());
        out.extend((if spec.channels == 2 { 3_u32 } else { 4 }).to_le_bytes());
        out.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    }
    if spec.format == SampleFormat::Float32 {
        out.extend(b"fact");
        out.extend(4_u32.to_le_bytes());
        out.extend((frames as u32).to_le_bytes());
    }
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headers_match_independent_bytes() {
        let specs = [
            (
                SampleFormat::Int16,
                48,
                vec![
                    16, 0, 0, 0, 1, 0, 2, 0, 128, 187, 0, 0, 0, 238, 2, 0, 4, 0, 16, 0,
                ],
                vec![],
            ),
            (
                SampleFormat::Int24,
                78,
                vec![
                    40, 0, 0, 0, 254, 255, 2, 0, 128, 187, 0, 0, 0, 101, 4, 0, 6, 0, 24, 0, 22, 0,
                    24, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113,
                ],
                vec![],
            ),
            (
                SampleFormat::Int32,
                84,
                vec![
                    40, 0, 0, 0, 254, 255, 2, 0, 128, 187, 0, 0, 0, 220, 5, 0, 8, 0, 32, 0, 22, 0,
                    32, 0, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113,
                ],
                vec![],
            ),
            (
                SampleFormat::Float32,
                72,
                vec![
                    16, 0, 0, 0, 3, 0, 2, 0, 128, 187, 0, 0, 0, 220, 5, 0, 8, 0, 32, 0,
                ],
                b"fact\x04\0\0\0\x03\0\0\0".to_vec(),
            ),
        ];
        for (format, riff, fmt, fact) in specs {
            let spec = Spec {
                sample_rate: 48000,
                channels: 2,
                format,
            };
            let mut expected = b"RIFF".to_vec();
            expected.extend((riff as u32).to_le_bytes());
            expected.extend(b"WAVEfmt ");
            expected.extend(fmt);
            expected.extend(fact);
            expected.extend(b"data");
            expected.extend((3 * 2 * u32::from(format.bits() / 8)).to_le_bytes());
            assert_eq!(header(spec, 3, true), expected);
        }
        let mono = Spec {
            sample_rate: 48000,
            channels: 1,
            format: SampleFormat::Int24,
        };
        assert_eq!(&header(mono, 1, true)[40..44], &[4, 0, 0, 0]);
        assert_eq!(file_size(1, mono).unwrap(), 72);
    }
    #[test]
    fn all_integer_values_round_trip() {
        for bits in [16, 24] {
            let half = 1_i32 << (bits - 1);
            for n in -half..half {
                assert_eq!(float_to_integer(integer_to_float(n, bits), bits), n);
            }
        }
    }
    #[test]
    fn rounding_and_clamping() {
        for bits in [16, 24, 32] {
            let scale = 2_f32.powi(i32::from(bits) - 1);
            for (sample, expected) in [
                (1.0, (1_i64 << (bits - 1)) - 1),
                (-1.0, -(1_i64 << (bits - 1))),
                (1.01, (1_i64 << (bits - 1)) - 1),
                (-1.01, -(1_i64 << (bits - 1))),
                (0.5 / scale, 1),
                (-0.5 / scale, -1),
                (0.49 / scale, 0),
                (-0.49 / scale, 0),
            ] {
                assert_eq!(i64::from(float_to_integer(sample, bits)), expected);
            }
            assert_eq!(
                float_to_integer(1.0_f32.next_down(), bits),
                (f64::from(1.0_f32.next_down()) * f64::from(scale))
                    .round()
                    .min(f64::from(scale) - 1.0) as i32
            );
            assert_eq!(
                float_to_integer((-1.0_f32).next_up(), bits),
                (f64::from((-1.0_f32).next_up()) * f64::from(scale)).round() as i32
            );
        }
    }
    #[test]
    fn finish_patches_sizes_and_drop_leaves_incomplete() {
        use std::{
            fs,
            time::{SystemTime, UNIX_EPOCH},
        };
        let folder = std::env::temp_dir().join(format!(
            "wav-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test.marker"), b"wav test").unwrap();
        for format in [
            SampleFormat::Int16,
            SampleFormat::Int24,
            SampleFormat::Int32,
            SampleFormat::Float32,
        ] {
            let spec = Spec {
                sample_rate: 48000,
                channels: 1,
                format,
            };
            let path = folder.join(format!("{format:?}.wav"));
            let mut writer = WavWriter::create(&path, spec, 3).unwrap();
            writer.write_frames(&[-1.0, 0.0, 1.0]).unwrap();
            writer.finish().unwrap();
            drop(writer);
            let bytes = fs::read(&path).unwrap();
            assert_eq!(bytes.len() as u64, file_size(3, spec).unwrap());
            assert_eq!(
                &bytes[..format.header_bytes() as usize],
                header(spec, 3, true)
            );
        }
        let path = folder.join("incomplete.wav");
        let spec = Spec {
            sample_rate: 48000,
            channels: 2,
            format: SampleFormat::Float32,
        };
        {
            let mut writer = WavWriter::create(&path, spec, 1).unwrap();
            writer.write_frames(&[-0.0, 2.0]).unwrap();
        }
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[4..8], &[0; 4]);
        assert_eq!(&bytes[56..], &[0, 0, 0, 128, 0, 0, 0, 64]);
        let absent = folder.join("oversize.wav");
        assert!(WavWriter::create(&absent, spec, u64::MAX).is_err());
        assert!(!absent.exists());
        if fs::read(folder.join("test.marker")).unwrap() == b"wav test" {
            let _ = fs::remove_dir_all(folder);
        }
    }
    #[test]
    fn riff_limit_includes_padding_and_header() {
        for format in [
            SampleFormat::Int16,
            SampleFormat::Int24,
            SampleFormat::Int32,
            SampleFormat::Float32,
        ] {
            for channels in [1, 2] {
                let spec = Spec {
                    sample_rate: 48000,
                    channels,
                    format,
                };
                let mut max = (RIFF_LIMIT + 8 - format.header_bytes())
                    / (u64::from(channels) * u64::from(format.bits() / 8));
                if file_size(max, spec).is_err() {
                    max -= 1;
                }
                assert!(file_size(max, spec).is_ok());
                assert!(file_size(max + 1, spec).is_err());
                assert!(file_size(u64::MAX, spec).is_err());
            }
        }
    }
}
