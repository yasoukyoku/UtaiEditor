// SPDX-License-Identifier: GPL-3.0-or-later
//! One unwind boundary for recoverable operations and outer thread entry points.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, OnceLock},
};
static EXIT_LOG: OnceLock<Arc<utai_log::Logger>> = OnceLock::new();
pub(crate) fn install_exit_log(log: Arc<utai_log::Logger>) {
    let _ = EXIT_LOG.set(log);
}
pub fn caught<T>(work: impl FnOnce() -> T) -> Result<T, Panic> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| Panic)
}
#[derive(Debug)]
pub struct Panic;
pub fn outer<T>(work: impl FnOnce() -> T) -> T {
    match caught(work) {
        Ok(v) => v,
        Err(_) => {
            if let Some(log) = EXIT_LOG.get() {
                crate::runtime::write_log(
                    log,
                    utai_log::Level::Info,
                    "audio.exiting",
                    serde_json::json!({"exitCode":101}),
                    None,
                );
            }
            std::process::exit(101)
        }
    }
}
