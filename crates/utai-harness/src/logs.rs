// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Deadline, Result};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use utai_ipc::RunId;
/// A captured line of a stdio file without the time at which the guardian read it, for the drill kit too.
pub use utai_log::without_time;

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

/// The bytes of a file that a listing of [`numbered`] gave, or `None` if it is gone: a chain deletes the files that it no
/// longer keeps, also between the listing and the read (OS error 2). On a file system without POSIX deletion, such as
/// FAT32 or exFAT, a file whose deletion is pending gives OS error 5 until its last handle is closed; that error fails the
/// read, which is the safe side. `call` names the read in the error.
pub fn read_listed(path: &Path, call: &str, wait: &Deadline) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(wait.os(call, error)),
    }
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
    let mut files = Vec::new();
    for path in numbered(folder, &prefix, ".jsonl", wait)? {
        let file = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| wait.fail("invalid log filename"))?;
        let Some(bytes) = read_listed(&path, "read log", wait)? else {
            continue;
        };
        files.push((file.to_owned(), bytes));
    }
    let mut lines = Vec::new();
    for (index, (file, bytes)) in files.iter().enumerate() {
        // A start that was ended before its first whole line says nothing about the one before it.
        let mut later = files[index + 1..].iter().map(|(_, bytes)| bytes.as_slice());
        let next = later.find(|bytes| first_line(bytes).is_some());
        let mode = completion_of(bytes, next, completion);
        lines.extend(parse_lines(bytes, file, mode, wait)?);
    }
    Ok(lines)
}

/// Whether a file may end in half a line. `next` is the next file with a whole line, and `last` says it if there is none.
fn completion_of(bytes: &[u8], next: Option<&[u8]>, last: Completion) -> Completion {
    // Without a whole line later it is not known yet whose the files after this one are.
    let Some(first) = next.and_then(first_line) else {
        return last;
    };
    let pid = |line: &[u8]| {
        let line: Value = serde_json::from_slice(line).ok()?;
        line.get("pid")?.as_u64()
    };
    match pid(first) {
        // A second start of the instance: something may have ended the first one in the middle of a line.
        Some(other) if first_line(bytes).and_then(pid) != Some(other) => {
            Completion::EndedExternally
        }
        // A rotated file is final even while the next file is live.
        _ => Completion::Finished,
    }
}

fn first_line(bytes: &[u8]) -> Option<&[u8]> {
    let end = bytes.iter().position(|byte| *byte == b'\n')?;
    Some(&bytes[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn deadline() -> Deadline {
        Deadline::after("read", "logs", Duration::from_secs(1))
    }
    /// A file that a chain deleted between the listing and the read is left out; any other failure is an error.
    #[test]
    fn a_listed_file_that_is_gone_is_left_out() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder = std::env::temp_dir().join(format!("listed-{}-{nanos}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let file = folder.join("core.01234567.0.jsonl");
        fs::write(&file, b"{}\n").unwrap();
        let read = || read_listed(&file, "read log", &deadline());
        assert_eq!(read().unwrap(), Some(b"{}\n".to_vec()));
        fs::remove_file(&file).unwrap();
        assert_eq!(read().unwrap(), None);
        // A folder with the name cannot be read as a file: OS error 5.
        fs::create_dir(&file).unwrap();
        assert!(read().unwrap_err().detail.contains("read log: Win32 5"));
        fs::remove_dir_all(&folder).unwrap();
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
    /// The number of lines, or the error, of an instance whose files have these texts.
    fn read_files(texts: &[&str], completion: Completion) -> std::result::Result<usize, String> {
        let run = RunId::generate().unwrap();
        let folder = std::env::temp_dir().join(format!("harness-logs-{run}"));
        fs::create_dir(&folder).unwrap();
        for (index, text) in (0..).zip(texts) {
            fs::write(folder.join(log_name("core", &run, index)), text).unwrap();
        }
        let lines = read(&folder, "core", &run, completion, &deadline());
        fs::remove_dir_all(folder).unwrap();
        lines.map(|lines| lines.len()).map_err(|error| error.detail)
    }
    #[test]
    fn a_half_line_before_another_file_is_ignored_only_if_another_process_follows() {
        use Completion::{EndedExternally, Finished, Live};
        let (one, two) = ("{\"pid\":1}\n", "{\"pid\":2}\n");
        let half = "{\"pid\":1}\n{\"pid\"";
        for (texts, completion, lines) in [
            (&[half, two][..], Finished, 2),
            (&[half, two], Live, 2),
            // It was ended in its first line, and only a whole one would show its pid.
            (&["{\"pid\"", two], Finished, 1),
            // The second start has written nothing yet.
            (&[half, ""], Live, 1),
            (&[half, "{\"pi"], EndedExternally, 1),
            (&[one, one, two, two], Finished, 4),
            // The second start was ended before it wrote a line, and a third one followed.
            (&[half, "", two], Finished, 2),
            (&[half, "{\"pi", two], Finished, 2),
        ] {
            assert_eq!(read_files(texts, completion), Ok(lines), "{texts:?}");
        }
        for (texts, completion, number) in [
            (&[half, one][..], Live, 0),
            (&[half, one, two], EndedExternally, 0),
            (&[one, half, one], Live, 1),
            (&[half, ""], Finished, 0),
            (&[half, "", one], Finished, 0),
            (&[half, "{}\n"], Live, 0),
            // The second start is the last one, and it is known to have finished.
            (&[half, "{\"pid\":2}\n{"], Finished, 1),
        ] {
            let error = read_files(texts, completion).unwrap_err();
            let expected = format!(".{number}.jsonl:2: incomplete last line");
            assert!(error.contains(&expected), "{texts:?}: {error}");
        }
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
