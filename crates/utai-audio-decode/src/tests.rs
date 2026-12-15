// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "decode-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        fs::write(p.join("test.marker"), b"decode test").unwrap();
        Self(p)
    }
    fn decode(&self, name: &str, bytes: &[u8]) -> Result<Decoded, DecodeError> {
        let p = self.0.join(name);
        fs::write(&p, bytes).unwrap();
        decode_file(p)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        if !std::thread::panicking()
            && fs::read(self.0.join("test.marker")).ok().as_deref() == Some(b"decode test")
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn wav(tag: u16, bits: u16, channels: u16, data: &[u8], extensible: bool) -> Vec<u8> {
    let mut chunks = b"fmt ".to_vec();
    chunks.extend((if extensible { 40_u32 } else { 16 }).to_le_bytes());
    chunks.extend((if extensible { 0xfffe } else { tag }).to_le_bytes());
    chunks.extend(channels.to_le_bytes());
    chunks.extend(48000_u32.to_le_bytes());
    let align = channels * (bits / 8);
    chunks.extend((48000 * u32::from(align)).to_le_bytes());
    chunks.extend(align.to_le_bytes());
    chunks.extend(bits.to_le_bytes());
    if extensible {
        chunks.extend(22_u16.to_le_bytes());
        chunks.extend(bits.to_le_bytes());
        chunks.extend((if channels == 2 { 3_u32 } else { 4 }).to_le_bytes());
        chunks.extend(u32::from(tag).to_le_bytes());
        chunks.extend([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    }
    chunks.extend(b"data");
    chunks.extend((data.len() as u32).to_le_bytes());
    chunks.extend(data);
    if !data.len().is_multiple_of(2) {
        chunks.push(0);
    }
    let mut out = b"RIFF".to_vec();
    out.extend((4 + chunks.len() as u32).to_le_bytes());
    out.extend(b"WAVE");
    out.extend(chunks);
    out
}
#[test]
fn exact_integer_and_float_samples_mono_and_stereo() {
    let folder = Folder::new();
    for channels in [1, 2] {
        for bits in [8, 16, 24, 32] {
            for ext in [false, true] {
                let half = 1_i64 << (bits - 1);
                let values = [-half, -half + 1, -1, 0, 1, half - 1];
                let mut bytes = vec![];
                let mut expected = vec![];
                for n in values {
                    for channel in 0..channels {
                        let n = if channel == 0 { n } else { -n - 1 };
                        if bits == 8 {
                            bytes.push((n + 128) as u8);
                        } else {
                            bytes.extend(&(n as i32).to_le_bytes()[..usize::from(bits / 8)]);
                        }
                        expected.push((n as f64 / half as f64) as f32);
                    }
                }
                let decoded = folder
                    .decode("integer.wav", &wav(1, bits, channels, &bytes, ext))
                    .unwrap();
                assert_eq!(
                    (decoded.sample_rate, decoded.channels, decoded.frames),
                    (48000, channels, 6)
                );
                assert_eq!(
                    decoded
                        .samples
                        .iter()
                        .map(|v| v.to_bits())
                        .collect::<Vec<_>>(),
                    expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                );
            }
        }
    }
    for channels in [1, 2] {
        for bits in [32, 64] {
            for ext in [false, true] {
                let values = [
                    -1.0_f64,
                    1.0,
                    2.0,
                    -3.0,
                    0.0,
                    -0.0,
                    f64::from(f32::from_bits(1)),
                    0.123456789,
                ];
                let mut bytes = vec![];
                let mut expected = vec![];
                for n in values {
                    for channel in 0..channels {
                        let n = if channel == 0 { n } else { -n - 1.0 };
                        if bits == 32 {
                            bytes.extend((n as f32).to_le_bytes());
                        } else {
                            bytes.extend(n.to_le_bytes());
                        }
                        expected.push((n as f32).to_bits());
                    }
                }
                let decoded = folder
                    .decode("float.wav", &wav(3, bits, channels, &bytes, ext))
                    .unwrap();
                assert_eq!(
                    decoded
                        .samples
                        .iter()
                        .map(|v| v.to_bits())
                        .collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }
}
#[test]
fn damaged_unsupported_and_os_errors_are_distinct() {
    let folder = Folder::new();
    for bytes in [
        vec![],
        b"RIFF".to_vec(),
        vec![17; 100],
        b"RIFF\x04\0\0\0WAVE".to_vec(),
        b"RIFF\x0c\0\0\0WAVEdata\0\0\0\0".to_vec(),
    ] {
        assert_eq!(
            folder.decode("bad.wav", &bytes).unwrap_err(),
            DecodeError::Damaged
        );
    }
    let mut truncated = wav(1, 16, 1, &[0, 0, 1, 0], false);
    truncated.truncate(truncated.len() - 2);
    assert_eq!(
        folder.decode("truncated.wav", &truncated).unwrap_err(),
        DecodeError::Damaged
    );
    for bytes in [
        wav(1, 16, 3, &[0; 6], false),
        wav(2, 16, 1, &[0, 0], false),
        wav(1, 12, 1, &[0, 0], false),
        wav(3, 16, 1, &[0, 0], false),
    ] {
        assert_eq!(
            folder.decode("unsupported.wav", &bytes).unwrap_err(),
            DecodeError::NotSupported
        );
    }
    let path = folder.0.join("missing.wav");
    let os_error = File::open(&path).unwrap_err().raw_os_error().unwrap();
    assert_eq!(
        decode_file(path).unwrap_err(),
        DecodeError::CannotRead { os_error }
    );
}

#[test]
fn extensible_pcm_with_valid_bits_inside_a_wider_container() {
    let folder = Folder::new();
    let values = [-8388608_i32, -1, 0, 1, 8388607];
    let mut data = vec![];
    for sample in values {
        data.extend((sample << 8).to_le_bytes());
    }
    let mut bytes = wav(1, 32, 1, &data, true);
    bytes[38..40].copy_from_slice(&24_u16.to_le_bytes());
    let decoded = folder.decode("valid-bits.wav", &bytes).unwrap();
    assert_eq!(
        decoded
            .samples
            .iter()
            .map(|s| s.to_bits())
            .collect::<Vec<_>>(),
        values.map(|n| (n as f32 / 8388608.0).to_bits())
    );
}

#[test]
fn odd_final_data_may_omit_its_pad_byte() {
    let folder = Folder::new();
    let mut bytes = wav(1, 8, 1, &[128, 129, 127], false);
    bytes.pop();
    let decoded = folder.decode("odd.wav", &bytes).unwrap();
    assert_eq!(decoded.frames, 3);
    assert_eq!(decoded.samples, vec![0.0, 1.0 / 128.0, -1.0 / 128.0]);
    // The declared RIFF size may also exclude the omitted pad.
    let length = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&length.to_le_bytes());
    assert_eq!(folder.decode("odd-riff.wav", &bytes).unwrap().frames, 3);
}
#[test]
fn recognised_large_wave_containers_are_unsupported() {
    let folder = Folder::new();
    for header in [b"RF64", b"BW64"] {
        let mut bytes = wav(1, 16, 1, &[0, 0], false);
        bytes[..4].copy_from_slice(header);
        assert_eq!(
            folder.decode("large.wav", &bytes).unwrap_err(),
            DecodeError::NotSupported
        );
    }
    let wave64 = [
        0x72, 0x69, 0x66, 0x66, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0, 0,
    ];
    assert_eq!(
        folder.decode("wave64.wav", &wave64).unwrap_err(),
        DecodeError::NotSupported
    );
}
