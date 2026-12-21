// SPDX-License-Identifier: GPL-3.0-or-later
//! The two places where a panic stops to unwind: work whose panic becomes an error, and the entry of a thread, whose
//! panic ends the process. Only the first is a recoverable region, so a panic there asks for no dump
//! (docs/dev/crash-capture.md).
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, OnceLock},
};
pub(crate) const PANIC_EXIT: i32 = 101;
static EXIT_LOG: OnceLock<Arc<utai_log::Logger>> = OnceLock::new();
thread_local! {
    /// This thread is inside `outer`.
    static IN_OUTER: Cell<bool> = const { Cell::new(false) };
}
/// Whether a panic of this thread outside a recoverable region ends audio. The two threads of a connection are not ours
/// and have no `outer`: utai-ipc ends the connection there, or refuses the hello that its check was looking at.
pub(crate) fn ends_audio() -> bool {
    IN_OUTER.get()
}
pub(crate) fn install_exit_log(log: Arc<utai_log::Logger>) {
    let _ = EXIT_LOG.set(log);
}
pub fn caught<T>(work: impl FnOnce() -> T) -> Result<T, Panic> {
    utai_crash::recoverable(work).map_err(|_| Panic)
}
#[derive(Debug)]
pub struct Panic;
pub fn outer<T>(work: impl FnOnce() -> T) -> T {
    IN_OUTER.set(true);
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(v) => {
            IN_OUTER.set(false);
            v
        }
        Err(_) => {
            if let Some(log) = EXIT_LOG.get() {
                crate::runtime::write_log(
                    log,
                    utai_log::Level::Info,
                    "audio.exiting",
                    serde_json::json!({"exitCode":PANIC_EXIT}),
                    None,
                );
            }
            std::process::exit(PANIC_EXIT)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use utai_crash::{AfterPanic, DumpPlan, PanicEvent, report_panics};

    /// Without a dump server every panic that would ask for a dump finds none.
    #[test]
    fn only_work_that_turns_a_panic_into_an_error_is_recoverable() {
        let plans = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&plans);
        // The hook is that of the whole test program, so it looks only at the panics of this test.
        report_panics(
            move |event| {
                if let PanicEvent::Panicked { message, dump, .. } = event
                    && message.starts_with("recoverable?")
                {
                    seen.lock().unwrap().push(dump);
                }
            },
            AfterPanic::PreviousHook,
        );
        assert!(caught(|| panic!("recoverable? yes")).is_err());
        // A panic that left `outer` would end the test program.
        outer(|| {
            let _ = catch_unwind(|| panic!("recoverable? no"));
            assert!(caught(|| panic!("recoverable? yes, inside")).is_err());
        });
        assert_eq!(
            *plans.lock().unwrap(),
            [
                DumpPlan::Recoverable,
                DumpPlan::NoChannel,
                DumpPlan::Recoverable
            ]
        );
    }
}
