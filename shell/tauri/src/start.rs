// SPDX-License-Identifier: GPL-3.0-or-later
//! How far the start has come, so that the log says where the time of a slow start went and which step of a failed one was
//! open. The start is over when the main window is on the screen.
use crate::log;
use serde_json::{Value, json};
use std::sync::{Mutex, MutexGuard};

/// The step that is open, or `None` when the start is over.
static OPEN: Mutex<Option<&str>> = Mutex::new(Some("preparation"));

fn open() -> MutexGuard<'static, Option<&'static str>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn open_step() -> Option<&'static str> {
    *open()
}

/// The start is at this step now, unless it is over.
pub fn enter(step: &'static str) {
    if let Some(open) = open().as_mut() {
        *open = step;
    }
}

/// Logs an event that is the end of a step while the start goes on, and then has the time since the first line of the log
/// too. `next` is the step after it; without one the start is over.
pub fn log(event: &str, fields: Value, next: Option<&'static str>) {
    let fields = stamped(&mut open(), fields, log::since_first_line_ms(), next);
    log::event(event, fields);
}
fn stamped(
    open: &mut Option<&'static str>,
    mut fields: Value,
    since_first_line_ms: u64,
    next: Option<&'static str>,
) -> Value {
    if open.is_some() {
        fields["sinceFirstLineMs"] = json!(since_first_line_ms);
        *open = next;
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_steps_of_the_start_have_a_time() {
        let mut open = Some("window");
        let fields = stamped(&mut open, json!({"window": "main"}), 1200, Some("page"));
        assert_eq!(fields, json!({"window": "main", "sinceFirstLineMs": 1200}));
        assert_eq!(open, Some("page"));
        let fields = stamped(&mut open, json!({}), 1300, None);
        assert_eq!(fields, json!({"sinceFirstLineMs": 1300}));
        // The main window is on the screen. A window that opens later is no step of the start.
        let fields = stamped(&mut open, json!({"window": "w2"}), 9000, Some("page"));
        assert_eq!(fields, json!({"window": "w2"}));
        assert_eq!(open, None);
    }
}
