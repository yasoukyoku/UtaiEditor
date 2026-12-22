// SPDX-License-Identifier: GPL-3.0-or-later
//! Candidate ADR-0013 item 17 check: program-owned text, excluding data values.
use crate::{
    Deadline, Result,
    finding::Finding,
    logs::{self, Line},
};
use serde_json::Value;
use std::{fs, path::Path};
use utai_ipc::RunId;

/// Exactly the ranges in tools/ci/_policy.py, including their unassigned code points.
pub const HAN_KANA: [(u32, u32); 8] = [
    (0x2e80, 0x2fdf),
    (0x3040, 0x30ff),
    (0x31f0, 0x31ff),
    (0x3400, 0x4dbf),
    (0x4e00, 0x9fff),
    (0xf900, 0xfaff),
    (0xff66, 0xff9f),
    (0x20000, 0x3134f),
];
pub fn han_kana(ch: char) -> bool {
    HAN_KANA
        .iter()
        .any(|(first, last)| (*first..=*last).contains(&(ch as u32)))
}

pub struct ProcessLog {
    pub name: String,
    pub start_event: String,
    pub files: Vec<String>,
    pub lines: Vec<Line>,
}
#[derive(Clone, Copy, Debug)]
pub enum StreamPolicy {
    Empty,
    Shell,
}
pub struct StreamFile {
    pub file: String,
    pub bytes: Vec<u8>,
}
pub struct Streams {
    pub name: String,
    pub policy: StreamPolicy,
    pub files: Vec<StreamFile>,
}

fn text_findings(text: &str, file: &str, line: usize, key: &str, findings: &mut Vec<Finding>) {
    for ch in text.chars().filter(|ch| han_kana(*ch)) {
        let mut finding = Finding::new(
            "LOG_LANGUAGE",
            "program-owned text contains a Han or kana code point",
        )
        .location(file, line, key);
        finding.code_point = Some(format!("U+{:04X}", ch as u32));
        findings.push(finding);
    }
}
/// The levels that a line may have (docs/dev/logs.md).
const LEVELS: [&str; 4] = ["error", "warn", "info", "debug"];

/// What breaks the form of a line: a level that is none of [`LEVELS`], an event that is not `area.pastEvent`, and a line
/// over `LOG_LINE_MAX_BYTES`. The length is that of the line as serde_json writes it again, which is the length that the
/// Rust programs wrote.
fn form_findings(
    value: &Value,
) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    let level = value["lvl"]
        .as_str()
        .is_some_and(|lvl| LEVELS.contains(&lvl));
    let event = value["evt"].as_str().is_some_and(|evt| {
        let mut parts = evt.split('.');
        let two = (parts.next(), parts.next(), parts.next());
        matches!(two, (Some(area), Some(name), None) if !area.is_empty() && !name.is_empty())
    });
    let bytes = serde_json::to_string(value).map_or(0, |text| text.len());
    let short = bytes as u64 <= utai_log::LOG_LINE_MAX_BYTES;
    [
        (
            level,
            "LOG_LEVEL",
            "the level is not one of error, warn, info and debug",
            "lvl",
        ),
        (
            event,
            "LOG_EVENT_NAME",
            "the event name does not have two parts",
            "evt",
        ),
        (
            short,
            "LOG_LINE_TOO_LONG",
            "the line is over the limit of a log line",
            "line",
        ),
    ]
    .into_iter()
    .filter(|(good, ..)| !good)
    .map(|(_, code, detail, key)| (code, detail, key))
}

