// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use wire::{DocCommand, TestProject, TestTemplate};

const TRACK: &str = "00000000-0000-4000-8000-000000000001";
const CLIP: &str = "00000000-0000-4000-8000-000000000002";
const OTHER: &str = "00000000-0000-4000-8000-000000000003";
const SOURCE: &str = "\\\\server\\share\\clip.wav";

fn command(op: &str, id: Option<&str>, fields: Value) -> DocCommand {
    DocCommand {
        op: op.into(),
        target_id: id.map(str::to_owned),
        fields: serde_json::from_value(fields).unwrap(),
    }
}
fn format() -> DocCommand {
    command(
        "project.setFormat",
        None,
        json!({"sampleRateHz":48000, "bpm":120}),
    )
}
fn track(id: Option<&str>) -> DocCommand {
    command("track.add", id, json!({"name":"Audio", "kind":"audio"}))
}
fn clip(id: Option<&str>) -> DocCommand {
    command(
        "clip.add",
        id,
        json!({"trackId":TRACK, "sourcePath":SOURCE, "sourceStartFrame":10, "timelineStartTick":480, "lengthFrames":1000}),
    )
}
fn apply(doc: &mut Document, cmd: &DocCommand) -> DocCommand {
    doc.apply(cmd, &mut || panic!("resolved command asked for an id"))
        .unwrap()
}
fn project() -> Document {
    let mut doc = Document::default();
    apply(&mut doc, &format());
    apply(&mut doc, &track(Some(TRACK)));
    doc
}
fn refused(doc: &mut Document, cmd: &DocCommand, code: &str) {
    let before = doc.clone();
    let error = doc.apply(cmd, &mut || OTHER.into()).unwrap_err();
    assert_eq!(error.code, code, "{cmd:?}: {error:?}");
    assert!(!error.english_detail.is_empty());
    if code == "DOC_COMMAND_INVALID" {
        assert_eq!(error.params["op"], cmd.op);
    }
    if code == "DOC_TARGET_NOT_FOUND" {
        let target = if cmd.op == "clip.add" {
            cmd.fields["trackId"].as_str().unwrap()
        } else {
            cmd.target_id.as_deref().unwrap()
        };
        assert_eq!(error.params["target"], target);
    }
    assert_eq!(*doc, before, "failed command changed the document");
}

#[test]
fn tick_resolution_matches_the_document_timebase() {
    assert_eq!(TICKS_PER_QUARTER, 480);
}

#[test]
fn every_operation_effect_resolved_form_and_replay() {
    let mut doc = Document::default();
    assert_eq!(doc.revision(), 0);
    assert_eq!(doc.sample_rate_hz(), None);
    assert_eq!(
        doc.tempo_map(),
        &[wire::Tempo {
            tick: 0,
            bpm: 120.0
        }]
    );
    assert_eq!(
        doc.meter_map(),
        &[wire::Meter {
            bar: 0,
            num: 4,
            den: 4
        }]
    );
    assert!(doc.load_project().is_none());
    assert_eq!(doc.content_end(), 0);
    let mut resolved = vec![apply(&mut doc, &format())];
    assert_eq!(resolved[0], format());
    let added = doc.apply(&track(None), &mut || TRACK.into()).unwrap();
    assert_eq!(added, track(Some(TRACK)));
    assert_eq!(
        (
            doc.tracks()[0].gain_db,
            doc.tracks()[0].pan,
            doc.tracks()[0].mute
        ),
        (0.0, 0.0, false)
    );
    resolved.push(added);
    let added = doc.apply(&clip(None), &mut || CLIP.into()).unwrap();
    assert_eq!(added.target_id.as_deref(), Some(CLIP));
    for (key, value) in [
        ("gainDb", json!(0.0)),
        ("fadeInFrames", json!(0)),
        ("fadeOutFrames", json!(0)),
    ] {
        assert_eq!(added.fields[key], value);
    }
    assert_eq!(doc.tracks()[0].clips[0].timeline_start_tick, 480);
    resolved.push(added);
    let set = command(
        "track.set",
        Some(TRACK),
        json!({"name":"Renamed", "gainDb":-3.5, "pan":-1, "mute":true}),
    );
    assert_eq!(apply(&mut doc, &set), set);
    assert_eq!(
        (
            doc.tracks()[0].name.as_str(),
            doc.tracks()[0].gain_db,
            doc.tracks()[0].pan,
            doc.tracks()[0].mute
        ),
        ("Renamed", -3.5, -1.0, true)
    );
    resolved.push(set);
    let remove = command("clip.remove", Some(CLIP), json!({}));
    assert_eq!(apply(&mut doc, &remove), remove);
    assert!(doc.tracks()[0].clips.is_empty());
    resolved.push(remove);
    resolved.push(apply(&mut doc, &clip(Some(CLIP))));
    let remove = command("track.remove", Some(TRACK), json!({}));
    assert_eq!(apply(&mut doc, &remove), remove);
    assert!(doc.tracks().is_empty());
    resolved.push(remove);
    let mut replay = Document::default();
    for cmd in &resolved {
        apply(&mut replay, cmd);
    }
    assert_eq!(replay, doc);
    assert_eq!(doc.revision(), resolved.len() as u64);
}

