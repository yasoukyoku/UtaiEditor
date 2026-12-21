// SPDX-License-Identifier: GPL-3.0-or-later
//! Offline jobs. The atomic status is the cancellation/commit arbitration point.
use crate::{
    project::{self, Project},
    rt,
    runtime::{Input, app_error, log_held, write_log},
    unwind,
};
use serde_json::json;
use std::{
    fs, io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_audio_wav::{self as wav, Encoder};
use utai_errors::ErrorCode;
use utai_log::{Level, Logger};
use utai_protocol::types::*;
use utai_storage::{Failure, PATIENCE, Waited};
pub const EXPORT_LIMIT: usize = 4;
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
pub const RUNNING: u8 = 0;
pub const CANCELLED: u8 = 1;
pub const COMMITTING: u8 = 2;
pub const ENDED: u8 = 3;
/// How long cleanup waits past its deadline for a worker that has passed its commit point: the
/// patience with a held file plus a margin for the last attempt and the worker's terminal record.
pub const COMMIT_GRACE: Duration = Duration::from_millis(1200);
pub struct Job {
    pub serial: u64,
    pub request: ExportRun,
    pub status: Arc<AtomicU8>,
    pub progress: u64,
    pub terminal: Arc<Mutex<Option<ExportFinished>>>,
    pub thread: Option<thread::JoinHandle<()>>,
}
/// Marks a running job cancelled. True when cancellation has won, now or earlier; false when the
/// worker had already passed its commit arbitration point or ended its work.
pub fn cancel_for_cleanup(status: &AtomicU8) -> bool {
    match status.compare_exchange(RUNNING, CANCELLED, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => true,
        Err(previous) => previous == CANCELLED,
    }
}
pub fn format(run: &ExportRun) -> Result<wav::SampleFormat, Box<ErrorObject>> {
    let found = if run.format != ExportFormat::Wav {
        None
    } else {
        match (&run.sample_format, run.bit_depth) {
            (SampleFormat::Int, 16) => Some(wav::SampleFormat::Int16),
            (SampleFormat::Int, 24) => Some(wav::SampleFormat::Int24),
            (SampleFormat::Int, 32) => Some(wav::SampleFormat::Int32),
            (SampleFormat::Float, 32) => Some(wav::SampleFormat::Float32),
            _ => None,
        }
    };
    found.ok_or_else(||Box::new(app_error(ErrorCode::ExportFormatUnsupported,json!({"format":run.format,"bit_depth":run.bit_depth,"sample_format":run.sample_format}),"The export format is not supported.")))
}
pub fn failed_panic() -> ErrorObject {
    app_error(
        ErrorCode::ExportFailed,
        json!({}),
        "Export rendering panicked.",
    )
}
/// Fixed English text: the system's message for an OS error follows the user interface language.
pub fn thread_failed(error: &std::io::Error) -> ErrorObject {
    app_error(
        ErrorCode::ExportFailed,
        json!({}),
        &format!(
            "Export thread could not start (os error {}).",
            error.raw_os_error().unwrap_or(0)
        ),
    )
}
pub fn commit_unfinished() -> ErrorObject {
    app_error(
        ErrorCode::ExportFailed,
        json!({}),
        "The export was still committing its output when audio stopped waiting for it.",
    )
}
pub fn render_caught<T>(
    work: impl FnOnce() -> Result<T, Box<ErrorObject>>,
) -> Result<T, Box<ErrorObject>> {
    unwind::caught(work).unwrap_or_else(|_| Err(Box::new(failed_panic())))
}
pub fn no_project() -> ErrorObject {
    app_error(
        ErrorCode::AudioNoProject,
        json!({}),
        "No project has loaded successfully.",
    )
}
fn write_error(path: &str, e: io::Error) -> Box<ErrorObject> {
    Box::new(app_error(
        ErrorCode::StorageCannotWrite,
        json!({"path":path,"os_error":e.raw_os_error().unwrap_or(0)}),
        "The export could not write or commit its output.",
    ))
}
pub fn spawn(
    job: &Job,
    project: Option<Arc<Project>>,
    send: mpsc::SyncSender<Input>,
    log: Arc<Logger>,
) -> std::io::Result<thread::JoinHandle<()>> {
    let run = job.request.clone();
    let serial = job.serial;
    let status = job.status.clone();
    let terminal = job.terminal.clone();
    thread::Builder::new()
        .name("audio export".into())
        .spawn(move || {
            unwind::outer(|| {
                let result =
                    render_caught(|| work(&run, project.as_deref(), &status, &send, serial, &log));
                let cancelled = status.swap(ENDED, Ordering::AcqRel) == CANCELLED;
                let (outcome, error) = if cancelled {
                    (Outcome::Cancelled, None)
                } else {
                    match result {
                        Ok(()) => (Outcome::Completed, None),
                        Err(e) => (Outcome::Failed, Some(*e)),
                    }
                };
                if outcome != Outcome::Completed {
                    remove_temp(&run.temp_path, &log);
                }
                let finished = ExportFinished {
                    task_id: run.task_id,
                    outcome,
                    error,
                };
                *terminal.lock().unwrap() = Some(finished.clone());
                let _ = send.send(Input::Finished { serial, finished });
            })
        })
}
fn work(
    run: &ExportRun,
    project: Option<&Project>,
    status: &AtomicU8,
    send: &mpsc::SyncSender<Input>,
    serial: u64,
    log: &Logger,
) -> Result<(), Box<ErrorObject>> {
    if status.load(Ordering::Acquire) == CANCELLED {
        return Ok(());
    }
    let project = project.ok_or_else(|| Box::new(no_project()))?;
    let total = (run.range_frames.end_frame - run.range_frames.start_frame) as u64;
    let spec = wav::Spec {
        sample_rate: project.sample_rate,
        channels: rt::CHANNELS as u16,
        format: format(run)?,
    };
    let mut writer = wav::WavWriter::create(&run.temp_path, spec, total)
        .map_err(|e| write_error(&run.output_path, e))?;
    let mut rendered = 0;
    let mut last = Instant::now();
    let mut block = [0.0; rt::BLOCK_FRAMES * rt::CHANNELS];
    while rendered < total {
        if status.load(Ordering::Acquire) == CANCELLED {
            return Ok(());
        }
        let frames = (total - rendered).min(rt::BLOCK_FRAMES as u64) as usize;
        project::render(
            project,
            run.range_frames.start_frame.saturating_add(rendered as i64),
            &mut block[..frames * rt::CHANNELS],
        );
        writer
            .write_frames(&block[..frames * rt::CHANNELS])
            .map_err(|e| write_error(&run.output_path, e))?;
        rendered += frames as u64;
        if last.elapsed() >= PROGRESS_INTERVAL && rendered < total {
            let _ = send.send(Input::Progress {
                serial,
                progress: ExportProgress {
                    task_id: run.task_id.clone(),
                    rendered_frames: rendered,
                    total_frames: total,
                },
            });
            last = Instant::now();
        }
    }
    writer
        .finish()
        .map_err(|e| write_error(&run.output_path, e))?;
    if status
        .compare_exchange(RUNNING, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }
    // The writer is still open, so there is no moment in which the file is closed and has not got its name.
    let replaced = utai_storage::replace(
        writer.file(),
        run.temp_path.as_ref(),
        run.output_path.as_ref(),
        Instant::now() + PATIENCE,
    );
    committed(&run.output_path, replaced, log)
}
/// A failed export means to the user that the file from before is still there. So an export whose file is in place has
/// succeeded, even when flushing its new name failed; its content was flushed before.
pub(crate) fn committed(
    path: &str,
    replaced: Result<Option<Waited>, Failure>,
    log: &Logger,
) -> Result<(), Box<ErrorObject>> {
    match replaced {
        Ok(waited) => {
            log_held(log, path, waited, true);
            Ok(())
        }
        Err(failure) => {
            log_held(log, path, failure.waited, failure.replaced);
            if !failure.replaced {
                return Err(write_error(
                    path,
                    io::Error::from_raw_os_error(failure.os_error),
                ));
            }
            write_log(
                log,
                Level::Warn,
                "export.flushFailed",
                json!({"path":path,"os_error":failure.os_error}),
                None,
            );
            Ok(())
        }
    }
}
pub(crate) fn remove_temp(path: &str, log: &Logger) {
    remove_temp_until(path, log, Instant::now() + PATIENCE);
}
pub(crate) fn remove_temp_until(path: &str, log: &Logger, deadline: Instant) {
    let until = deadline.min(Instant::now() + PATIENCE);
    let (removed, waited) = utai_storage::retry(until, || fs::remove_file(path));
    log_held(log, path, waited, removed.is_ok());
    if let Err(error) = removed
        && error.kind() != io::ErrorKind::NotFound
    {
        write_log(
            log,
            Level::Warn,
            "export.cleanupFailed",
            json!({"path":path,"os_error":error.raw_os_error().unwrap_or(0)}),
            None,
        );
    }
}
