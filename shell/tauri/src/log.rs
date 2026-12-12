// SPDX-License-Identifier: GPL-3.0-or-later
//! One JSON object per line on stderr, which the guardian drains. Identifiers are English; data values stay as they are.
use serde_json::{Value, json};
use std::io::Write;

pub fn event(name: &str, fields: Value) {
    let line = json!({"evt": name, "f": fields}).to_string();
    // A closed stderr must not stop the shell, so a failed write is ignored; eprintln! would panic.
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}
