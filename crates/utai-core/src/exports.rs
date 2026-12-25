// SPDX-License-Identifier: GPL-3.0-or-later
//! How the exports of audio become tasks (docs/dev/core.md, "Exports"). Nothing here has a clock or a link.
use crate::{
    records::{Remains, Stage},
    runtime::{AUDIO_REQUEST_TIMEOUT_MS, app_error, gone, timeout},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{path::Path, time::Duration};
use utai_errors::ErrorCode;
use utai_protocol::types::*;

/// Who asked audio to cancel an export.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum By {
    Page,
    /// Audio did not answer `export.run`, so the page that asked for the export has an error and no task id.
    Core,
    /// UtaiEditor ends.
    Quit,
}
/// What core knows of an export that has not ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum State {
    /// The record of the export is on its way to the disk. Audio has not heard of the export.
    Recording,
    /// Audio has not answered `export.run`. The export is no task yet.
    Asked,
    /// Without a link this only means that nobody has told an end. Then `engine.describe` decides.
    Running,
    /// Audio has not answered `task.cancel`.
    Cancelling(By),
    /// Audio has accepted the cancel. From now on the export can leave no new file.
    Cancelled(By),
    /// Audio did not accept a cancel that no page asked for: the new file gets its name in this moment, or the export has
    /// ended.
    Deciding(By),
    /// Audio does not know the export, has ended or does not answer. A thread looks at the partial file.
    Settling,
}
pub(crate) enum Event {
    /// The record is on the disk, or why the export is not begun.
    Recorded(Result<(), ErrorObject>),
    /// The answer to `export.run`.
    Taken(Result<(), ErrorObject>),
    /// A page wants the export cancelled, and waits for the answer.
    Cancel,
    /// Core was asked to end.
    Quit,
    /// The answer to `task.cancel`, or why it did not reach audio.
    Answered(Result<bool, ErrorObject>),
    /// The state has lasted so long.
    Waited(Duration),
    LinkLost,
    /// The end that audio tells, and who has cancelled the export if it was cancelled and this core has not asked for that.
    Finished(ExportFinished, By),
    /// Audio does not know the export, or its process has ended.
    Forgotten,
    /// What the look at the partial file has found.
    Settled(Remains),
}
/// What core does then, in this order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    /// Audio gets the project, if it needs it, and `export.run`.
    Run,
    /// The page that asked for the export gets the task id, or this error.
    Answer(Result<(), ErrorObject>),
    /// The export becomes a task.
    Begin,
    /// Audio gets `task.cancel`.
    Cancel,
    /// The pages that wait for a cancel get this.
    AnswerCancel(Result<bool, ErrorObject>),
    /// A thread looks at the partial file and removes it, unless somebody has it.
    Look,
    /// The task ends.
    End(End),
    /// The record goes: nothing is left to do for the export.
    Forget,
    /// The record says this from now on.
    Mark(Stage),
}
/// How a task ends. A task that failed or was lost always says why.
pub(crate) type End = (TaskState, Option<ErrorObject>);

