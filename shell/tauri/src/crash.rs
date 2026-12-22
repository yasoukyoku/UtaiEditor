// SPDX-License-Identifier: GPL-3.0-or-later
//! What the shell logs about its crash capture (docs/dev/crash-capture.md): what the start did, and every panic.
use crate::log;
use serde_json::json;
use utai_crash::{AfterPanic, DumpOutcome, PanicEvent, StartReport};
use utai_log::Level;

/// Logs what the start of crash capture did. A dump server that was named and is not there is an error with a code.
/// The shell runs on without it.
pub fn log_start(report: &StartReport) {
    let level = if report.complete() {
        Level::Info
    } else {
        Level::Warn
    };
    log::event_at("crash.capture", level, report.fields());
    if let Some((code, params)) = report.channel.error() {
        let detail = "The guardian's dump server took no connection at the start.";
        let mut error = crate::coded(code.as_str(), detail);
        error.params = serde_json::from_value(params).unwrap_or_default();
        log::event("crash.channelFailed", json!({"error": error}));
    }
}

/// Logs a panic of any thread and asks for a dump of it before the usual report goes to stderr. What happens next does
/// not change. The text of Windows goes neither to the log nor to the dump server.
pub fn report_panics() {
    let report = |event: PanicEvent<'_>| match event {
        PanicEvent::Panicked { .. } => log::event("shell.panic", event.fields()),
        PanicEvent::DumpEnded { outcome, .. } => {
            let level = if outcome == DumpOutcome::Acknowledged {
                Level::Info
            } else {
                Level::Warn
            };
            log::event_at("crash.panicDump", level, event.fields());
        }
    };
    let clean = utai_log::without_system_text;
    utai_crash::report_cleaned_panics(clean, report, AfterPanic::PreviousHook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::{Answer, DEADLINE, TestServer, socket_path};
    use serde_json::Value;
    use std::panic::catch_unwind;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use std::{env, fs, thread};
    use utai_crash_format::Trigger;
    use windows::Win32::Foundation::E_ACCESSDENIED;

    const CHILD: &str = "UTAI_SHELL_TEST_CHILD";
    const RUN: &str = "0123456789abcdef0123456789abcdef";

    /// The process that the test below starts. It does nothing in a run of the tests.
    #[test]
    fn child() {
        if env::var_os(CHILD).is_none() {
            return;
        }
        utai_crash::start(utai_crash::Start::from_environment());
        log::open(|name| env::var(name).ok());
        report_panics();
        let error = windows::core::Error::new(E_ACCESSDENIED, "\u{62d2}\u{7edd}");
        assert!(catch_unwind(move || panic!("failed: {error:?}")).is_err());
    }

    #[test]
    fn a_panic_is_logged_without_the_systems_text_then_dumped_then_reported_as_before() {
        let folder = env::temp_dir().join(format!("utai-shell-crash-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let server =
            TestServer::start_at(socket_path(&env::temp_dir()), &folder, &[Answer::NoDump]);
        let errors = folder.join("stderr.txt");
        let mut child = Command::new(env::current_exe().unwrap())
            .args(["--exact", "crash::tests::child", "--nocapture"])
            .env(CHILD, "1")
            .env("UTAI_LOG_DIR", &folder)
            .env("UTAI_RUN_ID", RUN)
            .env("UTAI_INSTANCE", "shell-a")
            .env(utai_crash::SOCKET_VARIABLE, &server.path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(&errors).unwrap())
            .spawn()
            .unwrap();
        let begin = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if begin.elapsed() > DEADLINE {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("the child did not end within {DEADLINE:?}");
            }
            thread::sleep(Duration::from_millis(5));
        };
        let errors = fs::read_to_string(&errors).unwrap();
        assert!(status.success(), "{status}: {errors}");

        let log = fs::read_to_string(folder.join("shell-a.01234567.0.jsonl")).unwrap();
        let lines: Vec<Value> = log
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let [panicked, dumped] = &lines[..] else {
            panic!("not two lines: {log}");
        };
        assert_eq!(panicked["evt"], "shell.panic");
        assert_eq!(panicked["lvl"], "error");
        let seen = server.seen();
        assert_eq!(seen.requests, 1);
        let (announcement, announced) = &seen.announced[0];
        assert_eq!(announcement.trigger, Trigger::PanicHook);
        for message in [panicked["f"]["message"].as_str().unwrap(), announced] {
            assert!(message.contains("HRESULT(0x80070005)"), "{message}");
            assert!(!message.contains('\u{62d2}'), "{message}");
        }
        drop(seen);
        let location = panicked["f"]["location"].as_str().unwrap();
        assert!(location.contains("crash.rs"), "{location}");
        assert_eq!(panicked["f"]["thread"], "crash::tests::child");
        assert_eq!(panicked["f"]["dump"], "asked");
        assert_eq!(dumped["evt"], "crash.panicDump");
        assert_eq!(dumped["lvl"], "info");
        assert_eq!(dumped["f"]["outcome"], "acknowledged");
        // The report of the standard library, with the text of Windows taken out, as the guardian keeps it.
        assert!(errors.contains("panicked at"), "{errors}");
        assert!(errors.contains("HRESULT(0x80070005)"), "{errors}");
        assert!(!errors.contains('\u{62d2}'), "{errors}");
        fs::remove_dir_all(&folder).unwrap();
    }
}
