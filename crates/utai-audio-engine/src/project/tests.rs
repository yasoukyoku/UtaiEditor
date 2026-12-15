// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
fn source(channels: u16) -> Arc<Decoded> {
    Arc::new(Decoded {
        sample_rate: 48000,
        channels,
        frames: 6000,
        samples: (0..6000 * usize::from(channels))
            .map(|i| ((i % 997) as f32 - 498.0) / 256.0)
            .collect(),
    })
}
fn clip(source: Arc<Decoded>) -> Clip {
    Clip {
        id: "clip".into(),
        source,
        source_start: 3,
        start: 7,
        length: 2000,
        gain: gain(-6.0),
        fade_in: 1200,
        fade_out: 1200,
    }
}
fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|s| s.to_bits()).collect()
}
fn graph(p: f64) -> Project {
    let mono = source(1);
    let mut overlap = clip(mono.clone());
    overlap.start = 19;
    overlap.gain = 1.0;
    Project {
        revision: 1,
        sample_rate: 48000,
        tracks: vec![
            Track {
                id: "track".into(),
                gain: gain(-6.0),
                pan: pan(p),
                mute: false,
                clips: vec![clip(mono), overlap],
            },
            Track {
                id: "muted".into(),
                gain: 10.0,
                pan: pan(0.0),
                mute: true,
                clips: vec![clip(source(2))],
            },
        ],
    }
}
#[test]
fn mixing_matches_ordered_products_balance_and_overlapping_fades() {
    for p in [-1.0, -0.5, 0.5, 1.0] {
        let project = graph(p);
        let mut got = vec![0.0; 4200];
        render(&project, 0, &mut got);
        let cg = 10_f64.powf(-6.0 / 20.0) as f32;
        let tg = cg;
        let pg = [
            if p >= 0.0 { (1.0 - p) as f32 } else { 1.0 },
            if p <= 0.0 { (1.0 + p) as f32 } else { 1.0 },
        ];
        let mut expected = vec![];
        for t in 0..2100_i64 {
            let mut bus = 0.0_f32;
            for (start, clip_gain) in [(7, cg), (19, 1.0)] {
                let k = t - start;
                if !(0..2000).contains(&k) {
                    continue;
                }
                let sample = (((k + 3) % 997) as f32 - 498.0) / 256.0;
                let fades =
                    ((k as f64 / 1200.0).min(1.0) * ((1999 - k) as f64 / 1200.0).min(1.0)) as f32;
                bus += sample * clip_gain * fades;
            }
            expected.extend([0.0_f32 + bus * tg * pg[0], 0.0_f32 + bus * tg * pg[1]]);
        }
        assert_eq!(bits(&got), bits(&expected));
    }
}
#[test]
fn arbitrary_partition_and_offsets_are_bit_identical() {
    let project = graph(-0.5);
    for start in [0, 17, 771, 1500] {
        let mut whole = vec![0.0; 4000];
        render(&project, start, &mut whole);
        for size in [512, 1, 777] {
            let mut divided = vec![0.0; 4000];
            for (offset, chunk) in divided.chunks_mut(size * 2).enumerate() {
                render(&project, start + (offset * size) as i64, chunk);
            }
            assert_eq!(bits(&whole), bits(&divided));
        }
    }
}
#[test]
fn playback_loops_are_consecutive_unlooped_runs() {
    let project = graph(0.0);
    for (start, end) in [(17, 777), (32, 37)] {
        let range = utai_protocol::types::Loop {
            enabled: true,
            start_frame: start,
            end_frame: end,
        };
        let mut position = 0;
        let mut actual = vec![];
        while actual.len() < 5000 {
            let (frame, count, next) = playback_span(position, Some(&range));
            assert!(frame + count as i64 <= end);
            let mut block = vec![0.0; count * 2];
            render(&project, frame, &mut block);
            actual.extend(block);
            position = next;
        }
        let mut expected = vec![];
        let mut frame = 0;
        while expected.len() < actual.len() {
            let mut pair = [0.0; 2];
            render(&project, frame, &mut pair);
            expected.extend(pair);
            frame += 1;
            if frame == end {
                frame = start;
            }
        }
        assert_eq!(bits(&actual), bits(&expected));
    }
}
#[test]
fn hard_edges_mono_copy_zero_sign_and_extreme_frames() {
    let mut project = graph(0.0);
    project.tracks.truncate(1);
    project.tracks[0].gain = 1.0;
    project.tracks[0].clips.truncate(1);
    let c = &mut project.tracks[0].clips[0];
    c.source = Arc::new(Decoded {
        sample_rate: 48000,
        channels: 1,
        frames: 3,
        samples: vec![-0.0, 1.5, f32::from_bits(1)],
    });
    c.source_start = 0;
    c.start = 1;
    c.length = 3;
    c.fade_in = 0;
    c.fade_out = 0;
    c.gain = 1.0;
    let mut got = [0.0; 12];
    render(&project, 0, &mut got);
    assert_eq!(
        bits(&got),
        bits(&[
            0.0,
            0.0,
            0.0,
            0.0,
            1.5,
            1.5,
            f32::from_bits(1),
            f32::from_bits(1),
            0.0,
            0.0,
            0.0,
            0.0
        ])
    );
    render(&project, i64::MAX - 512, &mut got);
    assert_eq!(bits(&got), vec![0; 12]);
    render(&project, i64::MAX, &mut got);
    assert_eq!(bits(&got), vec![0; 12]);
}
#[test]
fn zero_db_and_center_balance_are_exact() {
    assert_eq!(gain(0.0).to_bits(), 1.0_f32.to_bits());
    assert_eq!(pan(0.0).map(f32::to_bits), [1.0_f32.to_bits(); 2]);
}