#[test]
fn optional_clip_values_are_preserved_and_names_count_scalars() {
    let mut doc = project();
    let mut add = clip(Some(CLIP));
    add.fields.extend(
        serde_json::from_value::<BTreeMap<String, Value>>(
            json!({"gainDb":24,"fadeInFrames":400,"fadeOutFrames":600}),
        )
        .unwrap(),
    );
    let resolved = apply(&mut doc, &add);
    assert_eq!(resolved.fields["gainDb"], json!(24.0));
    let c = &doc.tracks()[0].clips[0];
    assert_eq!(
        (c.gain_db, c.fade_in_frames, c.fade_out_frames),
        (24.0, 400, 600)
    );
    let name = "\u{1f3b5}".repeat(128);
    apply(
        &mut doc,
        &command("track.set", Some(TRACK), json!({"name":name})),
    );
    refused(
        &mut doc,
        &command(
            "track.set",
            Some(TRACK),
            json!({"name":"\u{1f3b5}".repeat(129)}),
        ),
        "DOC_COMMAND_INVALID",
    );
}

#[test]
fn supplied_ids_are_kept_and_all_ids_share_one_namespace() {
    let mut doc = project();
    apply(&mut doc, &clip(Some(CLIP)));
    for id in [
        TRACK,
        CLIP,
        "invalid",
        "00000000-0000-4000-8000-00000000000A",
    ] {
        refused(&mut doc, &track(Some(id)), "DOC_COMMAND_INVALID");
        refused(&mut doc, &clip(Some(id)), "DOC_COMMAND_INVALID");
    }
    let mut no_id = track(None);
    assert!(doc.apply(&no_id, &mut || "bad source id".into()).is_err());
    no_id.target_id = Some(OTHER.into());
    assert_eq!(apply(&mut doc, &no_id).target_id.as_deref(), Some(OTHER));
}

