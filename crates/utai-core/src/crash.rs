// SPDX-License-Identifier: GPL-3.0-or-later
//! What core logs about its crash capture (docs/dev/crash-capture.md): what the start did, and every panic. And how a
//! panic ends core.
use crate::runtime::{app_error, write_log};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use utai_crash::{AfterPanic, DUMP_WAIT_MS, DumpOutcome, DumpPlan, PanicEvent, StartReport};
use utai_log::{Level, Logger};

const PANIC_EXIT: i32 = 101;
/// A thread panicked, and the panic hook is about to end core.
static ENDING: AtomicBool = AtomicBool::new(false);

/// Logs what the start of crash capture did. A dump server that was named and is not there is an error with a code.
/// Core runs on without it.
pub fn log_start(log: &Logger, report: &StartReport) {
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

/// Logs every panic from now on and asks for a dump of it, both without the text of Windows. Then core ends with 101.
pub fn report_panics(log: Arc<Logger>) {
    let report = move |event: PanicEvent<'_>| {
        let (level, name) = match event {
            PanicEvent::Panicked { dump, .. } => {
                ENDING.fetch_or(dump != DumpPlan::Recoverable, Ordering::AcqRel);
                (Level::Error, "core.panic")
            }
            PanicEvent::DumpEnded {
                outcome: DumpOutcome::Acknowledged,
                ..
            } => (Level::Info, "crash.panicDump"),
            PanicEvent::DumpEnded { .. } => (Level::Warn, "crash.panicDump"),
        };
        write_log(&log, level, name, event.fields(), None);
    };
    let then = AfterPanic::Exit(PANIC_EXIT);
    utai_crash::report_cleaned_panics(utai_log::without_system_text, report, then);
}

/// The exit code of core when its work is over. After a panic it does not return: the hook of the thread that panicked
/// still waits for the dump, and then it ends core. Core would otherwise take the dump away and end as if nothing had
/// happened.
pub fn exit_code(code: i32) -> i32 {
    if !ENDING.load(Ordering::Acquire) {
        return code;
    }
    // More than the hook needs.
    thread::sleep(Duration::from_millis(DUMP_WAIT_MS.into()) + Duration::from_secs(1));
    PANIC_EXIT
}
