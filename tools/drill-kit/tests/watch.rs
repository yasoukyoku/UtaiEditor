// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
use utai_drill_kit::{
    Status,
    watch::{self, Action, Event, Evidence, Watch},
};
const TASK: &str = "01234567-89ab-cdef-0123-456789abcdef";
static NEXT: AtomicU64 = AtomicU64::new(0);
fn folder() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "watch-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&folder).unwrap();
    folder
}
fn drain(watch: &mut Watch) {
    let until = Instant::now() + Duration::from_secs(2);
    while watch.poll(30).unwrap() {
        assert!(Instant::now() < until, "folder drain deadline");
    }
}
fn good() -> Evidence {
    let temporary = watch::temporary_name("out.wav", TASK).unwrap();
    Evidence {
        ready_before_press: true,
        overflow: false,
        events: vec![
            Event {
                action: Action::Added,
                name: temporary.clone(),
            },
            Event {
                action: Action::RenamedFrom,
                name: temporary,
            },
            Event {
                action: Action::RenamedTo,
                name: "out.wav".into(),
            },
        ],
        at_completed: vec!["out.wav".into()],
        at_end: vec!["out.wav".into()],
    }
}
fn check(evidence: &Evidence, code: &str, status: Status) {
    let result = watch::judge(evidence, "out.wav", TASK).unwrap();
    assert_eq!((result.code, result.status), (code, status), "{result:?}");
}

