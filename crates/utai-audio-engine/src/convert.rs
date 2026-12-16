// SPDX-License-Identifier: GPL-3.0-or-later
//! Project-to-stream conversion. Only the render thread owns a converter.
use crate::{render::RING_BLOCKS, rt::BLOCK_FRAMES};
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction, audioadapter_buffers::direct::InterleavedSlice, calculate_cutoff,
};
pub const SINC_BASE: usize = 256;
pub const OVERSAMPLING: usize = 128;
pub const PHASE_SCALE: u64 = OVERSAMPLING as u64;
pub const CLAMP: f32 = 65536.0;
pub fn ratio(source_rate: u32, output_rate: u32) -> (u64, u64) {
    if source_rate == output_rate {
        return (1, 1);
    }
    let (mut a, mut b) = (source_rate, output_rate);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    (u64::from(source_rate / a), u64::from(output_rate / a))
}
pub fn sinc_len(fe: u64, fd: u64) -> usize {
    let len = if fe <= fd {
        SINC_BASE
    } else {
        (SINC_BASE as u128 * u128::from(fe)).div_ceil(u128::from(fd)) as usize
    };
    len.div_ceil(8) * 8
}
pub fn trim(fe: u64, fd: u64, l: usize) -> u64 {
    ((l / 2) as u128 * u128::from(fd))
        .div_ceil(u128::from(fe))
        .saturating_sub(1) as u64
}
pub fn first_phase(fe: u64, fd: u64, l: usize, j: u64) -> u64 {
    (u128::from(PHASE_SCALE)
        * ((u128::from(j) + 1) * u128::from(fe) - (l / 2) as u128 * u128::from(fd))
        + u128::from(fd)) as u64
}
pub fn sanitise(samples: &mut [f32]) {
    for sample in samples {
        *sample = if sample.is_finite() {
            sample.clamp(-CLAMP, CLAMP)
        } else {
            0.0
        };
    }
}
pub fn map_channels(stereo: &[f32], out: &mut [f32], channels: u16) {
    if channels == 2 {
        out.copy_from_slice(stereo);
        return;
    }
    if channels == 1 {
        for (pair, sample) in stereo.as_chunks::<2>().0.iter().zip(out) {
            *sample = (pair[0] + pair[1]) * 0.5;
        }
    } else if (2..=8).contains(&channels) {
        out.fill(0.0);
        for (pair, frame) in stereo
            .as_chunks::<2>()
            .0
            .iter()
            .zip(out.chunks_exact_mut(usize::from(channels)))
        {
            frame[..2].copy_from_slice(pair);
        }
    }
}
pub fn fill_target(buffer_frames: usize, output_rate: u32) -> (usize, bool) {
    let frames = buffer_frames
        .saturating_mul(2)
        .saturating_add(BLOCK_FRAMES)
        .max((u64::from(output_rate) * 853).div_ceil(10000) as usize);
    let limit = (RING_BLOCKS - 1) * BLOCK_FRAMES;
    (frames.min(limit), frames > limit)
}
pub enum Converter {
    Bypass,
    Sinc(Box<Sinc>),
}
pub struct Sinc {
    resampler: Async<f32>,
    input: [f32; BLOCK_FRAMES * 2],
    fifo: Vec<f32>,
    begin: usize,
    end: usize,
    len: usize,
    trim: u64,
}
impl Converter {
    pub fn new(fe: u64, fd: u64) -> Result<Self, String> {
        if fe == 0 || fd == 0 {
            return Err("Converter rates must be positive.".into());
        }
        if fe == fd {
            return Ok(Self::Bypass);
        }
        let len = sinc_len(fe, fd);
        let params = SincInterpolationParameters {
            sinc_len: len,
            f_cutoff: Some(calculate_cutoff::<f32>(
                SINC_BASE,
                WindowFunction::BlackmanHarris2,
            )),
            oversampling_factor: OVERSAMPLING,
            interpolation: SincInterpolationType::Cubic,
            window: WindowFunction::BlackmanHarris2,
        };
        let resampler = Async::<f32>::new_sinc(
            fd as f64 / fe as f64,
            1.0,
            &params,
            BLOCK_FRAMES,
            2,
            FixedAsync::Input,
        )
        .map_err(|e| e.to_string())?;
        let fifo = vec![0.0; (resampler.output_frames_max() + BLOCK_FRAMES) * 2];
        Ok(Self::Sinc(Box::new(Sinc {
            resampler,
            input: [0.0; BLOCK_FRAMES * 2],
            fifo,
            begin: 0,
            end: 0,
            len,
            trim: trim(fe, fd, len),
        })))
    }
    pub fn reset(&mut self) {
        if let Self::Sinc(s) = self {
            s.resampler.reset();
            s.begin = 0;
            s.end = 0;
        }
    }
    pub fn delay(&self) -> usize {
        match self {
            Self::Bypass => 0,
            Self::Sinc(s) => s.resampler.output_delay(),
        }
    }
    pub fn sinc_len(&self) -> usize {
        match self {
            Self::Bypass => 0,
            Self::Sinc(s) => s.len,
        }
    }
    pub fn trim(&self) -> u64 {
        match self {
            Self::Bypass => 0,
            Self::Sinc(s) => s.trim,
        }
    }
    pub fn available(&self) -> usize {
        match self {
            Self::Bypass => 0,
            Self::Sinc(s) => s.end - s.begin,
        }
    }
    /// Feed one fixed stereo chunk. Remaining FIFO content must be shorter than one block.
    pub fn feed(&mut self, samples: &[f32]) -> Result<(), String> {
        let Self::Sinc(s) = self else {
            return Err("Bypass does not need feeding.".into());
        };
        if samples.len() != s.input.len() || s.end - s.begin >= BLOCK_FRAMES {
            return Err("Invalid converter feed size or FIFO state.".into());
        }
        s.input.copy_from_slice(samples);
        s.fifo.copy_within(s.begin * 2..s.end * 2, 0);
        s.end -= s.begin;
        s.begin = 0;
        let input = InterleavedSlice::new(&s.input, 2, BLOCK_FRAMES).map_err(|e| e.to_string())?;
        let room = s.fifo.len() / 2 - s.end;
        let mut output = InterleavedSlice::new_mut(&mut s.fifo[s.end * 2..], 2, room)
            .map_err(|e| e.to_string())?;
        let (_, produced) = s
            .resampler
            .process_into_buffer(&input, &mut output, None)
            .map_err(|e| e.to_string())?;
        s.end += produced;
        Ok(())
    }
    pub fn discard(&mut self, frames: usize) -> usize {
        if let Self::Sinc(s) = self {
            let count = frames.min(s.end - s.begin);
            s.begin += count;
            count
        } else {
            0
        }
    }
    /// Copies exactly the requested stereo output, without allocating.
    pub fn take(&mut self, out: &mut [f32]) -> bool {
        if let Self::Sinc(s) = self {
            let count = out.len() / 2;
            if !out.len().is_multiple_of(2) || count > s.end - s.begin {
                return false;
            }
            out.copy_from_slice(&s.fifo[s.begin * 2..(s.begin + count) * 2]);
            s.begin += count;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sanitise_keeps_finite_bits_and_replaces_nonfinite() {
        let mut samples = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            65537.0,
            -65537.0,
            -0.0,
            f32::from_bits(1),
            1.0,
            -1.0,
        ];
        sanitise(&mut samples);
        assert_eq!(
            samples.map(f32::to_bits),
            [
                0.0_f32,
                0.0,
                0.0,
                CLAMP,
                -CLAMP,
                -0.0,
                f32::from_bits(1),
                1.0,
                -1.0
            ]
            .map(f32::to_bits)
        );
    }
    #[test]
    fn channel_maps_are_exact() {
        let stereo = [-0.0_f32, 1.0, -2.0, 3.0, f32::from_bits(1), -1.0];
        for channels in [1_u16, 2, 4, 6, 8] {
            let mut out = vec![99.0; 3 * usize::from(channels)];
            map_channels(&stereo, &mut out, channels);
            for (pair, frame) in stereo
                .as_chunks::<2>()
                .0
                .iter()
                .zip(out.chunks_exact(usize::from(channels)))
            {
                if channels == 1 {
                    assert_eq!(frame[0].to_bits(), ((pair[0] + pair[1]) * 0.5).to_bits());
                } else {
                    assert_eq!(
                        frame[..2].iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        pair.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                    );
                    assert!(frame[2..].iter().all(|v| v.to_bits() == 0));
                }
            }
        }
    }
    #[test]
    fn trim_length_and_phase_match_brute_force() {
        for (source, output) in [
            (44100, 48000),
            (48000, 44100),
            (48000, 96000),
            (96000, 48000),
            (192000, 44100),
            (8000, 384000),
            (384000, 8000),
        ] {
            let (fe, fd) = ratio(source, output);
            assert_eq!(u64::from(source) * fd, u64::from(output) * fe);
            let l = (SINC_BASE..)
                .find(|l| {
                    l % 8 == 0 && (*l as u64) * fd >= SINC_BASE as u64 * fe && *l >= SINC_BASE
                })
                .unwrap();
            assert_eq!(sinc_len(fe, fd), l);
            let j = (0..).find(|m| (m + 1) * fe >= (l / 2) as u64 * fd).unwrap();
            assert_eq!(trim(fe, fd, l), j);
            let phase = first_phase(fe, fd, l, j);
            assert_eq!(
                phase,
                PHASE_SCALE * ((j + 1) * fe - (l / 2) as u64 * fd) + fd
            );
            assert!((fd..PHASE_SCALE * fe + fd).contains(&phase));
        }
        assert_eq!(ratio(48000, 48000), (1, 1));
    }
    #[test]
    fn reset_matches_fresh_converter_bit_for_bit() {
        let mut used = Converter::new(147, 160).unwrap();
        let mut fresh = Converter::new(147, 160).unwrap();
        let first = [0.125_f32; 1024];
        used.feed(&first).unwrap();
        used.discard(1);
        assert!(used.available() > 0);
        used.reset();
        assert_eq!(used.available(), 0);
        for offset in 0..8 {
            let signal: Vec<_> = (0..1024)
                .map(|i| ((i + offset * 1024) as f32 * 0.01).sin())
                .collect();
            used.feed(&signal).unwrap();
            fresh.feed(&signal).unwrap();
            assert_eq!(used.available(), fresh.available());
            let mut a = vec![0.0; used.available() * 2];
            let mut b = a.clone();
            assert!(used.take(&mut a));
            assert!(fresh.take(&mut b));
            assert_eq!(
                a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
        }
    }
    #[test]
    #[ignore = "requires an optimized release build to measure converter throughput"]
    fn converter_throughput_release() {
        assert!(
            !std::hint::black_box(cfg!(debug_assertions)),
            "run with --release"
        );
        for (source, output) in [
            (44100, 48000),
            (48000, 44100),
            (192000, 48000),
            (384000, 44100),
        ] {
            let (fe, fd) = ratio(source, output);
            let mut converter = Converter::new(fe, fd).unwrap();
            let input = [0.125; 1024];
            let start = std::time::Instant::now();
            let mut frames = 0;
            while frames < output as usize * 2 {
                converter.feed(&input).unwrap();
                frames += converter.discard(usize::MAX);
            }
            let factor = frames as f64 / output as f64 / start.elapsed().as_secs_f64();
            eprintln!("{source}->{output}: {factor:.3}x real time");
            assert!(factor >= 5.0);
        }
    }
}