#[test]
fn unknown_missing_mistyped_and_out_of_range_fields_are_atomic() {
    let mut doc = project();
    let commands = [
        format(),
        track(Some(OTHER)),
        clip(Some(CLIP)),
        command("track.set", Some(TRACK), json!({"name":"New"})),
        command("track.remove", Some(TRACK), json!({})),
    ];
    for base in &commands {
        let mut bad = base.clone();
        bad.fields.insert("unknown".into(), json!(0));
        refused(&mut doc, &bad, "DOC_COMMAND_INVALID");
        if base.op != "track.set" {
            for key in base.fields.keys() {
                let mut bad = base.clone();
                bad.fields.remove(key);
                refused(&mut doc, &bad, "DOC_COMMAND_INVALID");
            }
        }
        for key in base.fields.keys() {
            for value in [Value::Null, json!([]), json!({}), json!(true)] {
                let mut bad = base.clone();
                bad.fields.insert(key.clone(), value);
                refused(&mut doc, &bad, "DOC_COMMAND_INVALID");
            }
        }
    }
    for (key, values) in [
        (
            "sampleRateHz",
            vec![json!(7999), json!(384001), json!(48000.5)],
        ),
        ("bpm", vec![json!(0), json!(-1), json!(1000.1)]),
    ] {
        for value in values {
            let mut cmd = format();
            cmd.fields.insert(key.into(), value);
            refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
        }
    }
    for fields in [
        json!({}),
        json!({"name":""}),
        json!({"name":"a".repeat(129)}),
        json!({"gainDb":24.01}),
        json!({"pan":-1.01}),
        json!({"pan":1.01}),
        json!({"mute":0}),
        json!({"name":"valid","mute":null}),
    ] {
        refused(
            &mut doc,
            &command("track.set", Some(TRACK), fields),
            "DOC_COMMAND_INVALID",
        );
    }
    for (key, value) in [("name", json!("")), ("kind", json!("instrument"))] {
        let mut cmd = track(Some(OTHER));
        cmd.fields.insert(key.into(), value);
        refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
    }
    for (key, values) in [
        (
            "sourcePath",
            vec![
                json!("relative.wav"),
                json!("\\rooted.wav"),
                json!(format!("{SOURCE}\0")),
            ],
        ),
        ("sourceStartFrame", vec![json!(-1), json!(0.5)]),
        ("timelineStartTick", vec![json!(-1), json!(0.5)]),
        ("lengthFrames", vec![json!(0), json!(-1), json!(1.5)]),
        ("gainDb", vec![json!(24.1), Value::Null]),
        (
            "fadeInFrames",
            vec![json!(1001), json!(-1), json!(0.5), Value::Null],
        ),
        (
            "fadeOutFrames",
            vec![json!(1001), json!(-1), json!(0.5), Value::Null],
        ),
    ] {
        for value in values {
            let mut cmd = clip(Some(CLIP));
            cmd.fields.insert(key.into(), value);
            refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
        }
    }
    let mut overflow = clip(Some(CLIP));
    overflow
        .fields
        .insert("fadeInFrames".into(), json!(u64::MAX));
    overflow
        .fields
        .insert("fadeOutFrames".into(), json!(u64::MAX));
    refused(&mut doc, &overflow, "DOC_COMMAND_INVALID");
    refused(
        &mut doc,
        &command("unknown", None, json!({})),
        "DOC_COMMAND_INVALID",
    );
    refused(
        &mut doc,
        &command(
            "project.setFormat",
            Some(TRACK),
            json!({"sampleRateHz":48000,"bpm":120}),
        ),
        "DOC_COMMAND_INVALID",
    );
}

#[test]
fn target_errors_and_state_rules_leave_revision_unchanged() {
    let mut doc = project();
    for op in ["track.remove", "track.set", "clip.remove"] {
        let fields = if op == "track.set" {
            json!({"name":"New"})
        } else {
            json!({})
        };
        for id in [
            None,
            Some("bad"),
            Some("00000000-0000-4000-8000-00000000000A"),
        ] {
            refused(
                &mut doc,
                &command(op, id, fields.clone()),
                "DOC_COMMAND_INVALID",
            );
        }
        refused(
            &mut doc,
            &command(op, Some(OTHER), fields),
            "DOC_TARGET_NOT_FOUND",
        );
    }
    let mut cmd = clip(Some(CLIP));
    cmd.fields.insert("trackId".into(), json!("bad"));
    refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
    cmd.fields.insert("trackId".into(), json!(OTHER));
    refused(&mut doc, &cmd, "DOC_TARGET_NOT_FOUND");
    let mut unset = Document::default();
    apply(&mut unset, &track(Some(TRACK)));
    refused(&mut unset, &clip(Some(CLIP)), "DOC_COMMAND_INVALID");
    apply(
        &mut doc,
        &command(
            "track.add",
            Some(OTHER),
            json!({"name":"Vocal","kind":"vocal"}),
        ),
    );
    cmd.fields.insert("trackId".into(), json!(OTHER));
    refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
    apply(&mut doc, &clip(Some(CLIP)));
    refused(&mut doc, &format(), "DOC_COMMAND_INVALID");
    refused(
        &mut doc,
        &command("clip.remove", Some(CLIP), json!({"extra":1})),
        "DOC_COMMAND_INVALID",
    );
}

