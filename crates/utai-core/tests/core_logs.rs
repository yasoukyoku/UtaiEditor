// SPDX-License-Identifier: GPL-3.0-or-later
//! `log.sources` and `log.read` with real files (docs/dev/core.md, "Logs"). What core does while a request is open is in
//! `src/runtime/tests/log_requests.rs`.
mod support;
use serde_json::json;
use std::{fs, os::windows::fs::OpenOptionsExt};
use support::*;
use utai_protocol::{constants::*, methods::*, types::*};

fn reading(source: &str, from: Option<u64>, before: Option<u64>) -> LogRead {
    LogRead {
        source: source.into(),
        from_offset: from,
        before_offset: before,
        max_bytes: 65536,
    }
}

#[test]
fn a_window_lists_and_reads_the_logs_of_its_run() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let run8 = &test.run.as_str()[..8];
    let own = format!("core-test.{run8}.0.jsonl");
    let listed = client.call::<LogSourcesMethod>(&Empty {}).unwrap();
    let folder = test.folder.0.join("logs").display().to_string();
    assert_eq!(listed.folder, folder);
    assert_eq!((listed.run.as_str(), listed.omitted), (run8, 0));
    let chain = listed
        .sources
        .iter()
        .find(|source| source.source == own)
        .expect("the log of core");
    assert_eq!(
        (chain.instance.as_str(), chain.kind.clone(), chain.files),
        ("core-test", LogKind::Events, 1)
    );
    // Forwards from the start, and backwards from the end.
    let first = client
        .call::<LogReadMethod>(&reading(&own, Some(0), None))
        .unwrap();
    let line: serde_json::Value = serde_json::from_str(&first.lines[0]).unwrap();
    assert_eq!(line["evt"], "core.started");
    let last = client
        .call::<LogReadMethod>(&reading(&own, None, None))
        .unwrap();
    assert!(!last.lines.is_empty() && last.eof && last.next.is_none());
    // A name that is no log file, and two offsets, are refused before any file is touched.
    for request in [
        reading("..\\settings.json", None, None),
        reading(&format!("..\\logs\\{own}"), None, None),
        reading(&own, Some(0), Some(0)),
    ] {
        let error = client.call::<LogReadMethod>(&request).unwrap_err();
        assert_eq!(
            (error.code, error.data.code.as_str()),
            (INVALID_PARAMS, IPC_FRAME_MALFORMED)
        );
        assert_eq!(error.data.params["component"], "shell");
    }
    // A file that is not there.
    let missing = format!("core-test.{run8}.9.jsonl");
    let error = client
        .call::<LogReadMethod>(&reading(&missing, None, None))
        .unwrap_err();
    assert_eq!(
        (error.code, error.data.code.as_str()),
        (APPLICATION_ERROR, "STORAGE_CANNOT_READ")
    );
    assert_eq!(error.data.params["os_error"], 2);
    let path = error.data.params["path"].as_str().unwrap();
    assert_eq!(
        path,
        test.folder.0.join("logs").join(&missing).to_str().unwrap()
    );
    test.shutdown();
}

/// A read of a file that another program holds for longer than a second fails with its OS error, and core logs the wait
/// as `storage.held`, as for the settings (ADR-0014 item 16).
#[test]
fn a_file_held_for_longer_than_the_wait_is_reported_and_logged() {
    let test = Fixture::new(false, None);
    let name = format!("held.{}.0.jsonl", &test.run.as_str()[..8]);
    let path = test.folder.0.join("logs").join(&name);
    fs::write(&path, b"a line\n").unwrap();
    let mut held = fs::OpenOptions::new();
    let held = held.read(true).share_mode(0).open(&path).unwrap();
    let mut client = test.client("shell");
    let error = client
        .call::<LogReadMethod>(&reading(&name, None, None))
        .unwrap_err();
    drop(held);
    assert_eq!(error.data.code, "STORAGE_CANNOT_READ");
    assert_eq!(error.data.params["os_error"], 32);
    test.shutdown();
    let held: Vec<_> = log_lines(&test.run, &test.folder.0)
        .into_iter()
        .filter(|line| line["evt"] == "storage.held")
        .collect();
    let [line] = &held[..] else {
        panic!("not one storage.held: {held:?}");
    };
    assert_eq!(line["f"]["path"], path.to_str().unwrap());
    assert_eq!(
        (&line["f"]["os_error"], &line["f"]["ok"]),
        (&json!(32), &json!(false))
    );
    assert!(line["f"]["tries"].as_u64() > Some(1), "{line}");
}
