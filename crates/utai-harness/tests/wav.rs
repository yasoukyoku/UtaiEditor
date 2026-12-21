// SPDX-License-Identifier: GPL-3.0-or-later
use std::{fs, time::Duration};
use utai_harness::{
    Deadline,
    run::{RunFolder, tests_parent},
    wav::{self, Part, Wav},
};

fn wait() -> Deadline {
    Deadline::after("WAV control", "bit comparison", Duration::from_secs(5))
}
fn folder() -> RunFolder {
    RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &wait()).unwrap()
}
fn read_written(folder: &RunFolder, name: &str, samples: &[f32]) -> Wav {
    let path = folder.media.join(name);
    wav::write(&path, wav::RATE, samples, &wait()).unwrap();
    Wav::read(&path, &wait()).unwrap()
}
fn two_parts(samples: &[f32]) -> Vec<f32> {
    [&samples[..12 * 2], &samples[30 * 2..42 * 2]].concat()
}
fn parts() -> [Part; 2] {
    [
        Part {
            source_frame: 0,
            minimum_frames: 10,
        },
        Part {
            source_frame: 30,
            minimum_frames: 10,
        },
    ]
}

#[test]
fn fixture_export_and_two_tap_parts_are_bit_exact() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    let export = read_written(&folder, "export.wav", &samples);
    let tap = read_written(&folder, "tap.wav", &two_parts(&samples));
    wav::compare_export(&source, &export, &wait()).unwrap();
    assert_eq!(
        wav::compare_tap(&source, &tap, &parts(), &wait()).unwrap(),
        [12, 12]
    );
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn one_sample_bit_flipped_at_first_middle_and_last_frames_is_located() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    for frame in [0, 32, 63] {
        let mut changed = samples.clone();
        changed[frame * 2 + 1] = f32::from_bits(changed[frame * 2 + 1].to_bits() ^ 1);
        let recording = read_written(&folder, &format!("flipped-{frame}.wav"), &changed);
        let error = wav::compare_export(&source, &recording, &wait()).unwrap_err();
        assert!(
            error.detail.contains(&format!(
                "file frame {frame}, expected source frame {frame}, channel 1"
            )),
            "{error}"
        );
        assert!(error.detail.contains("expected 0x") && error.detail.contains("actual 0x"));
        let error = wav::compare_tap(
            &source,
            &recording,
            &[Part {
                source_frame: 0,
                minimum_frames: 1,
            }],
            &wait(),
        )
        .unwrap_err();
        assert!(
            error.detail.contains(&format!(
                "file frame {frame}, expected source frame {frame}"
            )),
            "{error}"
        );
    }
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn missing_and_repeated_frames_cannot_hide_inside_a_tap() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    for duplicate in [false, true] {
        let mut changed = two_parts(&samples);
        if duplicate {
            let frame = changed[10..12].to_vec();
            changed.splice(12..12, frame);
        } else {
            changed.drain(12..14);
        }
        let recording = read_written(&folder, &format!("shifted-{duplicate}.wav"), &changed);
        let error = wav::compare_tap(&source, &recording, &parts(), &wait()).unwrap_err();
        assert!(
            error
                .detail
                .contains("file frame 6, expected source frame 6"),
            "{error}"
        );
    }
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn swapped_channels_and_wrong_seek_target_are_rejected() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    let mut swapped = two_parts(&samples);
    for frame in swapped.as_chunks_mut::<2>().0.iter_mut() {
        frame.swap(0, 1);
    }
    let tap = read_written(&folder, "swapped.wav", &swapped);
    assert!(
        wav::compare_tap(&source, &tap, &parts(), &wait())
            .unwrap_err()
            .detail
            .contains("file frame 0")
    );
    let wrong = [&samples[..24], &samples[62..86]].concat();
    let tap = read_written(&folder, "wrong-target.wav", &wrong);
    assert!(
        wav::compare_tap(&source, &tap, &parts(), &wait())
            .unwrap_err()
            .detail
            .contains("file frame 12")
    );
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn only_positive_zero_can_follow_the_source_end() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    let mut tail = samples[60 * 2..].to_vec();
    tail.extend([0.0; 8]);
    let specs = [Part {
        source_frame: 60,
        minimum_frames: 4,
    }];
    let tap = read_written(&folder, "positive.wav", &tail);
    assert_eq!(
        wav::compare_tap(&source, &tap, &specs, &wait()).unwrap(),
        [8]
    );
    tail[8] = -0.0;
    let tap = read_written(&folder, "negative.wav", &tail);
    let error = wav::compare_tap(&source, &tap, &specs, &wait()).unwrap_err();
    assert!(
        error
            .detail
            .contains("file frame 4, expected source frame 64")
    );
    assert!(
        error
            .detail
            .contains("expected 0x00000000, actual 0x80000000")
    );
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn empty_and_short_parts_fail_their_minimum_lengths() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    let short = [&samples[..24], &samples[60..70]].concat();
    let tap = read_written(&folder, "short.wav", &short);
    let error = wav::compare_tap(&source, &tap, &parts(), &wait()).unwrap_err();
    assert!(
        error.detail.contains("part 1 has 5 frames, minimum 10"),
        "{error}"
    );
    let empty = read_written(&folder, "empty.wav", &[]);
    assert_eq!(
        wav::compare_tap(&source, &empty, &parts(), &wait())
            .unwrap_err()
            .detail,
        "empty recording"
    );
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn export_one_frame_shorter_or_longer_is_rejected() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    for frames in [63, 65] {
        let export = read_written(
            &folder,
            &format!("export-{frames}.wav"),
            &wav::noise(frames),
        );
        let error = wav::compare_export(&source, &export, &wait()).unwrap_err();
        assert_eq!(
            error.detail,
            format!("export frame count {frames}, expected 64")
        );
    }
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn the_same_samples_at_another_rate_fail_export_and_tap() {
    let folder = folder();
    let samples = wav::noise(64);
    let source = read_written(&folder, "source.wav", &samples);
    let path = folder.media.join("other-rate.wav");
    wav::write(&path, 44_100, &samples, &wait()).unwrap();
    let recording = Wav::read(&path, &wait()).unwrap();
    let message = "WAV rate 44100 Hz, expected 48000 Hz";
    assert_eq!(
        wav::compare_export(&source, &recording, &wait())
            .unwrap_err()
            .detail,
        message
    );
    let whole = [Part {
        source_frame: 0,
        minimum_frames: 1,
    }];
    assert_eq!(
        wav::compare_tap(&source, &recording, &whole, &wait())
            .unwrap_err()
            .detail,
        message
    );
    folder.remove_passed(&wait()).unwrap();
}