#[test]
fn tick_conversion_matches_integer_rounding_through_one_hundred_thousand() {
    for (bpm, rate) in [(120, 48000), (137, 44100), (999, 8000)] {
        for tick in 0..=100000 {
            let numerator = i128::from(tick) * 60 * i128::from(rate);
            let denominator = 480 * i128::from(bpm);
            let exact = (2 * numerator + denominator) / (2 * denominator);
            assert_eq!(
                tick_to_frame(
                    tick,
                    &[wire::Tempo {
                        tick: 0,
                        bpm: bpm as f64
                    }],
                    rate
                ),
                Some(exact as i64)
            );
            assert_eq!(
                tick_to_frame(
                    -tick,
                    &[wire::Tempo {
                        tick: 0,
                        bpm: bpm as f64
                    }],
                    rate
                ),
                Some(-(exact as i64))
            );
            if bpm == 120 {
                assert_eq!(exact, i128::from(tick) * 50);
            }
        }
    }
    assert_eq!(
        tick_to_frame(
            12,
            &[wire::Tempo {
                tick: 0,
                bpm: 960.0
            }],
            8000
        ),
        Some(13)
    );
    assert_eq!(
        tick_to_frame(
            -12,
            &[wire::Tempo {
                tick: 0,
                bpm: 960.0
            }],
            8000
        ),
        Some(-13)
    );
}

#[test]
fn graph_load_and_content_end_keep_order_and_use_ticks() {
    let mut doc = project();
    apply(&mut doc, &clip(Some(CLIP)));
    apply(
        &mut doc,
        &command(
            "track.add",
            Some(OTHER),
            json!({"name":"Voice","kind":"vocal"}),
        ),
    );
    let graph = doc.graph().unwrap();
    assert_eq!(graph.tracks.len(), 2);
    assert_eq!(graph.tracks[0].track_id, TRACK);
    assert!(graph.tracks[1].clips.is_empty());
    let c = &graph.tracks[0].clips[0];
    assert_eq!(
        (
            c.source_start_frame,
            c.timeline_start_frame,
            c.length_frames
        ),
        (10, 24000, 1000)
    );
    assert!(graph.buses.is_empty() && graph.sends.is_empty() && graph.inserts.is_empty());
    assert_eq!(doc.content_end(), 25000);
    let load = doc.load_project().unwrap();
    assert_eq!(load.graph, graph);
    assert_eq!(load.revision, 4);
    assert_eq!(load.sample_rate_hz, 48000);
    assert_eq!(load.tempo_map, doc.tempo_map());
    assert_eq!(load.meter_map, doc.meter_map());
    assert!(!load.metronome.enabled && !load.metronome.include_in_export);
    assert_eq!(doc.snapshot().tracks[1].name, "Voice");
}

#[test]
fn windows_path_syntax_covers_drive_unc_and_extended_roots() {
    let drive = format!("{}{}{}clip.wav", 'Q', ':', '\\');
    for path in [
        drive.clone(),
        SOURCE.into(),
        "//server/share/file".into(),
        format!("\\\\?\\{drive}"),
        "\\\\?\\UNC\\server\\share\\file".into(),
        "\\\\?\\Volume{00000000-0000-0000-0000-000000000000}\\file".into(),
    ] {
        assert!(absolute_windows_path(&path), "{path}");
    }
    for path in [
        "",
        "relative",
        "\\file",
        "//server",
        "\\\\.\\pipe\\file",
        "\\\\server\\",
        "\\\\?\\relative",
    ] {
        assert!(!absolute_windows_path(path), "{path}");
    }
}

