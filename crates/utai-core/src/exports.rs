// SPDX-License-Identifier: GPL-3.0-or-later
//! How the exports of audio become tasks (docs/dev/core.md, "Exports"). Nothing here has a clock or a link.
use crate::runtime::{AUDIO_REQUEST_TIMEOUT_MS, app_error, gone, timeout};
use serde_json::json;
use std::time::Duration;
use utai_errors::ErrorCode;
use utai_protocol::types::*;

/// Who asked audio to cancel an export.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum By {
    Page,
    /// Audio did not answer `export.run`, so the page that asked for the export has an error and no task id.
    Core,
}
/// What core knows of an export that has not ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum State {
    /// Audio has not answered `export.run`. The export is no task yet.
    Asked,
    /// Without a link this only means that nobody has told an end. Then `engine.describe` decides.
    Running,
    /// Audio has not answered `task.cancel`.
    Cancelling(By),
    /// Audio has accepted the cancel. From now on the export can leave no new file.
    Cancelled(By),
    /// Audio did not accept the cancel of core: the new file gets its name in this moment, or the export has ended.
    Deciding,
}
pub(crate) enum Event {
    /// The answer to `export.run`.
    Taken(Result<(), ErrorObject>),
    /// A page wants the export cancelled, and waits for the answer.
    Cancel,
    /// The answer to `task.cancel`, or why it did not reach audio.
    Answered(Result<bool, ErrorObject>),
    /// The state has lasted so long.
    Waited(Duration),
    LinkLost,
    Finished(ExportFinished),
    /// Audio does not know the export, or its process has ended.
    Forgotten,
}
/// What core does then, in this order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    /// The page that asked for the export gets the task id, or this error.
    Answer(Result<(), ErrorObject>),
    /// The export becomes a task.
    Begin,
    /// Audio gets `task.cancel`.
    Cancel,
    /// The pages that wait for a cancel get this.
    AnswerCancel(Result<bool, ErrorObject>),
    /// The task ends.
    End(End),
}
/// How a task ends. A task that failed or was lost always says why.
pub(crate) type End = (TaskState, Option<ErrorObject>);

/// What follows for one export. Without a next state core is done with it, and nothing that comes later counts.
pub(crate) fn step(state: State, event: Event, run: &ExportRun) -> (Option<State>, Vec<Act>) {
    use State::*;
    let is_over = |time: Duration| time >= Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS);
    let late = || timeout(AUDIO_REQUEST_TIMEOUT_MS);
    let ends = |end: End| {
        let mut acts = vec![];
        if state == Asked {
            acts.extend([Act::Answer(Ok(())), Act::Begin]);
        }
        if matches!(state, Cancelling(_)) {
            acts.push(Act::AnswerCancel(Ok(end.0 == TaskState::Cancelled)));
        }
        acts.push(Act::End(end));
        (None, acts)
    };
    match (state, event) {
        (Asked, Event::Taken(Ok(()))) => (Some(Running), vec![Act::Answer(Ok(())), Act::Begin]),
        (Asked, Event::Taken(Err(error))) => (None, vec![Act::Answer(Err(error))]),
        // Nobody else can cancel it: no page has the id. So it becomes a task, and core cancels it.
        (Asked, Event::Waited(time)) if is_over(time) => (
            Some(Cancelling(By::Core)),
            vec![Act::Answer(Err(late())), Act::Begin, Act::Cancel],
        ),
        (Asked, Event::LinkLost) => (Some(Running), vec![Act::Answer(Err(gone())), Act::Begin]),
        (Running, Event::Cancel) => (Some(Cancelling(By::Page)), vec![Act::Cancel]),
        (Cancelling(_), Event::Cancel) => (Some(state), vec![]),
        (_, Event::Cancel) => {
            let accepted = matches!(state, Cancelled(_));
            (Some(state), vec![Act::AnswerCancel(Ok(accepted))])
        }
        (Cancelling(by), Event::Answered(answer)) => {
            let next = match (&answer, by) {
                (Ok(true), by) => Cancelled(by),
                (_, By::Page) => Running,
                (_, By::Core) => Deciding,
            };
            (Some(next), vec![Act::AnswerCancel(answer)])
        }
        (Cancelling(_), Event::LinkLost) => (Some(Running), vec![Act::AnswerCancel(Err(gone()))]),
        (Deciding, Event::LinkLost) => (Some(Running), vec![]),
        (Cancelling(_), Event::Waited(time)) if is_over(time) => (
            None,
            vec![Act::AnswerCancel(Err(late())), Act::End(lost(run))],
        ),
        (Deciding, Event::Waited(time)) if is_over(time) => ends(lost(run)),
        (Cancelled(by), Event::Waited(time)) if is_over(time) => ends(cancelled(by)),
        (Cancelled(by), Event::Forgotten) => ends(cancelled(by)),
        (_, Event::Forgotten) => ends(lost(run)),
        // The answer can come after core has given the export up.
        (Running | Cancelling(_) | Deciding, Event::Taken(Err(error))) => {
            ends((TaskState::Failed, Some(error)))
        }
        (_, Event::Finished(finished)) => ends(match (end(finished), state) {
            ((TaskState::Cancelled, _), Cancelling(by) | Cancelled(by)) => cancelled(by),
            ((TaskState::Cancelled, _), Deciding) => cancelled(By::Core),
            (end, _) => end,
        }),
        _ => (Some(state), vec![]),
    }
}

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
/// The end after a cancel. What core cancelled the user did not cancel, so that has failed.
fn cancelled(by: By) -> End {
    let detail = "Audio did not say in time whether it takes the export, so core cancelled it.";
    let late = || utai_ipc::timeout("audio", AUDIO_REQUEST_TIMEOUT_MS, detail);
    match by {
        By::Page => (TaskState::Cancelled, None),
        By::Core => (TaskState::Failed, Some(late())),
    }
}
/// How the task of an export ends when nobody can tell any more what became of it. The new file can be there or not, so
/// the task has not failed: that would say that there is none.
fn lost(run: &ExportRun) -> End {
    let error = app_error(
        ErrorCode::ExportLost,
        json!({"path":run.output_path}),
        "Audio ended, does not know the export or did not answer, so its end is not known.",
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

#[cfg(test)]
mod tests;
