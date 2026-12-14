// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use commands::Fields;

/// Candidate deterministic id layout: splitmix64, big-endian words, UUID version 4/variant 1.
fn next_id(state: &mut u64) -> String {
    fn word(state: &mut u64) -> u64 {
        *state = state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&word(state).to_be_bytes());
    bytes[8..].copy_from_slice(&word(state).to_be_bytes());
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub(super) fn replace(
    document: &mut Document,
    request: &wire::TestProject,
) -> Result<(), wire::ErrorObject> {
    if request.template != wire::TestTemplate::WavPlayback {
        return Err(error(
            "DOC_TEMPLATE_UNSUPPORTED",
            json!({"template": serde_json::to_value(&request.template).expect("template enum")}),
            "The test-project template is unsupported.",
        ));
    }
    let command = wire::DocCommand {
        op: "doc.newTestProject".into(),
        target_id: None,
        fields: request.params.clone(),
    };
    let f = Fields::new(
        &command,
        &["wavPath", "lengthFrames", "sampleRateHz", "bpm"],
    )?;
    let path = f.string("wavPath")?;
    if !absolute_windows_path(path) {
        return Err(invalid_command(
            &command.op,
            "wavPath must be absolute and contain no NUL",
        ));
    }
    let length = f.integer("lengthFrames", 1)?;
    let rate = if command.fields.contains_key("sampleRateHz") {
        f.integer("sampleRateHz", 8000)?
    } else {
        TEST_SAMPLE_RATE_HZ as i64
    };
    if rate > 384000 {
        return Err(invalid_command(
            &command.op,
            "sampleRateHz must be at most 384000",
        ));
    }
    let bpm = if command.fields.contains_key("bpm") {
        f.number("bpm", |n| n > 0.0 && n <= 1000.0)?
    } else {
        DEFAULT_BPM
    };
    let mut next = Document {
        revision: document.revision,
        ..Document::default()
    };
    let mut seed = request.seed;
    let mut ids = || next_id(&mut seed);
    let mut apply = |op: &str, fields: Value| {
        next.apply(
            &wire::DocCommand {
                op: op.into(),
                target_id: None,
                fields: serde_json::from_value(fields).expect("command fields"),
            },
            &mut ids,
        )
    };
    apply(
        "project.setFormat",
        json!({"sampleRateHz": rate, "bpm": bpm}),
    )?;
    let track = apply("track.add", json!({"name": "Audio 1", "kind": "audio"}))?;
    apply(
        "clip.add",
        json!({"trackId": track.target_id.unwrap(), "sourcePath":path, "sourceStartFrame":0, "timelineStartTick":0, "lengthFrames":length}),
    )?;
    *document = next;
    Ok(())
}