#[test]
fn deterministic_template_resets_content_and_preserves_revision() {
    let mut request = TestProject {
        template: TestTemplate::WavPlayback,
        seed: 42,
        params: serde_json::from_value(json!({"wavPath":SOURCE,"lengthFrames":1000})).unwrap(),
    };
    let (mut a, mut b) = (Document::default(), Document::default());
    a.new_test_project(&request).unwrap();
    b.new_test_project(&request).unwrap();
    assert_eq!(a, b);
    assert_eq!(
        serde_json::to_vec(&a).unwrap(),
        serde_json::to_vec(&b).unwrap()
    );
    assert_eq!(
        (a.revision(), a.sample_rate_hz(), a.content_end()),
        (3, Some(TEST_SAMPLE_RATE_HZ as u32), 1000)
    );
    assert_eq!(a.tracks()[0].name, "Audio 1");
    let ids = a.snapshot();
    a.new_test_project(&request).unwrap();
    assert_eq!(a.revision(), 6);
    assert_eq!(a.snapshot().tracks, ids.tracks);
    request.seed += 1;
    b.new_test_project(&request).unwrap();
    assert_ne!(a.tracks()[0].track_id, b.tracks()[0].track_id);
    assert!(valid_uuid(&a.tracks()[0].track_id));
    for template in [
        TestTemplate::Notes5000,
        TestTemplate::ClickTrack,
        TestTemplate::Stems32,
        TestTemplate::Stems1GB,
    ] {
        request.template = template;
        let before = a.clone();
        let error = a.new_test_project(&request).unwrap_err();
        assert_eq!(error.code, "DOC_TEMPLATE_UNSUPPORTED");
        assert_eq!(
            error.params["template"],
            serde_json::to_value(&request.template).unwrap()
        );
        assert_eq!(a, before);
    }
    request.template = TestTemplate::WavPlayback;
    for params in [
        json!({}),
        json!({"wavPath":SOURCE}),
        json!({"wavPath":"relative","lengthFrames":1}),
        json!({"wavPath":SOURCE,"lengthFrames":0}),
        json!({"wavPath":SOURCE,"lengthFrames":1,"extra":0}),
        json!({"wavPath":SOURCE,"lengthFrames":1,"bpm":0}),
        json!({"wavPath":SOURCE,"lengthFrames":1,"sampleRateHz":7999}),
    ] {
        request.params = serde_json::from_value(params).unwrap();
        let before = a.clone();
        let error = a.new_test_project(&request).unwrap_err();
        assert_eq!(error.code, "DOC_COMMAND_INVALID");
        assert_eq!(error.params["op"], "doc.newTestProject");
        assert_eq!(a, before);
    }
}

#[test]
fn format_and_template_use_the_requested_rate_and_tempo() {
    let mut doc = Document::default();
    apply(
        &mut doc,
        &command(
            "project.setFormat",
            None,
            json!({"sampleRateHz":44100,"bpm":90}),
        ),
    );
    assert_eq!(doc.sample_rate_hz(), Some(44100));
    assert_eq!(doc.tempo_map(), &[wire::Tempo { tick: 0, bpm: 90.0 }]);
    apply(&mut doc, &track(Some(TRACK)));
    apply(&mut doc, &clip(Some(CLIP)));
    assert_eq!(
        doc.graph().unwrap().tracks[0].clips[0].timeline_start_frame,
        29400
    );
    doc.new_test_project(&TestProject {
        template: TestTemplate::WavPlayback,
        seed: 1,
        params: serde_json::from_value(
            json!({"wavPath":SOURCE,"lengthFrames":1000,"sampleRateHz":44100,"bpm":90}),
        )
        .unwrap(),
    })
    .unwrap();
    assert_eq!(doc.sample_rate_hz(), Some(44100));
    assert_eq!(doc.tempo_map(), &[wire::Tempo { tick: 0, bpm: 90.0 }]);
    for rate in [8000, 384000] {
        let mut empty = Document::default();
        apply(
            &mut empty,
            &command(
                "project.setFormat",
                None,
                json!({"sampleRateHz":rate,"bpm":1000}),
            ),
        );
        assert_eq!(empty.sample_rate_hz(), Some(rate));
        assert_eq!(empty.tempo_map()[0].bpm, 1000.0);
    }
}

