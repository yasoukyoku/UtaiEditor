// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Deadline, Result};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use utai_ipc::RunId;

#[derive(Clone, Debug)]
pub struct Line {
    pub file: String,
    pub number: usize,
    pub value: Value,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    Live,
    Finished,
    EndedExternally,
}

pub fn run8(run: &RunId) -> &str {
    &run.as_str()[..8]
}
pub fn log_name(name: &str, run: &RunId, number: u64) -> String {
    format!("{name}.{}.{number}.jsonl", run8(run))
}

/// Match the whole filename and sort the index numerically, never lexically.
pub fn numbered(
    folder: &Path,
    prefix: &str,
    extension: &str,
    wait: &Deadline,
) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(wait.os("read_dir logs", error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| wait.os("read_dir entry", e))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(index) = name
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(extension))
            && !index.is_empty()
            && index.bytes().all(|b| b.is_ascii_digit())
        {
            let index = index
                .parse::<u64>()
                .map_err(|_| wait.fail("log rotation index exceeds u64"))?;
            paths.push((index, entry.path()));
        }
    }
    paths.sort_by_key(|(index, _)| *index);
    Ok(paths.into_iter().map(|(_, path)| path).collect())
}

pub fn parse_lines(
    bytes: &[u8],
    file: &str,
    completion: Completion,
    wait: &Deadline,
) -> Result<Vec<Line>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let number = lines.len() + 1;
        let value: Value = serde_json::from_slice(&bytes[start..index]).map_err(|_| {
            wait.fail(format!(
                "{file}:{number}: complete line is not a JSON object"
            ))
        })?;
        if !value.is_object() {
            return Err(wait.fail(format!(
                "{file}:{number}: complete line is not a JSON object"
            )));
        }
        lines.push(Line {
            file: file.into(),
            number,
            value,
        });
        start = index + 1;
    }
    if start != bytes.len() && completion == Completion::Finished {
        return Err(wait.fail(format!("{file}:{}: incomplete last line", lines.len() + 1)));
    }
    Ok(lines)
}

pub fn read(
    folder: &Path,
    name: &str,
    run: &RunId,
    completion: Completion,
    wait: &Deadline,
) -> Result<Vec<Line>> {
    let prefix = format!("{name}.{}.", run8(run));
    let paths = numbered(folder, &prefix, ".jsonl", wait)?;
    let last = paths.len().saturating_sub(1);
    let mut lines = Vec::new();
    for (index, path) in paths.into_iter().enumerate() {
        let file = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| wait.fail("invalid log filename"))?;
        let bytes = fs::read(&path).map_err(|e| wait.os("read log", e))?;
        // A rotated file is final even while the next file is live.
        let mode = if index == last {
            completion
        } else {
            Completion::Finished
        };
        lines.extend(parse_lines(&bytes, file, mode, wait)?);
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn deadline() -> Deadline {
        Deadline::after("read", "logs", Duration::from_secs(1))
    }
    #[test]
    fn names_include_only_short_run_and_index() {
        let run = RunId::parse("0123456789abcdef0123456789abcdef").unwrap();
        assert_eq!(log_name("core", &run, 10), "core.01234567.10.jsonl");
    }
    #[test]
    fn half_line_is_ignored_only_while_live_or_ended_externally() {
        let bytes = b"{}\n{\"evt\":";
        for mode in [Completion::Live, Completion::EndedExternally] {
            assert_eq!(
                parse_lines(bytes, "core.0.jsonl", mode, &deadline())
                    .unwrap()
                    .len(),
                1
            );
        }
        let error =
            parse_lines(bytes, "core.0.jsonl", Completion::Finished, &deadline()).unwrap_err();
        assert!(
            error
                .detail
                .contains("core.0.jsonl:2: incomplete last line")
        );
    }
    #[test]
    fn complete_nonobject_or_malformed_line_is_an_error_even_while_live() {
        for bytes in [b"[]\n".as_slice(), b"not-json\n", b"\n", b"null\n"] {
            let error =
                parse_lines(bytes, "core.0.jsonl", Completion::Live, &deadline()).unwrap_err();
            assert!(error.detail.contains("core.0.jsonl:1:"));
        }
    }
}
