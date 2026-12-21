// SPDX-License-Identifier: GPL-3.0-or-later
//! Whole-file decoding behind a format registry. Errors do not depend on decoder messages.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    errors::Error,
    formats::{TrackType, probe::Hint},
    io::MediaSourceStream,
};

#[derive(Debug, Clone)]
pub struct Decoded {
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
    pub samples: Vec<f32>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    CannotRead { os_error: i32 },
    Damaged,
    NotSupported,
}
impl From<io::Error> for DecodeError {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            Self::Damaged
        } else {
            Self::CannotRead {
                os_error: e.raw_os_error().unwrap_or(0),
            }
        }
    }
}
fn decoder_error(e: Error) -> DecodeError {
    match e {
        Error::IoError(e) => e.into(),
        _ => DecodeError::Damaged,
    }
}
type Decoder = fn(File) -> Result<Decoded, DecodeError>;
struct Format {
    name: &'static str,
    decode: Decoder,
}
const FORMATS: &[Format] = &[Format {
    name: "wav",
    decode: decode_wav,
}];
/// For tests: opens the file at once, without waiting for a program that holds it. The engine opens its sources itself.
pub fn decode_file(path: impl AsRef<Path>) -> Result<Decoded, DecodeError> {
    decode(File::open(path)?)
}
/// The WAV preflight deliberately classifies non-WAVE input as damaged.
/// Selection is by content policy, never by a possibly misleading extension.
pub fn decode(file: File) -> Result<Decoded, DecodeError> {
    decode_format(file, "wav")
}
pub fn decode_format(file: File, format: &str) -> Result<Decoded, DecodeError> {
    let decoder = FORMATS
        .iter()
        .find(|f| f.name == format)
        .ok_or(DecodeError::NotSupported)?;
    (decoder.decode)(file)
}
struct Header {
    rate: u32,
    channels: u16,
    frames: u64,
}
fn preflight(file: &mut File) -> Result<Header, DecodeError> {
    let length = file.metadata()?.len();
    let mut prefix = [0; 16];
    if length >= 16 {
        file.read_exact(&mut prefix)?;
        if prefix
            == [
                0x72, 0x69, 0x66, 0x66, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1,
                0, 0,
            ]
        {
            return Err(DecodeError::NotSupported);
        }
        file.seek(SeekFrom::Start(0))?;
    }
    let mut riff = [0; 12];
    file.read_exact(&mut riff)?;
    if (&riff[..4] == b"RF64" || &riff[..4] == b"BW64") && &riff[8..] == b"WAVE" {
        return Err(DecodeError::NotSupported);
    }
    if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
        return Err(DecodeError::Damaged);
    }
    let end = 8 + u64::from(u32::from_le_bytes(riff[4..8].try_into().unwrap()));
    let mut at = 12;
    let mut spec = None;
    while at + 8 <= end {
        file.seek(SeekFrom::Start(at))?;
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)?;
        let size = u64::from(u32::from_le_bytes(chunk[4..].try_into().unwrap()));
        let next = at + 8 + size + (size & 1);
        if &chunk[..4] == b"fmt " {
            if size < 16 || at + 8 + size > length || at + 8 + size > end {
                return Err(DecodeError::Damaged);
            }
            let mut fmt = [0; 40];
            let count = size.min(40) as usize;
            file.read_exact(&mut fmt[..count])?;
            let word = |i| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
            let mut tag = word(0);
            let channels = word(2);
            let bits = word(14);
            if tag == 0xfffe {
                if size < 40 || word(16) < 22 {
                    return Err(DecodeError::Damaged);
                }
                let sub = u32::from_le_bytes(fmt[24..28].try_into().unwrap());
                if fmt[28..40] != [0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]
                    || !matches!(sub, 1 | 3)
                {
                    return Err(DecodeError::NotSupported);
                }
                tag = sub as u16;
            }
            if !matches!(channels, 1 | 2)
                || !matches!((tag, bits), (1, 8 | 16 | 24 | 32) | (3, 32 | 64))
            {
                return Err(DecodeError::NotSupported);
            }
            let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
            let align = channels * (bits / 8);
            if rate == 0 || word(12) != align {
                return Err(DecodeError::Damaged);
            }
            spec = Some((rate, channels, align));
        } else if &chunk[..4] == b"data" {
            let (rate, channels, align) = spec.ok_or(DecodeError::Damaged)?;
            if at + 8 + size > length
                || at + 8 + size > end
                || !size.is_multiple_of(u64::from(align))
            {
                return Err(DecodeError::Damaged);
            }
            return Ok(Header {
                rate,
                channels,
                frames: size / u64::from(align),
            });
        }
        if next > length || next > end {
            return Err(DecodeError::Damaged);
        }
        at = next;
    }
    Err(DecodeError::Damaged)
}
fn decode_wav(mut file: File) -> Result<Decoded, DecodeError> {
    let header = preflight(&mut file)?;
    file.seek(SeekFrom::Start(0))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("wav");
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, Default::default(), Default::default())
        .map_err(decoder_error)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or(DecodeError::Damaged)?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(DecodeError::Damaged)?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(decoder_error)?;
    let track_id = track.id;
    let sample_count = usize::try_from(header.frames * u64::from(header.channels))
        .map_err(|_| DecodeError::Damaged)?;
    let mut samples = Vec::new();
    samples.reserve_exact(sample_count);
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // A reset would change the track within one checked WAV data chunk.
            Err(Error::ResetRequired) => return Err(DecodeError::Damaged),
            Err(e) => return Err(decoder_error(e)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let audio = decoder.decode(&packet).map_err(decoder_error)?;
        let start = samples.len();
        let count = audio.samples_interleaved();
        if count > sample_count - start {
            return Err(DecodeError::Damaged);
        }
        samples.resize(start + count, 0.0);
        audio.copy_to_slice_interleaved(&mut samples[start..]);
    }
    if samples.len() as u64 != header.frames * u64::from(header.channels) {
        return Err(DecodeError::Damaged);
    }
    Ok(Decoded {
        sample_rate: header.rate,
        channels: header.channels,
        frames: header.frames,
        samples,
    })
}
#[cfg(test)]
mod tests;