#[test]
fn safe_integer_bound_checks_fields_conversion_and_content_end() {
    let mut doc = project();
    let mut cmd = clip(Some(CLIP));
    cmd.fields
        .insert("lengthFrames".into(), json!(MAX_SAFE_INTEGER - 24000));
    apply(&mut doc, &cmd);
    assert_eq!(doc.content_end(), MAX_SAFE_INTEGER);
    let mut doc = project();
    cmd.fields
        .insert("lengthFrames".into(), json!(MAX_SAFE_INTEGER - 24000 + 1));
    refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
    // Only sourceStartFrame depends on the field bound alone; the others are also refused by the
    // conversion, clip-end or fade-sum rules.
    for field in [
        "sourceStartFrame",
        "timelineStartTick",
        "lengthFrames",
        "fadeInFrames",
        "fadeOutFrames",
    ] {
        let mut cmd = clip(Some(CLIP));
        cmd.fields.insert(field.into(), json!(MAX_SAFE_INTEGER + 1));
        refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
    }
    let mut cmd = clip(Some(CLIP));
    cmd.fields
        .insert("sourceStartFrame".into(), json!(MAX_SAFE_INTEGER));
    apply(&mut doc, &cmd);
    let mut doc = project();
    let mut cmd = clip(Some(CLIP));
    cmd.fields
        .insert("timelineStartTick".into(), json!(MAX_SAFE_INTEGER));
    refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
    assert_eq!(tick_to_frame(1, &[], 48000), None);
    assert_eq!(
        tick_to_frame(
            1,
            &[wire::Tempo {
                tick: 0,
                bpm: f64::MIN_POSITIVE
            }],
            48000
        ),
        None
    );
    assert_eq!(
        tick_to_frame(
            i64::MAX,
            &[wire::Tempo {
                tick: 0,
                bpm: 120.0
            }],
            48000
        ),
        None
    );
    let mut cmd = clip(Some(CLIP));
    cmd.fields.insert("fadeInFrames".into(), json!(600));
    cmd.fields.insert("fadeOutFrames".into(), json!(600));
    refused(&mut doc, &cmd, "DOC_COMMAND_INVALID");
}

#[test]
fn text_replay_matches_after_each_command_and_graph_keeps_mix_values() {
    let mut doc = Document::default();
    let mut replay = Document::default();
    let ids = [TRACK, OTHER];
    let mut commands = vec![format(), track(Some(TRACK)), track(Some(OTHER))];
    for (n, id) in [
        CLIP,
        "00000000-0000-4000-8000-000000000004",
        "00000000-0000-4000-8000-000000000005",
    ]
    .into_iter()
    .enumerate()
    {
        commands.push(command("clip.add", Some(id), json!({"trackId":ids[n % 2],"sourcePath":SOURCE,
            "sourceStartFrame":100+n,"timelineStartTick":if n==0 { 960 } else { 480 },"lengthFrames":1000,
            "gainDb":-4.0,"fadeInFrames":100,"fadeOutFrames":200})));
    }
    commands.push(command(
        "track.set",
        Some(TRACK),
        json!({"gainDb":-6,"pan":0.5,"mute":true}),
    ));
    commands.push(command(
        "track.set",
        Some(OTHER),
        json!({"gainDb":-2,"pan":-0.5,"mute":true}),
    ));
    for cmd in commands {
        let resolved = apply(&mut doc, &cmd);
        let text = serde_json::to_string(&resolved).unwrap();
        let decoded: DocCommand = serde_json::from_str(&text).unwrap();
        apply(&mut replay, &decoded);
        assert_eq!(doc, replay);
    }
    assert_eq!(doc.content_end(), 49000);
    let graph = doc.graph().unwrap();
    for (n, track) in graph.tracks.iter().enumerate() {
        assert_eq!(
            (track.gain_db, track.pan, track.mute),
            if n == 0 {
                (-6.0, 0.5, true)
            } else {
                (-2.0, -0.5, true)
            }
        );
        for clip in &track.clips {
            assert_eq!(
                (clip.gain_db, clip.fade_in_frames, clip.fade_out_frames),
                (-4.0, 100, 200)
            );
        }
    }
}