pub fn check(processes: &[ProcessLog], streams: &[Streams]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for process in processes {
        if process.files.is_empty() {
            findings.push(
                Finding::new("LOG_MISSING", format!("{} log is missing", process.name)).location(
                    &process.name,
                    1,
                    "evt",
                ),
            );
        } else if process.lines.is_empty() {
            findings.push(
                Finding::new("LOG_EMPTY", format!("{} log is empty", process.name)).location(
                    &process.files[0],
                    1,
                    "evt",
                ),
            );
        } else if process.lines[0].value["evt"] != process.start_event {
            findings.push(
                Finding::new(
                    "LOG_FIRST_EVENT",
                    format!("expected {} as first event", process.start_event),
                )
                .location(&process.lines[0].file, process.lines[0].number, "evt"),
            );
        }
        for line in &process.lines {
            for key in ["evt", "msg", "code", "role"] {
                if let Some(text) = line.value[key].as_str() {
                    text_findings(text, &line.file, line.number, key, &mut findings);
                }
            }
            if let Some(fields) = line.value["f"].as_object() {
                for key in fields.keys() {
                    text_findings(key, &line.file, line.number, "f.<field>", &mut findings);
                }
            }
            findings.extend(form_findings(&line.value).map(|(code, detail, key)| {
                Finding::new(code, detail).location(&line.file, line.number, key)
            }));
        }
    }
    for group in streams {
        if group.files.is_empty() {
            findings.push(
                Finding::new(
                    "LOG_STREAM_MISSING",
                    format!("{} captured stream is missing", group.name),
                )
                .location(&group.name, 1, "stdio"),
            );
        }
        for file in &group.files {
            for (index, bytes) in file.bytes.split_inclusive(|b| *b == b'\n').enumerate() {
                let text = String::from_utf8_lossy(bytes);
                // The guardian writes the time at which it read the line in front of it.
                let text = utai_log::without_time(&text);
                let refused = match group.policy {
                    StreamPolicy::Empty => !bytes.is_empty(),
                    StreamPolicy::Shell => {
                        let rest = text
                            .strip_prefix("out ")
                            .or_else(|| text.strip_prefix("err "));
                        rest.is_some_and(|rest| {
                            let rest = rest.trim();
                            serde_json::from_str::<Value>(rest)
                                .ok()
                                .is_some_and(|v| v.is_object() && v.get("evt").is_some())
                                || (rest.starts_with('{') && rest.ends_with(" [cut]"))
                        })
                    }
                };
                if refused {
                    let mut finding = Finding::new(
                        "LOG_STREAM_TEXT",
                        "captured stream contains a refused program log line",
                    )
                    .location(&file.file, index + 1, "stdio");
                    finding.code_point =
                        text.chars().next().map(|ch| format!("U+{:04X}", ch as u32));
                    findings.push(finding);
                }
            }
        }
    }
    findings
}