/// What follows for one export. Without a next state core is done with it, and nothing that comes later counts. When core
/// `quits`, the windows are gone or going, so the next core tells of an end that the user has to know.
pub(crate) fn step(
    state: State,
    event: Event,
    run: &ExportRun,
    quits: bool,
) -> (Option<State>, Vec<Act>) {
    use State::*;
    let is_over = |time: Duration| time >= Duration::from_millis(AUDIO_REQUEST_TIMEOUT_MS);
    let late = || timeout(AUDIO_REQUEST_TIMEOUT_MS);
    // Whoever still waits hears first that the export is a task, and whether a cancel was accepted.
    let answered = |cancel: Result<bool, ErrorObject>| {
        let mut acts = vec![];
        if state == Asked {
            acts.extend([Act::Answer(Ok(())), Act::Begin]);
        }
        if matches!(state, Cancelling(_)) {
            acts.push(Act::AnswerCancel(cancel));
        }
        acts
    };
    let ends_untold = |end: End, untold: bool| {
        let mut acts = answered(Ok(end.0 == TaskState::Cancelled));
        let last = match end.0 {
            TaskState::Failed if untold => Some(Act::Mark(Stage::Cancelled(By::Quit))),
            // The next core looks for itself.
            TaskState::Lost if untold => None,
            // Audio can still make a partial file, or have one that core could not remove.
            TaskState::Lost => Some(Act::Mark(Stage::Ended)),
            _ => Some(Act::Forget),
        };
        acts.push(Act::End(end));
        acts.extend(last);
        (None, acts)
    };
    let ends = |end| ends_untold(end, quits);
    let settles = |cancel| {
        let mut acts = answered(cancel);
        acts.push(Act::Look);
        (Some(Settling), acts)
    };
    // Audio has accepted the cancel, but can no longer tidy up or does not say that it has. A look can take long in a
    // folder that is slow, so the record says before it that the user knows the end.
    let tidies = |by| match cancelled(by, run) {
        end if quits && end.0 == TaskState::Failed => ends(end),
        end => (
            None,
            vec![Act::End(end), Act::Mark(Stage::Ended), Act::Look],
        ),
    };
    let not_begun = |error| (None, vec![Act::Answer(Err(error)), Act::Forget]);
    match (state, event) {
        (Recording, Event::Recorded(Ok(()))) => (Some(Asked), vec![Act::Run]),
        (Recording, Event::Recorded(Err(error))) => not_begun(error),
        (Recording, Event::Waited(time)) if is_over(time) => {
            let detail = "The export was not begun: its record is still being written.";
            not_begun(utai_ipc::timeout("core", AUDIO_REQUEST_TIMEOUT_MS, detail))
        }
        (Asked, Event::Taken(Ok(()))) => (Some(Running), vec![Act::Answer(Ok(())), Act::Begin]),
        (Asked, Event::Taken(Err(error))) => not_begun(error),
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
        // Audio has not heard of it, so nothing that audio does or says is about it.
        (Recording, _) => (Some(state), vec![]),
        (Running, Event::Quit) => (Some(Cancelling(By::Quit)), vec![Act::Cancel]),
        (Cancelling(by), Event::Answered(answer)) => {
            let (next, mark) = match (&answer, by) {
                (Ok(true), _) => (Cancelled(by), Some(Act::Mark(Stage::Cancelled(by)))),
                (_, By::Page) => (Running, None),
                _ => (Deciding(by), None),
            };
            let mut acts = vec![Act::AnswerCancel(answer)];
            acts.extend(mark);
            (Some(next), acts)
        }
        (Cancelling(_), Event::LinkLost) => (Some(Running), vec![Act::AnswerCancel(Err(gone()))]),
        (Deciding(_), Event::LinkLost) => (Some(Running), vec![]),
        (Cancelling(_) | Deciding(_), Event::Waited(time)) if is_over(time) => settles(Err(late())),
        (Cancelled(by), Event::Waited(time)) if is_over(time) => tidies(by),
        (Cancelled(by), Event::Forgotten) => tidies(by),
        (Settling, Event::Forgotten) => (Some(state), vec![]),
        (_, Event::Forgotten) => settles(Ok(false)),
        (Settling, Event::Settled(Remains::Removed)) => ends(interrupted(
            run,
            "Nobody works on the export any more, and its partial file was still there.",
        )),
        (Settling, Event::Settled(_)) => ends(lost(run)),
        (Settling, Event::Waited(time)) if is_over(time) => ends(lost(run)),
        // The answer can come after core has given the export up.
        (Running | Cancelling(_) | Deciding(_) | Settling, Event::Taken(Err(error))) => {
            ends((TaskState::Failed, Some(error)))
        }
        (_, Event::Finished(finished, _)) if finished.outcome != Outcome::Cancelled => {
            ends(end(finished))
        }
        (_, Event::Finished(_, unasked)) => match state {
            Cancelling(by) | Cancelled(by) | Deciding(by) => ends(cancelled(by, run)),
            // A page has cancelled it, and audio took more than the 10 s.
            Settling => ends(cancelled(By::Page, run)),
            // If UtaiEditor ends, audio can hear of that before core.
            _ => ends_untold(cancelled(unasked, run), true),
        },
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
/// The end after a cancel. If the user has not asked for that, the export has failed.
fn cancelled(by: By, run: &ExportRun) -> End {
    match by {
        By::Page => (TaskState::Cancelled, None),
        By::Core => {
            let detail =
                "Audio did not say in time whether it takes the export, so core cancelled it.";
            let error = utai_ipc::timeout("audio", AUDIO_REQUEST_TIMEOUT_MS, detail);
            (TaskState::Failed, Some(error))
        }
        By::Quit => interrupted(run, "UtaiEditor ended while the export ran."),
    }
}
/// The export has stopped, and there is no new file: that gets its name in one step that takes the partial file away.
fn interrupted(run: &ExportRun, detail: &str) -> End {
    let params = json!({"path":run.output_path});
    let error = app_error(ErrorCode::ExportInterrupted, params, detail);
    (TaskState::Failed, Some(error))
}
/// How the task of an export ends when nobody can tell any more what became of it. The new file can be there or not, so
/// the task has not failed: that would say that there is none.
fn lost(run: &ExportRun) -> End {
    let error = app_error(
        ErrorCode::ExportLost,
        json!({"path":run.output_path}),
        "Audio ended, does not know the export or did not answer, and the partial file does not show how it ended.",
    );
    (TaskState::Lost, Some(error))
}

/// What a task tells of the process that worked on it and has ended.
pub(crate) fn diagnostic(ended: ProcEnded) -> Option<WorkerDiagnostic> {
    Some(WorkerDiagnostic {
        role: ended.role,
        pid: ended.pid?,
        exit_code: ended.exit_code,
        exit_code_name: ended.exit_code_name,
        end_class: ended.end_class,
        last_log_lines: ended.last_log_lines,
        dump_path: ended.dump_path,
        no_dump_reason: ended.no_dump_reason,
    })
}

/// What Windows takes for a path, less the prefix that a long one gets on its way there.
const MAX_PATH_UNITS: usize = 32_767 - 8;
/// Why audio could not make a file with this path, or would make another one.
pub(crate) fn check_path(path: &str) -> Result<(), &'static str> {
    if !utai_doc::absolute_windows_path(path) || Path::new(path).file_name().is_none() {
        return Err("outputPath must be an absolute file path.");
    }
    // An empty name after a final separator, "." and ".." are refused here as well.
    utai_storage::check_name(path.rsplit(['\\', '/']).next().unwrap_or_default())?;
    if partial_path(path, NO_TASK).encode_utf16().count() > MAX_PATH_UNITS {
        return Err("outputPath is longer than Windows allows.");
    }
    Ok(())
}
const NO_TASK: &str = "00000000";
/// Where audio writes an export before it gets its name, with the beginning of the task id.
pub(crate) fn partial_path(output: &str, task: &str) -> String {
    format!("{output}.{}.utai-partial", &task[..8])
}
/// Whether core could have made this. What a file says can be anything: a file of the user in the place of the partial one,
/// a device, or what no page could show.
pub(crate) fn is_ours(run: &ExportRun) -> bool {
    let FrameRange {
        start_frame,
        end_frame,
    } = run.range_frames;
    utai_doc::valid_uuid(&run.task_id)
        && check_path(&run.output_path).is_ok()
        && run.temp_path == partial_path(&run.output_path, &run.task_id)
        && (0..end_frame).contains(&start_frame)
        && run.started_at.len() <= 40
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
pub(crate) mod tests;
