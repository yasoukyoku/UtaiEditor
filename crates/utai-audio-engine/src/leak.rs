// SPDX-License-Identifier: GPL-3.0-or-later
//! Deliberately invalid architecture for the byte-verdict positive control.
use crate::project::{self, Project};
use serde_json::json;
use utai_protocol::types::{ErrorObject, Hold, TransportChanged};

pub(crate) fn with_samples(
    project: Option<&Project>,
    mut changed: TransportChanged,
) -> TransportChanged {
    let mut samples = [0.0_f32; 512 * 2];
    if let Some(project) = project {
        project::render(project, changed.frame, &mut samples);
    }
    let hold = changed.hold.get_or_insert_with(|| Hold {
        error: ErrorObject {
            code: "AUDIO_OUTPUT_UNAVAILABLE".into(),
            params: Default::default(),
            english_detail: "Diagnostic control carrying source samples in a message.".into(),
        },
        progress: None,
    });
    hold.error
        .params
        .insert("samples".into(), json!(samples.as_slice()));
    changed
}
