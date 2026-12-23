// SPDX-License-Identifier: GPL-3.0-or-later
//! How the exports of audio become tasks (docs/dev/core.md, "Audio, transport and exports"). Nothing here has a clock or
//! a link.
use crate::runtime::app_error;
use serde_json::json;
use utai_errors::ErrorCode;
use utai_protocol::types::*;

/// How a task ends. A task that failed or was lost always says why.
pub(crate) type End = (TaskState, Option<ErrorObject>);

pub(crate) fn failed() -> ErrorObject {
    app_error(ErrorCode::ExportFailed, json!({}), "The export failed.")
}
/// How the task of an export ends that audio has ended.
pub(crate) fn end(finished: ExportFinished) -> End {
    let state = match finished.outcome {
        Outcome::Completed => TaskState::Completed,
        Outcome::Failed => TaskState::Failed,
        Outcome::Cancelled => TaskState::Cancelled,
        Outcome::Lost => TaskState::Lost,
    };
    let error = finished.error;
    let error = error.or_else(|| (state == TaskState::Failed).then(failed));
    (state, error)
}
/// How the task of an export ends when audio ended before it told what became of it, or does not know it. The new file
/// can be there or not, so the task has not failed: that would say that there is none.
pub(crate) fn lost(run: &ExportRun) -> End {
    let error = app_error(
        ErrorCode::ExportLost,
        json!({"path":run.output_path}),
        "Audio ended or lost the export before it told how the export ended.",
    );
    (TaskState::Lost, Some(error))
}
pub(crate) fn frames(run: &ExportRun) -> u64 {
    (run.range_frames.end_frame - run.range_frames.start_frame).max(0) as u64
}
/// The task of an export that this core did not begin. When it ended is not known.
pub(crate) fn task(export: ExportState) -> Task {
    let (state, error) = export.finished.map_or((TaskState::Running, None), end);
    Task {
        kind: TaskKind::Export,
        state,
        progress: Progress {
            done: export.rendered_frames,
            total: Some(frames(&export.run)),
            unit: ProgressUnit::Frames,
        },
        task_id: export.run.task_id,
        started_at: export.run.started_at,
        ended_at: None,
        error,
        diagnostic: None,
    }
}
