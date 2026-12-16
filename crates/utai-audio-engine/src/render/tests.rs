// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::project::{Clip, Track};
use std::time::Instant;
use utai_protocol::types::Loop;
fn assert_largest_block(
    block: &Block,
    start: i64,
    range: Option<&Loop>,
    content: u64,
    source_begin: u64,
) {
    if block.frames == rt::BLOCK_FRAMES {
        return;
    }
    let c = u128::from(content);
    let e = u128::from(block.fe);
    let d = u128::from(block.fd);
    let count = block.frames as u128;
    let source_end_if_larger = (c + (count + 1) * e) / d;
    let crosses_wrap = range
        .filter(|r| r.enabled && r.start_frame < r.end_frame && start < r.end_frame)
        .is_some_and(|r| {
            let first_wrap = (i128::from(r.end_frame) - i128::from(start)) as u128;
            let length = (r.end_frame - r.start_frame) as u128;
            let base = c / d;
            let wrap = if base < first_wrap {
                first_wrap
            } else {
                first_wrap + ((base - first_wrap) / length + 1) * length
            };
            c + count * e >= wrap * d
        });
    assert!(
        source_end_if_larger - u128::from(source_begin) > rt::SOURCE_FRAMES as u128 || crosses_wrap,
        "block of {} frames could hold another frame",
        block.frames
    );
}
fn signal(rate: u32, frames: usize, frequency: f64) -> Project {
    let samples: Vec<_> = (0..frames)
        .flat_map(|i| {
            let x = if frequency == 0.0 {
                ((i % 997) as f32 - 498.0) / 512.0
            } else {
                (0.5 * (std::f64::consts::TAU * frequency * i as f64 / f64::from(rate)).sin())
                    as f32
            };
            [x, x]
        })
        .collect();
    Project {
        revision: 1,
        sample_rate: rate,
        tracks: vec![Track {
            id: "track".into(),
            gain: 1.0,
            pan: [1.0; 2],
            mute: false,
            clips: vec![Clip {
                id: "clip".into(),
                source: Arc::new(utai_audio_decode::Decoded {
                    sample_rate: rate,
                    channels: 2,
                    frames: frames as u64,
                    samples,
                }),
                source_start: 0,
                start: 0,
                length: frames as i64,
                gain: 1.0,
                fade_in: 0,
                fade_out: 0,
            }],
        }],
    }
}
#[test]
fn bypass_matches_render_and_short_and_long_loops() {
    let project = signal(48000, 10000, 0.0);
    let mut block = Block::default();
    let mut reference = [0.0; 1024];
    for end in [17, 1700] {
        let range = Loop {
            enabled: true,
            start_frame: 7,
            end_frame: end,
        };
        let mut assembler = Assembler::new((48000, 48000, 2, 3)).unwrap();
        assembler.restart(0, Some(range.clone()));
        let mut next = 0;
        for _ in 0..30 {
            let (start, frames, after) = project::playback_span(next, Some(&range));
            project::render(&project, start, &mut reference[..frames * 2]);
            assembler.fill(Some(&project), 1, &mut block);
            assert_eq!(
                (block.start, block.frames, block.next),
                (start, frames, Some(after))
            );
            assert_eq!(
                block.samples[..frames * 2]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>(),
                reference[..frames * 2]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect::<Vec<_>>()
            );
            assert_eq!(block.src_frames, frames);
            assert_eq!(&block.source[..frames * 2], &reference[..frames * 2]);
            next = after;
        }
    }
}
#[test]
fn timeline_matches_repeated_playback_spans() {
    for start in [-3, 0, 7, 19, 20, 100] {
        for enabled in [false, true] {
            let range = Loop {
                enabled,
                start_frame: 7,
                end_frame: 20,
            };
            let mut next = start;
            let mut u = 0;
            for _ in 0..30 {
                let (frame, count, after) = project::playback_span(next, Some(&range));
                for k in 0..count {
                    assert_eq!(
                        timeline(start, Some(&range), u + k as u64),
                        frame + k as i64
                    );
                }
                u += count as u64;
                next = after;
                assert_eq!(timeline(start, Some(&range), u), next);
            }
        }
    }
    assert_eq!(timeline(i64::MAX - 1, None, u64::MAX), i64::MAX);
}
#[test]
fn length_bookkeeping_and_history_tile_the_stream() {
    let started = Instant::now();
    let mut seed = 0x83d0_61a4_225f_7b19_u64;
    eprintln!("bookkeeping seed: 0x{seed:016X}");
    let mut block = Block::default();
    for (source, output) in [
        (44100, 48000),
        (48000, 44100),
        (48000, 96000),
        (96000, 48000),
        (192000, 44100),
        (8000, 384000),
        (384000, 8000),
    ] {
        let project = signal(source, 12000, 0.0);
        let mut assembler = Assembler::new((source, output, 2, 3)).unwrap();
        for case in 0..4 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let range = if case == 0 {
                None
            } else {
                Some(Loop {
                    enabled: case != 1,
                    start_frame: 7,
                    end_frame: 8 + (seed % 997) as i64,
                })
            };
            let start = if case == 3 {
                range.as_ref().unwrap().end_frame - 1
            } else {
                0
            };
            assembler.restart(start, range.clone());
            let mut frames = 0;
            let mut consumed = 0;
            let mut output_index = 0_u64;
            let (fe, fd) = convert::ratio(source, output);
            let l = convert::sinc_len(fe, fd);
            let first = convert::first_phase(fe, fd, l, convert::trim(fe, fd, l));
            let (e, d) = (PHASE_SCALE * fe, PHASE_SCALE * fd);
            while frames + rt::BLOCK_FRAMES <= if source == 384000 { 2000 } else { 4000 } {
                assembler.fill(Some(&project), 1, &mut block);
                assert!((1..=512).contains(&block.frames));
                assert!(block.src_frames <= rt::SOURCE_FRAMES);
                let ((begin, end), (retained, feed)) = assembler.history_ranges();
                assert_largest_block(
                    &block,
                    start,
                    range.as_ref(),
                    first + output_index * e,
                    begin,
                );
                assert_eq!(begin, consumed);
                assert_eq!(end - begin, block.src_frames as u64);
                assert!(
                    begin >= retained && end <= feed,
                    "history {begin}..{end}, retained {retained}..{feed}"
                );
                let c = first + output_index * e;
                assert_eq!(
                    (block.start, block.phase),
                    (timeline(start, range.as_ref(), c / d), c % d)
                );
                let after = (c + block.frames as u64 * e) / d;
                assert_eq!(end, after);
                assert_eq!(block.next, Some(timeline(start, range.as_ref(), after)));
                for (offset, pair) in block.source[..block.src_frames * 2]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .enumerate()
                {
                    let at = timeline(start, range.as_ref(), begin + offset as u64);
                    let expected = if (0..12000).contains(&at) {
                        ((at as usize % 997) as f32 - 498.0) / 512.0
                    } else {
                        0.0
                    };
                    assert_eq!(pair.map(f32::to_bits), [expected.to_bits(); 2]);
                }
                consumed = end;
                frames += block.frames;
                output_index += block.frames as u64;
            }
            assert_eq!(consumed, (first + output_index * e) / d);
        }
    }
    eprintln!(
        "bookkeeping duration: {:.3} s",
        started.elapsed().as_secs_f64()
    );
}
#[test]
fn resampled_phase_tracks_the_exact_fraction_at_start_and_later() {
    let started = Instant::now();
    let mut block = Block::default();
    for (source, output) in [(44100, 48000), (48000, 44100), (48000, 96000)] {
        let project = signal(source, 240000, 1000.0);
        let mut assembler = Assembler::new((source, output, 2, 3)).unwrap();
        let (fe, fd) = convert::ratio(source, output);
        let l = convert::sinc_len(fe, fd);
        let c0 = convert::first_phase(fe, fd, l, convert::trim(fe, fd, l));
        let mut m = 0;
        let mut error = 0.0_f64;
        let mut missing_phase = 0.0_f64;
        let mut compared = 0;
        while m < 202048 {
            assembler.fill(Some(&project), 1, &mut block);
            let ((begin, _), _) = assembler.history_ranges();
            assert_largest_block(&block, 0, None, c0 + m as u64 * PHASE_SCALE * fe, begin);
            for (offset, pair) in block.samples[..block.frames * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
            {
                let index = m + offset;
                if (l..l + 2048).contains(&index) || (200000..202048).contains(&index) {
                    let x = (c0 as f64 + index as f64 * (PHASE_SCALE * fe) as f64)
                        / (PHASE_SCALE * fd) as f64;
                    let expected =
                        0.5 * (std::f64::consts::TAU * 1000.0 * x / f64::from(source)).sin();
                    let wrong = 0.5
                        * (std::f64::consts::TAU * 1000.0 * (x - 1.0 / 128.0) / f64::from(source))
                            .sin();
                    error = error.max((f64::from(pair[0]) - expected).abs());
                    missing_phase = missing_phase.max((f64::from(pair[0]) - wrong).abs());
                    compared += 1;
                }
            }
            m += block.frames;
        }
        eprintln!("phase {source}->{output}: max {error:.8}, without fraction {missing_phase:.8}");
        assert_eq!(compared, 4096);
        assert!(error <= 1e-4);
        assert!(missing_phase > 3e-4);
    }
    eprintln!("phase duration: {:.3} s", started.elapsed().as_secs_f64());
}
#[test]
fn filter_keeps_passband_and_rejects_stopband() {
    let started = Instant::now();
    let mut block = Block::default();
    for (source, output, tone, stopband) in [
        (48000, 44100, 1000.0, false),
        (44100, 96000, 1000.0, false),
        (96000, 48000, 30000.0, true),
    ] {
        let project = signal(source, 120000, tone);
        let mut assembler = Assembler::new((source, output, 2, 3)).unwrap();
        let mut m = 0;
        let mut energy = 0.0;
        let mut reference = 0.0;
        let (fe, fd) = convert::ratio(source, output);
        let l = convert::sinc_len(fe, fd);
        let c0 = convert::first_phase(fe, fd, l, convert::trim(fe, fd, l));
        while m < 30000 {
            assembler.fill(Some(&project), 1, &mut block);
            for (offset, pair) in block.samples[..block.frames * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
            {
                let index = m + offset;
                if (2048..30000).contains(&index) {
                    energy += f64::from(pair[0]).powi(2);
                    let x = (c0 as f64 + index as f64 * (PHASE_SCALE * fe) as f64)
                        / (PHASE_SCALE * fd) as f64;
                    reference += (0.5
                        * (std::f64::consts::TAU * tone * x / f64::from(source)).sin())
                    .powi(2);
                }
            }
            m += block.frames;
        }
        let db = 10.0 * (energy / reference).log10();
        eprintln!("filter {source}->{output}, {tone} Hz: {db:.6} dB");
        if stopband {
            assert!(db <= -80.0);
        } else {
            assert!(db.abs() <= 0.01);
        }
    }
    eprintln!("filter duration: {:.3} s", started.elapsed().as_secs_f64());
}
#[test]
fn wrap_split_includes_a_first_frame_already_past_the_wrap() {
    let mut block = Block::default();
    for (source, output, start, end_frame) in [
        (44100, 48000, 0, 100),
        (48000, 44100, 0, 100),
        (192000, 44100, 99, 100),
        (44100, 48000, 0, 1700),
    ] {
        let range = Loop {
            enabled: true,
            start_frame: 7,
            end_frame,
        };
        let mut assembler = Assembler::new((source, output, 2, 3)).unwrap();
        assembler.restart(start, Some(range.clone()));
        let (fe, fd) = convert::ratio(source, output);
        let l = convert::sinc_len(fe, fd);
        let first = convert::first_phase(fe, fd, l, convert::trim(fe, fd, l));
        let (e, d) = (PHASE_SCALE * fe, PHASE_SCALE * fd);
        let mut m = 0;
        for iteration in 0..100 {
            assembler.fill(None, 1, &mut block);
            assert!(block.frames > 0);
            if source == 192000 && iteration == 0 {
                assert!((7..100).contains(&block.start));
                assert_ne!(block.start, 99);
            }
            let c = first + m * e;
            let ((begin, _), _) = assembler.history_ranges();
            assert_largest_block(&block, start, Some(&range), c, begin);
            let base = c / d;
            let first_wrap = (range.end_frame - start) as u64;
            let length = (range.end_frame - range.start_frame) as u64;
            let wrap = if base < first_wrap {
                first_wrap
            } else {
                first_wrap + ((base - first_wrap) / length + 1) * length
            };
            assert!(c + (block.frames as u64 - 1) * e < wrap * d);
            let end = (c + block.frames as u64 * e) / d;
            assert_eq!(block.next, Some(timeline(start, Some(&range), end)));
            m += block.frames as u64;
        }
    }
}
#[test]
fn assembler_maps_all_endpoint_layouts_and_fill_target_is_bounded() {
    let project = signal(48000, 512, 0.0);
    let mut block = Block::default();
    for (channels, mask) in [
        (1, 4),
        (2, 3),
        (4, 0x33),
        (4, 0),
        (6, 0x3f),
        (6, 0),
        (8, 0x63f),
        (8, 0),
    ] {
        let mut assembler = Assembler::new((48000, 48000, channels, mask)).unwrap();
        assembler.fill(Some(&project), 1, &mut block);
        for (raw, mapped) in
            block.source[..1024].as_chunks::<2>().0.iter().zip(
                block.samples[..512 * usize::from(channels)].chunks_exact(usize::from(channels)),
            )
        {
            if channels == 1 {
                assert_eq!(mapped[0].to_bits(), ((raw[0] + raw[1]) * 0.5).to_bits());
            } else {
                assert_eq!(&mapped[..2], raw);
                assert!(mapped[2..].iter().all(|v| v.to_bits() == 0));
            }
        }
    }
    assert_eq!(convert::fill_target(512, 48000), (4095, false));
    assert_eq!(convert::fill_target(12000, 384000), (19968, true));
}
#[test]
fn rebasing_long_generations_preserves_samples_sources_and_positions() {
    let project = signal(48000, 1000, 0.0);
    let range = Loop {
        enabled: true,
        start_frame: 7,
        end_frame: 100,
    };
    let mut a = Assembler::new((48000, 44100, 2, 3)).unwrap();
    let mut b = Assembler::new((48000, 44100, 2, 3)).unwrap();
    a.restart(0, Some(range.clone()));
    b.restart(0, Some(range));
    let mut left = Block::default();
    let mut right = Block::default();
    for _ in 0..80 {
        a.fill(Some(&project), 1, &mut left);
        b.fill(Some(&project), 1, &mut right);
    }
    let quantum = 93 * b.history.len() as u64;
    let shift = (1_u64 << 61) / quantum * quantum;
    b.content_frame += shift;
    b.source_begin += shift;
    b.feed_cursor += shift;
    for _ in 0..80 {
        a.fill(Some(&project), 1, &mut left);
        b.fill(Some(&project), 1, &mut right);
        assert_eq!(
            (left.start, left.frames, left.next, left.phase),
            (right.start, right.frames, right.next, right.phase)
        );
        assert_eq!(left.src_frames, right.src_frames);
        assert_eq!(
            &left.source[..left.src_frames * 2],
            &right.source[..right.src_frames * 2]
        );
        assert_eq!(
            &left.samples[..left.frames * 2],
            &right.samples[..right.frames * 2]
        );
    }
    assert!(b.content_frame < (1_u64 << 60));
    assert!(b.feed_cursor < (1_u64 << 60));
    assert!(b.source_begin < (1_u64 << 60));
}