pub fn process_log(
    root: &Path,
    name: &str,
    start_event: &str,
    run: &RunId,
    lines: Vec<Line>,
    wait: &Deadline,
) -> Result<ProcessLog> {
    let paths = logs::numbered(
        &root.join("logs"),
        &format!("{name}.{}.", logs::run8(run)),
        ".jsonl",
        wait,
    )?;
    let files = paths
        .iter()
        .map(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    Ok(ProcessLog {
        name: name.into(),
        start_event: start_event.into(),
        files,
        lines,
    })
}
pub fn child_stream(
    root: &Path,
    instance: &str,
    run: &RunId,
    policy: StreamPolicy,
    wait: &Deadline,
) -> Result<Streams> {
    let paths = logs::numbered(
        &root.join("logs"),
        &format!("{instance}.{}.stdio.", logs::run8(run)),
        ".log",
        wait,
    )?;
    let mut files = Vec::new();
    for path in paths {
        let Some(bytes) = logs::read_listed(&path, "read captured child stream", wait)? else {
            continue;
        };
        let file = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        files.push(StreamFile { file, bytes });
    }
    Ok(Streams {
        name: instance.into(),
        policy,
        files,
    })
}
pub fn guardian_stream(root: &Path, stream: &str, run: &RunId, wait: &Deadline) -> Result<Streams> {
    let file = format!("guardian.{}.{stream}.log", logs::run8(run));
    let files = match fs::read(root.join(&file)) {
        Ok(bytes) => vec![StreamFile {
            file: file.clone(),
            bytes,
        }],
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => return Err(wait.os("read captured guardian stream", e)),
    };
    Ok(Streams {
        name: file,
        policy: StreamPolicy::Empty,
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn good() -> ProcessLog {
        ProcessLog {
            name: "core".into(),
            start_event: "core.started".into(),
            files: vec!["core.0.jsonl".into()],
            lines: vec![Line {
                file: "core.0.jsonl".into(),
                number: 1,
                value: json!({"lvl":"info","evt":"core.started","role":"core","msg":"Core started.","code":"OK","f":{}}),
            }],
        }
    }
    #[test]
    fn one_kana_in_each_owned_key_has_exactly_one_private_finding() {
        for key in ["msg", "evt", "code", "role", "f"] {
            let mut process = good();
            // Keep the start event intact so this changes only the language check.
            let mut line = process.lines[0].clone();
            line.number = 2;
            if key == "f" {
                line.value["f"] = json!({"bad\u{3042}":1});
            } else {
                // Two parts, so that an event has only the finding of its language.
                line.value[key] = Value::String("bad.\u{3042}".into());
            }
            process.lines.push(line);
            let findings = check(&[process], &[]);
            assert_eq!(findings.len(), 1, "{key}: {findings:?}");
            assert_eq!(findings[0].code, "LOG_LANGUAGE");
            assert_eq!(findings[0].code_point.as_deref(), Some("U+3042"));
            assert_eq!(findings[0].line, Some(2));
            assert!(!findings[0].json().to_string().contains("bad"));
        }
    }
    #[test]
    fn a_line_with_a_wrong_level_event_or_length_has_one_finding() {
        // A line of exactly the limit, and one of a byte more.
        let limit = utai_log::LOG_LINE_MAX_BYTES as usize;
        let padded = |more: usize| {
            let mut process = good();
            let value = &mut process.lines[0].value;
            value["f"]["pad"] = "".into();
            let bytes = serde_json::to_string(value).unwrap().len();
            value["f"]["pad"] = "x".repeat(limit - bytes + more).into();
            process
        };
        assert!(check(&[padded(0)], &[]).is_empty());
        let findings = check(&[padded(1)], &[]);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].code, "LOG_LINE_TOO_LONG");
        assert_eq!(findings[0].key.as_deref(), Some("line"));
        for (code, key, change) in [
            ("LOG_LEVEL", "lvl", json!({"lvl": "trace"})),
            ("LOG_LEVEL", "lvl", json!({"lvl": null})),
            (
                "LOG_EVENT_NAME",
                "evt",
                json!({"evt": "core.started.again"}),
            ),
            ("LOG_EVENT_NAME", "evt", json!({"evt": "started"})),
            ("LOG_EVENT_NAME", "evt", json!({"evt": ".started"})),
        ] {
            let mut process = good();
            // Keep the start event intact so this changes only the form of a second line.
            let mut line = process.lines[0].clone();
            line.number = 2;
            for (name, value) in change.as_object().unwrap() {
                line.value[name] = value.clone();
            }
            process.lines.push(line);
            let findings = check(&[process], &[]);
            assert_eq!(findings.len(), 1, "{change}: {findings:?}");
            assert_eq!(findings[0].code, code);
            assert_eq!(findings[0].key.as_deref(), Some(key));
            assert_eq!(findings[0].line, Some(2));
        }
    }
    #[test]
    fn field_values_and_nested_keys_are_data() {
        let mut process = good();
        process.lines[0].value["f"] =
            json!({"friendlyName":"\u{4e2d}\u{6587}","nested":{"\u{3042}":"\u{4e00}"}});
        assert!(check(&[process], &[]).is_empty());
    }
    #[test]
    fn missing_empty_and_wrong_first_event_each_have_one_finding() {
        for code in ["LOG_MISSING", "LOG_EMPTY", "LOG_FIRST_EVENT"] {
            let mut process = good();
            match code {
                "LOG_MISSING" => {
                    process.files.clear();
                    process.lines.clear();
                }
                "LOG_EMPTY" => process.lines.clear(),
                _ => process.lines[0].value["evt"] = "other.event".into(),
            }
            let findings = check(&[process], &[]);
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].code, code);
        }
    }
    #[test]
    fn first_last_and_adjacent_code_points_of_every_range_are_exact() {
        for (first, last) in HAN_KANA {
            assert!(han_kana(char::from_u32(first).unwrap()));
            assert!(han_kana(char::from_u32(last).unwrap()));
            assert!(!han_kana(char::from_u32(first - 1).unwrap()));
            assert!(!han_kana(char::from_u32(last + 1).unwrap()));
        }
    }
    #[test]
    fn refused_stream_lines_are_found_and_plain_browser_text_passes() {
        // The policy, the stream, and the code point of the first character of the line without its time, if refused.
        for (policy, bytes, expected) in [
            (
                StreamPolicy::Empty,
                b"A guardian log write failed.\n".as_slice(),
                Some("U+0041"),
            ),
            (StreamPolicy::Empty, b"out core text\n", Some("U+006F")),
            (
                StreamPolicy::Shell,
                b"out {\"evt\":\"shell.started\"}\n",
                Some("U+006F"),
            ),
            (
                StreamPolicy::Shell,
                b"err {\"evt\":\"shell.started [cut]\n",
                Some("U+0065"),
            ),
            (StreamPolicy::Shell, b"out Browser engine text\n", None),
            // With the time at which the guardian read the line.
            (
                StreamPolicy::Shell,
                b"2026-12-21T13:20:09.128+09:00 out {\"evt\":\"shell.started\"}\n",
                Some("U+006F"),
            ),
            (
                StreamPolicy::Shell,
                b"2026-12-21T13:20:09.128-03:30 err Browser engine text\n",
                None,
            ),
            (
                StreamPolicy::Empty,
                b"2026-12-21T13:20:09.128+09:00 err \xe3\x81\x82\n",
                Some("U+0065"),
            ),
            (StreamPolicy::Empty, b"", None),
        ] {
            let streams = [Streams {
                name: "stream".into(),
                policy,
                files: vec![StreamFile {
                    file: "stream.log".into(),
                    bytes: bytes.into(),
                }],
            }];
            let findings = check(&[good()], &streams);
            assert_eq!(
                findings.len(),
                usize::from(expected.is_some()),
                "{findings:?}"
            );
            if let Some(code_point) = expected {
                assert_eq!(findings[0].code, "LOG_STREAM_TEXT");
                assert_eq!(findings[0].code_point.as_deref(), Some(code_point));
            }
        }
        let missing = [Streams {
            name: "stream".into(),
            policy: StreamPolicy::Empty,
            files: vec![],
        }];
        let findings = check(&[good()], &missing);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "LOG_STREAM_MISSING");
    }
}
