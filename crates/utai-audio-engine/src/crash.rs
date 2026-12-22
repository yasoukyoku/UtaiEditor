// SPDX-License-Identifier: GPL-3.0-or-later
//! What audio logs about its crash capture (docs/dev/crash-capture.md): what the start did, and every panic. And how a
//! panic and the end of audio go together.
use crate::{
    runtime::{app_error, write_log},
    unwind,
};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use utai_crash::{AfterPanic, DUMP_WAIT_MS, DumpOutcome, DumpPlan, PanicEvent, StartReport};
use utai_log::{Level, Logger};

/// The panics that audio must not end before: one that is about to end audio, and one whose dump is on its way.
static OPEN: AtomicU32 = AtomicU32::new(0);

/// Logs what the start of crash capture did. A dump server that was named and is not there is an error with a code.
/// Audio runs on without it.
pub(crate) fn log_start(log: &Logger, report: &StartReport) {
    let level = if report.complete() {
        Level::Info
    } else {
        Level::Warn
    };
    write_log(log, level, "crash.capture", report.fields(), None);
    if let Some((code, params)) = report.channel.error() {
        let detail = "The guardian's dump server took no connection at the start.";
        let error = app_error(code, params, detail);
        write_log(
            log,
            Level::Error,
            "crash.channelFailed",
            json!({"error":error}),
            Some(&error.code),
        );
    }
}

/// Logs every panic from now on, without the text of Windows. One outside a recoverable region asks for a dump. Then
/// `unwind::outer` ends audio, and on a thread without it audio runs on.
pub(crate) fn report_panics(log: Arc<Logger>) {
    let report = move |event: PanicEvent<'_>| {
        let (level, name) = match event {
            PanicEvent::Panicked { dump, .. } => {
                let ends = dump != DumpPlan::Recoverable && unwind::ends_audio();
                if ends || dump == DumpPlan::Asked {
                    OPEN.fetch_add(1, Ordering::AcqRel);
                }
                (Level::Error, "audio.panic")
            }
            PanicEvent::DumpEnded {
                outcome: DumpOutcome::Acknowledged,
                ..
            } => (Level::Info, "crash.panicDump"),
            PanicEvent::DumpEnded { .. } => (Level::Warn, "crash.panicDump"),
        };
        write_log(&log, level, name, event.fields(), None);
        if matches!(event, PanicEvent::DumpEnded { .. }) && !unwind::ends_audio() {
            OPEN.fetch_sub(1, Ordering::AcqRel);
        }
    };
    utai_crash::report_cleaned_panics(utai_log::without_system_text, report, AfterPanic::Return);
}

/// The exit code of audio when its work is over. It waits for the dump of a panic, which the end of audio would take
/// away. If the panic is one that ends audio, `unwind::outer` does so meanwhile and this does not return.
pub(crate) fn exit_code(code: i32) -> i32 {
    // More than the hook needs.
    let until =
        Instant::now() + Duration::from_millis(DUMP_WAIT_MS.into()) + Duration::from_secs(1);
    while OPEN.load(Ordering::Acquire) > 0 {
        if Instant::now() >= until {
            return unwind::PANIC_EXIT;
        }
        thread::sleep(Duration::from_millis(5));
    }
    code
}