/// The fixture as written by utai-audio-wav: fmt at byte 12, fact at 36, data at 48, samples from
/// 56, 64 frames.
fn fixture_bytes() -> Vec<u8> {
    let folder = folder();
    let path = folder.media.join("source.wav");
    wav::fixture(&path, 64, &wait()).unwrap();
    let bytes = fs::read(&path).unwrap();
    folder.remove_passed(&wait()).unwrap();
    assert_eq!(bytes.len(), 56 + 64 * 8);
    bytes
}
fn rejected(bytes: &[u8]) -> String {
    Wav::parse(bytes, &wait()).unwrap_err().detail
}
fn put(bytes: &[u8], offset: usize, value: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes[offset..offset + value.len()].copy_from_slice(value);
    bytes
}
/// Inserts bytes and gives the RIFF size of the longer file.
fn inserted(bytes: &[u8], offset: usize, value: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    bytes.splice(offset..offset, value.iter().copied());
    let riff = (bytes.len() - 8) as u32;
    put(&bytes, 4, &riff.to_le_bytes())
}

#[test]
fn unfinished_sizes_and_a_truncated_file_fail_their_own_checks() {
    let bytes = fixture_bytes();
    Wav::parse(&bytes, &wait()).unwrap();
    assert_eq!(rejected(&put(&bytes, 0, b"RIFX")), "not a RIFF WAVE file");
    assert_eq!(
        rejected(&put(&bytes, 4, &[0; 4])),
        "RIFF size gives 8 bytes, the file has 568: unfinished or truncated"
    );
    assert_eq!(
        rejected(&bytes[..bytes.len() - 1]),
        "RIFF size gives 568 bytes, the file has 567: unfinished or truncated"
    );
    assert_eq!(
        rejected(&put(&bytes, 44, &[0; 4])),
        "fact gives 0 frames, the data holds 64"
    );
    // With an empty data chunk the samples are read as the next chunk header.
    assert!(
        rejected(&put(&bytes, 52, &[0; 4])).starts_with("chunk at byte 56 with "),
        "{}",
        rejected(&put(&bytes, 52, &[0; 4]))
    );
}
#[test]
fn each_float32_stereo_format_field_has_its_own_check() {
    let bytes = fixture_bytes();
    for (offset, value, message) in [
        (
            16,
            14_u32.to_le_bytes().to_vec(),
            "fmt chunk of 14 bytes, expected at least 16",
        ),
        (
            20,
            1_u16.to_le_bytes().to_vec(),
            "format tag 1, expected 3 (float)",
        ),
        (22, 1_u16.to_le_bytes().to_vec(), "1 channels, expected 2"),
        (24, [0; 8].to_vec(), "sample rate 0"),
        (
            28,
            (44_100_u32 * 8).to_le_bytes().to_vec(),
            "byte rate 352800, expected 8 bytes per frame at 48000 Hz",
        ),
        (
            32,
            4_u16.to_le_bytes().to_vec(),
            "block align 4, expected 8",
        ),
        (
            34,
            16_u16.to_le_bytes().to_vec(),
            "16 bits per sample, expected 32",
        ),
    ] {
        assert_eq!(rejected(&put(&bytes, offset, &value)), message);
    }
}
#[test]
fn chunks_must_lie_inside_the_file_and_end_with_it() {
    let bytes = fixture_bytes();
    // Without the bound check the data slice would panic here.
    let cut = put(&bytes[..bytes.len() - 8], 4, &(560_u32 - 8).to_le_bytes());
    assert_eq!(
        rejected(&cut),
        "chunk at byte 48 with 512 bytes runs past the end of the file"
    );
    assert_eq!(
        rejected(&inserted(&bytes, bytes.len(), &[0; 4])),
        "the chunks end at byte 568, the file at byte 572"
    );
    assert_eq!(
        rejected(&put(&bytes, 52, &511_u32.to_le_bytes())),
        "data chunk of 511 bytes is not whole stereo float32 frames"
    );
}
#[test]
fn each_chunk_is_required_once() {
    let bytes = fixture_bytes();
    for (offset, message) in [
        (12, "no fmt chunk"),
        (36, "no fact chunk"),
        (48, "no data chunk"),
    ] {
        assert_eq!(rejected(&put(&bytes, offset, b"junk")), message);
    }
    assert_eq!(
        rejected(&inserted(&bytes, 36, &bytes[12..36])),
        "second fmt chunk"
    );
    assert_eq!(
        rejected(&inserted(&bytes, 48, &bytes[36..48])),
        "second fact chunk"
    );
    assert_eq!(
        rejected(&inserted(&bytes, bytes.len(), b"data\0\0\0\0")),
        "second data chunk"
    );
    assert_eq!(
        rejected(&put(&bytes, 40, &5_u32.to_le_bytes())),
        "fact chunk of 5 bytes, expected 4"
    );
}