/// Commands at random out of few ids, so that many a command is refused and many an id comes back after a removal.
struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, end: u64) -> u64 {
        self.next() % end
    }
    /// From 0 to 1, with all the digits that a double can have.
    fn part(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Tracks and clips have ids of their own and a few that both can get.
    fn id(&mut self, op: &str) -> String {
        let number = if op.starts_with("clip") {
            4 + self.below(16)
        } else {
            self.below(6)
        };
        format!("00000000-0000-4000-8000-{number:012x}")
    }
    /// Any operation that `apply` knows. A new one belongs here, or nothing shows that it can be replayed.
    fn command(&mut self) -> DocCommand {
        let (op, mut fields) = match self.below(12) {
            0 => (
                "project.setFormat",
                json!({"sampleRateHz":8000 + self.below(376_001),"bpm":1000.0 * (1.0 - self.part())}),
            ),
            1..=3 => (
                "track.add",
                json!({"name":format!("Track {}", self.below(100)),
                    "kind":if self.below(4) == 0 { "vocal" } else { "audio" }}),
            ),
            4 => ("track.remove", json!({})),
            5..=6 => (
                "track.set",
                json!({"name":format!("Set {}", self.below(100)),"gainDb":24.0 - 100.0 * self.part(),
                    "pan":1.0 - 2.0 * self.part(),"mute":self.below(2) == 0}),
            ),
            7..=10 => (
                "clip.add",
                json!({"trackId":self.id("track"),"sourcePath":SOURCE,"sourceStartFrame":self.below(1 << 40),
                    "timelineStartTick":self.below(1 << 20),"lengthFrames":1000 + self.below(1 << 30),
                    "gainDb":-0.0 - 100.0 * self.part() * self.below(2) as f64,
                    "fadeInFrames":self.below(500),"fadeOutFrames":self.below(500)}),
            ),
            _ => ("clip.remove", json!({})),
        };
        let optional: &[&str] = match op {
            "track.set" => &["name", "gainDb", "pan", "mute"],
            "clip.add" => &["gainDb", "fadeInFrames", "fadeOutFrames"],
            _ => &[],
        };
        for name in optional {
            if self.below(3) == 0 {
                fields.as_object_mut().unwrap().remove(*name);
            }
        }
        let given = op != "project.setFormat" && (!op.ends_with(".add") || self.below(2) == 0);
        command(op, given.then(|| self.id(op)).as_deref(), fields)
    }
}

/// The command as a reader of its text gets it.
fn read(command: &DocCommand) -> DocCommand {
    let text = utai_protocol::runtime::encode("DocCommand", command).unwrap();
    let (read, unknown) = utai_protocol::runtime::decode("DocCommand", &text).unwrap();
    assert_eq!(unknown, 0);
    read
}
fn replayed(commands: &[DocCommand]) -> Replay {
    let mut replay = Replay::default();
    for command in commands {
        replay.apply(command).unwrap();
    }
    replay
}
fn same(made: &Document, doc: &Document) {
    assert_eq!(made, doc);
    // This one also tells 0 from -0.
    assert_eq!(format!("{made:?}"), format!("{doc:?}"));
}

#[test]
fn a_replay_and_the_commands_of_a_document_make_it_again() {
    let mut applied = BTreeMap::<String, u32>::new();
    let mut refused = 0;
    for seed in 1..=20 {
        let mut dice = Dice(seed);
        let mut doc = Document::default();
        let mut recorded = vec![];
        for _ in 0..200 {
            let asked = dice.command();
            match doc.apply(&asked, &mut || dice.id(&asked.op)) {
                Ok(resolved) => {
                    recorded.push(read(&resolved));
                    same(&replayed(&recorded).finish(doc.revision()), &doc);
                    let commands: Vec<_> = doc.commands().map(|command| read(&command)).collect();
                    same(&replayed(&commands).finish(doc.revision()), &doc);
                    *applied.entry(resolved.op).or_default() += 1;
                }
                Err(error) => {
                    let refusal = replayed(&recorded).apply(&asked).unwrap_err();
                    assert_eq!(refusal, error, "{asked:?}");
                    refused += 1;
                }
            }
        }
    }
    println!("applied {applied:?}, refused {refused}");
    // `Dice::command` has to give every operation.
    assert!(OPERATIONS.iter().all(|op| applied.contains_key(*op)));
    assert!(applied.values().all(|count| *count > 50) && refused > 50);
}

#[test]
fn a_replay_gives_no_id_and_knows_which_are_free() {
    let mut recorded = vec![format(), track(Some(TRACK)), clip(Some(CLIP))];
    for add in [
        track(None),
        clip(None),
        track(Some(TRACK)),
        track(Some(CLIP)),
        clip(Some(TRACK)),
        clip(Some(CLIP)),
    ] {
        let error = replayed(&recorded).apply(&add).unwrap_err();
        assert_eq!(error.code, "DOC_COMMAND_INVALID");
        assert!(error.english_detail.contains("unused"), "{error:?}");
    }
    // The clips of a track go with it, and all of them can come back under their old ids.
    recorded.extend([
        command("track.remove", Some(TRACK), json!({})),
        track(Some(TRACK)),
        clip(Some(CLIP)),
        command("clip.remove", Some(CLIP), json!({})),
        clip(Some(CLIP)),
    ]);
    replayed(&recorded);
}