/// Terms of the order tests, of mixed magnitude and sign. With the gains, fade and pan below,
/// graph order gives a frame that is not zero and that every other order of these terms gives
/// differently, at the clip level and at the track level; the tests compute and assert this.
///
/// Not every pair of orders can differ: addition commutes, so a sum that starts at +0.0 keeps
/// every bit when only its first two terms swap places, for any input. The 24 orders therefore
/// give at most 12 frames, and these terms give 6 at each level; graph order (with its first two
/// terms swapped) is the only order in its group, which is what a wrong render order breaks.
const ORDER_TERMS: [f32; 4] = [16_777_242.0, -16_777_191.0, 6.1, 23.9];
/// The fade of `faded_clip` at frame 1 as render computes it: a third of the fade-in, no fade-out.
fn third_fade() -> f32 {
    (1.0_f64 / 3.0) as f32
}
/// A mono clip that sounds `value` at frame 1, scaled by a gain and by `third_fade`, so that the
/// trailing fade product is rounded.
fn faded_clip(value: f32) -> Clip {
    Clip {
        id: "clip".into(),
        source: Arc::new(Decoded {
            sample_rate: 48000,
            channels: 1,
            frames: 2,
            samples: vec![0.0, value],
        }),
        source_start: 0,
        start: 0,
        length: 2,
        gain: gain(-3.0),
        fade_in: 3,
        fade_out: 0,
    }
}
/// A track whose left pan gain is not 1, so that the trailing pan product is rounded.
fn panned_track(clips: Vec<Clip>) -> Track {
    Track {
        id: "track".into(),
        gain: gain(-6.0),
        pan: pan(0.3),
        mute: false,
        clips,
    }
}
fn frame_one(tracks: Vec<Track>) -> [u32; 2] {
    let mut output = [0.0; 2];
    render(
        &Project {
            revision: 1,
            sample_rate: 48000,
            tracks,
        },
        1,
        &mut output,
    );
    output.map(f32::to_bits)
}
/// The mixing rules for one clip of `faded_clip`: sample * clip gain * fade, in that order.
fn clip_term(value: f32) -> f32 {
    value * gain(-3.0) * third_fade()
}
/// The mixing rules for one bus of `panned_track`: bus * track gain * pan, per channel.
fn track_term(bus: f32) -> [f32; 2] {
    pan(0.3).map(|side| bus * gain(-6.0) * side)
}
/// Every sequence of `len` distinct indices below `n`.
fn orderings(n: usize, len: usize) -> Vec<Vec<usize>> {
    let mut all = vec![vec![]];
    for _ in 0..len {
        let mut longer = vec![];
        for order in &all {
            for index in (0..n).filter(|index| !order.contains(index)) {
                let mut next = order.clone();
                next.push(index);
                longer.push(next);
            }
        }
        all = longer;
    }
    all
}
/// Asserts that every arrangement of the terms renders as `model` computes its list order, that
/// the graph-order frame is not zero and differs from every other order (see `ORDER_TERMS`) and
/// from every order that leaves terms out, and that a fused trailing product would change it.
fn assert_only_graph_order_matches(
    level: &str,
    model: impl Fn(&[usize]) -> [u32; 2],
    rendered: impl Fn(&[usize]) -> [u32; 2],
    fused: [u32; 2],
) {
    let graph = model(&[0, 1, 2, 3]);
    assert!(
        graph.iter().all(|bits| bits & 0x7fff_ffff != 0),
        "{level}: graph order gives a zero sample"
    );
    assert_eq!(rendered(&[0, 1, 2, 3]), graph, "{level}: graph order");
    let mut frames = vec![];
    for order in orderings(4, 4) {
        let expected = model(&order);
        assert_eq!(rendered(&order), expected, "{level}: arrangement {order:?}");
        let commuted_graph_order = order[2..] == [2, 3];
        assert_eq!(
            expected == graph,
            commuted_graph_order,
            "{level}: order {order:?} against graph order"
        );
        frames.push(expected);
    }
    frames.sort_unstable();
    frames.dedup();
    assert_eq!(frames.len(), 6, "{level}: frames of the 24 orders");
    for len in 0..4 {
        for order in orderings(4, len) {
            assert_ne!(model(&order), graph, "{level}: terms left out: {order:?}");
        }
    }
    assert_ne!(
        fused, graph,
        "{level}: fusing the trailing product keeps the bits"
    );
}
#[test]
fn clip_sum_follows_graph_order_and_no_other_order() {
    let model = |order: &[usize]| {
        let bus = order
            .iter()
            .fold(0.0_f32, |bus, &index| bus + clip_term(ORDER_TERMS[index]));
        track_term(bus).map(|side| (0.0_f32 + side).to_bits())
    };
    let rendered = |order: &[usize]| {
        let clips = order.iter().map(|&index| faded_clip(ORDER_TERMS[index]));
        frame_one(vec![panned_track(clips.collect())])
    };
    let fused_bus = ORDER_TERMS.iter().fold(0.0_f32, |bus, &value| {
        (value * gain(-3.0)).mul_add(third_fade(), bus)
    });
    let fused = track_term(fused_bus).map(|side| (0.0_f32 + side).to_bits());
    assert_only_graph_order_matches("clip", model, rendered, fused);
}
#[test]
fn track_sum_follows_graph_order_and_no_other_order() {
    let model = |order: &[usize]| {
        order
            .iter()
            .fold([0.0_f32; 2], |master, &index| {
                let term = track_term(0.0_f32 + clip_term(ORDER_TERMS[index]));
                [master[0] + term[0], master[1] + term[1]]
            })
            .map(f32::to_bits)
    };
    let rendered = |order: &[usize]| {
        let tracks = order
            .iter()
            .map(|&index| panned_track(vec![faded_clip(ORDER_TERMS[index])]));
        frame_one(tracks.collect())
    };
    let side = pan(0.3);
    let fused = ORDER_TERMS
        .iter()
        .fold([0.0_f32; 2], |master, &value| {
            let scaled = (0.0_f32 + clip_term(value)) * gain(-6.0);
            [
                scaled.mul_add(side[0], master[0]),
                scaled.mul_add(side[1], master[1]),
            ]
        })
        .map(f32::to_bits);
    assert_only_graph_order_matches("track", model, rendered, fused);
}
#[test]
fn rounded_products_are_never_fused() {
    let make = |value| Clip {
        id: "clip".into(),
        source: Arc::new(Decoded {
            sample_rate: 48000,
            channels: 1,
            frames: 1,
            samples: vec![value],
        }),
        source_start: 0,
        start: 0,
        length: 1,
        gain: 1.0,
        fade_in: 0,
        fade_out: 0,
    };
    let track = |clips| Track {
        id: "track".into(),
        gain: 1.0,
        pan: [1.0; 2],
        mute: false,
        clips,
    };
    let project = |tracks| Project {
        revision: 1,
        sample_rate: 48000,
        tracks,
    };
    let mut output = [0.0; 2];
    // A deliberately rounded product has a nonzero fused residual.
    let sample = 1.0000001_f32;
    let g = gain(-6.0);
    let cancel = -(sample * g);
    let separate = cancel + sample * g;
    assert_ne!(separate.to_bits(), sample.mul_add(g, cancel).to_bits());
    let mut scaled = make(sample);
    scaled.gain = g;
    render(
        &project(vec![track(vec![make(cancel), scaled])]),
        0,
        &mut output,
    );
    assert_eq!(bits(&output), vec![(0.0_f32 + separate).to_bits(); 2]);
    let mut gained = track(vec![make(sample)]);
    gained.gain = g;
    render(
        &project(vec![track(vec![make(cancel)]), gained]),
        0,
        &mut output,
    );
    assert_eq!(bits(&output), vec![(0.0_f32 + separate).to_bits(); 2]);
}

#[test]
fn playback_only_wraps_when_reaching_end_from_below() {
    let range = utai_protocol::types::Loop {
        enabled: true,
        start_frame: 100,
        end_frame: 200,
    };
    assert_eq!(playback_span(150, Some(&range)), (150, 50, 100));
    assert_eq!(playback_span(200, Some(&range)), (200, 512, 712));
    assert_eq!(playback_span(5000, Some(&range)), (5000, 512, 5512));
}
