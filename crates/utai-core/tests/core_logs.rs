// SPDX-License-Identifier: GPL-3.0-or-later
//! `log.sources` and `log.read`: core reads the log files on a thread of its own (docs/dev/core.md, "Logs").
mod support;
use serde_json::json;
use std::fs;
use support::*;
use utai_ipc::{Envelope, Id, envelope};
use utai_protocol::{constants::*, methods::*, types::*};

fn reading(source: &str, from: Option<u64>, before: Option<u64>) -> LogRead {
    LogRead {
        source: source.into(),
        from_offset: from,
        before_offset: before,
        max_bytes: 65536,
    }
}

/// The id of an answer.
fn answered(message: &Envelope) -> Option<&Id> {
    match message {
        Envelope::Response { id, .. } | Envelope::Error { id: Some(id), .. } => Some(id),
        _ => None,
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

/// A log file that the test holds without sharing it. A read of it waits until the hold ends, or for a second
/// (`utai_storage::PATIENCE`), so that the log thread is busy however fast the machine is, and the next message of the
/// session reaches the dispatcher long before.
fn held_file(test: &Fixture) -> (String, fs::File) {
    use std::os::windows::fs::OpenOptionsExt;
    let name = format!("held.{}.0.jsonl", &test.run.as_str()[..8]);
    let path = test.folder.0.join("logs").join(&name);
    fs::write(&path, b"a line\n").unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    (name, held)
}

/// The answer to a read of the held file once the hold has ended: its line, or the error of a held file on a machine so
/// slow that the hold lasted the whole wait.
fn held_answer(answer: &Envelope) {
    match answer {
        Envelope::Error { error, .. } => {
            let held = (error.data.code.as_str(), &error.data.params["os_error"]);
            assert_eq!(held, ("STORAGE_CANNOT_READ", &json!(32)), "{answer:?}");
        }
        answer => {
            let result = envelope::typed_result::<LogReadMethod>(answer, "shell").unwrap();
            assert!(result.lines == ["a line"] && result.eof, "{result:?}");
        }
    }
}

/// A second request of a session whose log request is open is refused at once.
fn refused_at_once(answer: &Envelope) {
    let Envelope::Error { error, .. } = answer else {
        panic!("a second log request was taken: {answer:?}");
    };
    assert_eq!(
        (error.code, error.data.code.as_str()),
        (APPLICATION_ERROR, IPC_TIMEOUT)
    );
    let params = (
        &error.data.params["component"],
        &error.data.params["timeout_ms"],
    );
    assert_eq!(params, (&json!("core"), &json!(0)));
}

/// While a log request of a session is open, a second one gets IPC_TIMEOUT at once. Once the first is answered, the session
/// may ask again.
#[test]
fn a_second_log_request_of_a_session_is_refused_while_the_first_is_open() {
    let test = Fixture::new(false, None);
    let (slow, held) = held_file(&test);
    let mut clients: Vec<_> = (0..4).map(|_| test.client("shell")).collect();
    let asked: Vec<_> = clients
        .iter()
        .map(|client| {
            (
                client.send::<LogReadMethod>(&reading(&slow, None, None)),
                client.send::<LogSourcesMethod>(&Empty {}),
            )
        })
        .collect();
    for (client, (_, again)) in clients.iter_mut().zip(&asked) {
        refused_at_once(&client.answer(again, 10));
    }
    drop(held);
    for (client, (read, _)) in clients.iter_mut().zip(&asked) {
        held_answer(&client.answer(read, 30));
        let listed = client.call::<LogSourcesMethod>(&Empty {}).unwrap();
        assert!(listed.sources.iter().any(|source| source.source == slow));
    }
    // A session that ends with its read open: the refusal of a second request shows that the read is open in core. The
    // answer is dropped, and core goes on.
    let (_, held) = held_file(&test);
    let mut leaving = test.client("shell");
    leaving.send::<LogReadMethod>(&reading(&slow, None, None));
    let again = leaving.send::<LogSourcesMethod>(&Empty {});
    refused_at_once(&leaving.answer(&again, 10));
    drop(leaving);
    drop(held);
    let mut client = test.client("shell");
    assert!(client.call::<LogSourcesMethod>(&Empty {}).is_ok());
    test.shutdown();
}

/// A read of a file that another program holds for longer than a second fails with its OS error, and core logs the wait
/// as `storage.held`, as for the settings (ADR-0014 item 16).
#[test]
fn a_file_held_for_longer_than_the_wait_is_reported_and_logged() {
    let test = Fixture::new(false, None);
    let (name, held) = held_file(&test);
    let mut client = test.client("shell");
    let error = client
        .call::<LogReadMethod>(&reading(&name, None, None))
        .unwrap_err();
    drop(held);
    assert_eq!(error.data.code, "STORAGE_CANNOT_READ");
    assert_eq!(error.data.params["os_error"], 32);
    test.shutdown();
    let path = test.folder.0.join("logs").join(&name);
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

/// One read in each of several sessions, each followed by `task.list`: every `task.list` is answered before the read of its
/// session, because no file is read on the dispatcher, and every read is answered.
#[test]
fn reads_of_several_sessions_do_not_hold_up_the_dispatcher() {
    let test = Fixture::new(false, None);
    let (slow, held) = held_file(&test);
    let mut clients: Vec<_> = (0..8).map(|_| test.client("shell")).collect();
    let asked: Vec<_> = clients
        .iter()
        .map(|client| {
            (
                client.send::<LogReadMethod>(&reading(&slow, None, None)),
                client.send::<TaskListMethod>(&Empty {}),
            )
        })
        .collect();
    for (client, (read, list)) in clients.iter_mut().zip(&asked) {
        let first = client.find(30, |m| {
            answered(m).is_some_and(|id| id == read || id == list)
        });
        assert_eq!(
            answered(&first),
            Some(list),
            "task.list waited for a log read"
        );
    }
    drop(held);
    for (client, (read, _)) in clients.iter_mut().zip(&asked) {
        held_answer(&client.answer(read, 30));
    }
    test.shutdown();
}