#[test]
fn overflow_and_watch_readiness_are_missing_evidence() {
    let mut evidence = good();
    evidence.overflow = true;
    check(&evidence, "WATCH_OVERFLOW", Status::CouldNotJudge);
    evidence.overflow = false;
    evidence.ready_before_press = false;
    check(&evidence, "WATCH_NOT_READY", Status::CouldNotJudge);
}
fn native_buffer(events: &[(u32, &str)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (index, (action, name)) in events.iter().enumerate() {
        let name: Vec<_> = name
            .encode_utf16()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let length = (12 + name.len()).next_multiple_of(4);
        let next = if index + 1 == events.len() {
            0
        } else {
            length as u32
        };
        bytes.extend(next.to_le_bytes());
        bytes.extend(action.to_le_bytes());
        bytes.extend((name.len() as u32).to_le_bytes());
        bytes.extend(name);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    bytes
}
#[test]
fn rename_halves_can_be_in_separate_reads() {
    let mut evidence = good();
    let temp = watch::temporary_name("out.wav", TASK).unwrap();
    let first = native_buffer(&[(1, &temp), (4, &temp)]);
    let second = native_buffer(&[(5, "out.wav")]);
    evidence.events = watch::parse_notifications(&first).unwrap();
    assert_eq!(evidence.events.last().unwrap().action, Action::RenamedFrom);
    evidence
        .events
        .extend(watch::parse_notifications(&second).unwrap());
    check(&evidence, "EXPORT_ATOMIC_RENAME", Status::Pass);
    evidence.events.pop();
    check(&evidence, "EXPORT_RENAME_MISSING", Status::Finding);
    for bytes in [&first[..8], &first[..first.len() - 5]] {
        assert!(watch::parse_notifications(bytes).is_err());
    }
}
#[test]
fn only_modification_may_name_the_target_after_rename() {
    for action in [
        Action::Modified,
        Action::Removed,
        Action::Added,
        Action::RenamedFrom,
        Action::RenamedTo,
    ] {
        let mut evidence = good();
        evidence.events.push(Event {
            action,
            name: "out.wav".into(),
        });
        check(
            &evidence,
            if action == Action::Modified {
                "EXPORT_ATOMIC_RENAME"
            } else {
                "EXPORT_TARGET_REWRITTEN"
            },
            if action == Action::Modified {
                Status::Pass
            } else {
                Status::Finding
            },
        );
    }
}
#[test]
fn temporary_order_and_missing_rename_have_isolated_controls() {
    let mut evidence = good();
    evidence.events[0].action = Action::Modified;
    check(&evidence, "EXPORT_TEMP_ORDER", Status::Finding);
    let mut evidence = good();
    evidence.events.pop();
    check(&evidence, "EXPORT_RENAME_MISSING", Status::Finding);
}
#[test]
fn failed_watch_start_retains_the_native_call_and_number() {
    let folder = folder();
    let error = match Watch::start(&folder.join("absent")) {
        Ok(_) => panic!("missing directory accepted"),
        Err(error) => error,
    };
    let result = watch::not_ready(&error);
    assert_eq!(
        (result.code, result.status),
        ("WATCH_NOT_READY", Status::CouldNotJudge)
    );
    assert_eq!(result.numbers["call"], "CreateFileW directory");
    assert!(result.numbers["number"].as_u64().unwrap() > 0);
    fs::remove_dir_all(folder).unwrap();
}
#[test]
fn native_lost_notifications_are_overflow() {
    assert!(watch::notification_overflow(0, None));
    assert!(watch::notification_overflow(128, Some(1022)));
    assert!(!watch::notification_overflow(128, Some(5)));
    assert!(!watch::notification_overflow(0, Some(5)));
    assert!(!watch::notification_overflow(128, None));
}
#[test]
fn real_files_prove_order_and_each_wrong_operation() {
    for mode in [
        "rename",
        "direct",
        "copy-remove",
        "other-temp",
        "rename-other",
        "leftover",
        "nothing",
        "late",
        "rewrite",
    ] {
        let folder = folder();
        let temporary = watch::temporary_name("out.wav", TASK).unwrap();
        if mode == "leftover" {
            fs::write(folder.join("left.txt"), b"left").unwrap();
        }
        let mut watch = Watch::start(&folder).unwrap_or_else(|error| panic!("{error}"));
        let target = folder.join("out.wav");
        let part = folder.join(&temporary);
        match mode {
            "rename" | "leftover" | "late" | "rewrite" => {
                fs::write(&part, b"data").unwrap();
                if mode == "late" {
                    watch.evidence.at_completed = Watch::snapshot(&folder).unwrap();
                    std::thread::sleep(Duration::from_millis(300));
                }
                fs::rename(&part, &target).unwrap();
                if mode == "rewrite" {
                    fs::remove_file(&target).unwrap();
                    fs::write(&target, b"again").unwrap();
                }
            }
            "direct" => fs::write(&target, b"data").unwrap(),
            "copy-remove" => {
                fs::write(&part, b"data").unwrap();
                fs::copy(&part, &target).unwrap();
                fs::remove_file(&part).unwrap();
            }
            "other-temp" => {
                let other = folder.join("wrong.utai-partial");
                fs::write(&other, b"data").unwrap();
                fs::rename(other, &target).unwrap();
            }
            "rename-other" => {
                fs::write(&part, b"data").unwrap();
                let other = folder.join("wrong.wav");
                fs::rename(&part, &other).unwrap();
                fs::rename(&other, &target).unwrap();
            }
            "nothing" => {}
            _ => unreachable!(),
        }
        if mode != "late" {
            watch.evidence.at_completed = Watch::snapshot(&folder).unwrap();
        }
        drain(&mut watch);
        watch.stop().unwrap();
        watch.evidence.at_end = Watch::snapshot(&folder).unwrap();
        let result = watch::judge(&watch.evidence, "out.wav", TASK).unwrap();
        let expected = match mode {
            "rename" => "EXPORT_ATOMIC_RENAME",
            "direct" | "copy-remove" => "EXPORT_TARGET_EARLY",
            "other-temp" | "rename-other" => "EXPORT_OTHER_NAME",
            "leftover" => "EXPORT_FINAL_STATE",
            "nothing" => "EXPORT_TEMP_MISSING",
            "late" => "EXPORT_COMPLETED_STATE",
            "rewrite" => "EXPORT_TARGET_REWRITTEN",
            _ => unreachable!(),
        };
        assert_eq!(
            (result.code, result.status),
            (
                expected,
                if mode == "rename" {
                    Status::Pass
                } else {
                    Status::Finding
                }
            ),
            "{mode}: {result:?}; {:?}",
            watch.evidence
        );
        drop(watch);
        fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn completed_snapshot_precedes_a_delayed_consumer_and_catches_a_late_rename() {
    use utai_harness::{
        Deadline,
        client::{Client, hello},
    };
    use utai_ipc::{Connection, ConnectionOptions, MemoryTransport, RunId, SendWait};
    use utai_protocol::{
        methods::TaskUpdatedMethod,
        types::{Role, TaskUpdated},
    };
    for late in [false, true] {
        let wait = Deadline::after(
            "completed snapshot control",
            "eager folder evidence",
            Duration::from_secs(5),
        );
        let folder = folder();
        let temporary = watch::temporary_name("out.wav", TASK).unwrap();
        let mut watched = Watch::start(&folder).unwrap();
        fs::write(folder.join(&temporary), b"data").unwrap();
        if !late {
            fs::rename(folder.join(&temporary), folder.join("out.wav")).unwrap();
        }
        let (a, b) = MemoryTransport::pair();
        let run = RunId::generate().unwrap();
        let mut server_hello = hello(&wait).unwrap();
        server_hello.role = Role("core".into());
        let server = Connection::server(
            b,
            server_hello,
            [],
            Some("test"),
            run.clone(),
            |_, _| Ok(()),
            ConnectionOptions::default(),
        )
        .unwrap();
        let connection = Connection::client(
            a,
            hello(&wait).unwrap(),
            [],
            Some("core"),
            Some(run),
            ConnectionOptions::default(),
        )
        .unwrap();
        let mut client = Client::from_connection(connection, "core", &wait).unwrap();
        server.wait_ready(Some(wait.until())).unwrap();
        let capture = watch::CompletionCapture::attach(&mut client, &folder, &wait).unwrap();
        let update:TaskUpdated=serde_json::from_value(serde_json::json!({"task":{"taskId":TASK,"kind":"export","state":"completed","progress":{"done":1,"total":1,"unit":"frames"},"startedAt":"2026-01-01T00:00:00.000+00:00"}})).unwrap();
        server
            .sender()
            .send_notification::<TaskUpdatedMethod>(&update, SendWait::Until(wait.until()))
            .unwrap();
        let state = loop {
            match capture.take(TASK, None, &wait) {
                Ok(state) => break state,
                Err(_) => wait.pause().unwrap(),
            }
        };
        std::thread::sleep(Duration::from_millis(300));
        if late {
            fs::rename(folder.join(&temporary), folder.join("out.wav")).unwrap();
        }
        let notice = client.notice::<TaskUpdatedMethod>(&wait).unwrap();
        assert_eq!(state.notice_qpc, notice.qpc);
        assert!(state.sampled_qpc >= state.notice_qpc);
        assert!(state.snapshot_seconds > 0.0);
        client.set_notice_observer(None, &wait).unwrap();
        watched.evidence.at_completed = state.names;
        drain(&mut watched);
        watched.stop().unwrap();
        watched.evidence.at_end = Watch::snapshot(&folder).unwrap();
        check(
            &watched.evidence,
            if late {
                "EXPORT_COMPLETED_STATE"
            } else {
                "EXPORT_ATOMIC_RENAME"
            },
            if late { Status::Finding } else { Status::Pass },
        );
        client.close(&wait).unwrap();
        server.close(Duration::ZERO);
        fs::remove_dir_all(folder).unwrap();
    }
}
