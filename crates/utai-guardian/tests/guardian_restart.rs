// SPDX-License-Identifier: GPL-3.0-or-later
//! Children whose plan entries say `restart: onFailure`: they are started again after a failure (ADR-0013 item 28), and one
//! that hangs is ended after its dump (item 27).
mod support;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, File},
    time::Duration,
};
use support::*;
use utai_crash_format::read_dump;

/// The fields of the events of this kind about this child.
fn about(lines: &[Value], event: &str, instance: &str) -> Vec<Value> {
    lines
        .iter()
        .filter(|line| line["evt"] == event && line["f"]["instance"] == instance)
        .map(|line| line["f"].clone())
        .collect()
}

fn on_failure(mut entry: Value) -> Value {
    entry["restart"] = "onFailure".into();
    entry
}

#[test]
fn failures_and_failed_starts_are_started_again_until_the_budget_is_spent() {
    let test = Test::new(120);
    // Only a child that connects may be started again, also when it ends before it has connected.
    let mut missing = on_failure(entry("missing", &[], true));
    missing["exe"] = "absent-program.exe".into();
    let later = ["failFirst", "2", "1", "connect", "--done-after-ms", "500"];
    let children = vec![
        on_failure(entry("fails", &["exitCode", "1"], true)),
        missing,
        entry("once", &["exitCode", "1"], false),
        on_failure(entry("later", &later, true)),
    ];
    let app = App::start(&test, children, false);
    assert!(app.process.wait(&test, Duration::from_secs(60)).success());
    let lines = app.logs();
    let count = |event, instance| about(&lines, event, instance).len();
    let events = [
        "proc.started",
        "proc.startFailed",
        "proc.restarting",
        "proc.notRestarted",
    ];
    let counts = |instance| events.map(|event| count(event, instance));
    assert_eq!(counts("fails"), [4, 0, 3, 1]);
    assert_eq!(counts("missing"), [0, 4, 3, 1]);
    assert_eq!(counts("once"), [1, 0, 0, 0]);
    assert_eq!(counts("later"), [3, 0, 2, 1]);
    for instance in ["fails", "missing"] {
        let fields = ["role", "attempt", "budgetRemaining", "backoffMs"];
        let restarts = about(&lines, "proc.restarting", instance);
        let restarts: Vec<_> = restarts
            .iter()
            .map(|f| json!(fields.map(|field| &f[field])))
            .collect();
        let expected = [[1, 2, 0], [2, 1, 1000], [3, 0, 5000]]
            .map(|[attempt, left, wait]| json!(["test", attempt, left, wait]));
        assert_eq!(restarts, expected, "{instance}");
        let spent = lines
            .iter()
            .find(|line| line["evt"] == "proc.notRestarted" && line["f"]["instance"] == instance)
            .unwrap();
        assert_eq!(spent["lvl"], "error");
        assert_eq!(spent["code"], "PROC_RESTART_BUDGET_SPENT");
        assert_eq!(spent["f"]["reason"], "spent");
        let params = json!({"component": "test", "restarts": 3, "minutes": 5});
        assert_eq!(spent["f"]["error"]["params"], params);
    }
    // Two failures, then a process that becomes ready: each start is a process of its own, with its own output.
    let started = about(&lines, "proc.started", "later");
    let ready = about(&lines, "proc.ready", "later");
    let identity = |f: &Value| json!([f["pid"], f["processStartTime"]]);
    let ready: Vec<_> = ready.iter().map(identity).collect();
    assert_eq!(ready, [identity(&started[2])]);
    let identities: HashSet<_> = started.iter().map(|f| identity(f).to_string()).collect();
    assert_eq!(identities.len(), 3);
    let ended = about(&lines, "proc.ended", "later");
    let classes: Vec<_> = ended.iter().map(|f| f["endClass"].clone()).collect();
    assert_eq!(classes, ["errorExit", "errorExit", "cleanExit"]);
    let files: HashSet<_> = ended
        .iter()
        .map(|f| f["stdioLogPath"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(files.len(), 3);
    let stays = about(&lines, "proc.notRestarted", "later").remove(0);
    assert_eq!(stays["reason"], "clean");
    app.cleanup();
}

#[test]
fn a_child_that_hangs_under_on_failure_is_dumped_ended_and_started_again() {
    let test = Test::new(120);
    let modes = [("lock", "holdLock"), ("loop", "busyLoop")];
    let children = modes.map(|(instance, mode)| {
        let mut entry = on_failure(entry(instance, &[mode], true));
        entry["heartbeatTimeoutMs"] = 3000.into();
        entry
    });
    let app = App::start(&test, children.into(), false);
    let folder = app.root.join("logs").join("crash");
    for (instance, mode) in modes {
        let lines = app.until_within(&test, Duration::from_secs(60), |lines| {
            about(lines, "proc.started", instance).len() >= 2
        });
        let first = about(&lines, "proc.started", instance).remove(0);
        let hang = about(&lines, "proc.hang", instance).remove(0);
        assert_eq!(hang["action"], "end");
        assert_eq!(hang["pid"], first["pid"]);
        let ended = about(&lines, "proc.ended", instance).remove(0);
        assert_eq!(ended["pid"], first["pid"]);
        assert_eq!(
            (&ended["endClass"], &ended["exitCode"]),
            (&json!("hang"), &json!("0x20550010"))
        );
        // The dump, then the end, then the new start.
        let at = |event| {
            let line = |line: &&Value| line["evt"] == event && line["f"]["instance"] == instance;
            lines.iter().position(|seen| line(&seen)).unwrap()
        };
        assert!(at("crash.dumpWritten") < at("proc.ended"), "{instance}");
        assert!(at("proc.ended") < at("proc.restarting"), "{instance}");
        let restarting = about(&lines, "proc.restarting", instance).remove(0);
        assert_eq!(restarting["attempt"], 1);
        let written = about(&lines, "crash.dumpWritten", instance).remove(0);
        let file = written["file"].as_str().unwrap();
        let facts = read_dump(&mut File::open(folder.join(file)).unwrap()).unwrap();
        assert_eq!(facts.pid, first["pid"].as_u64().map(|pid| pid as u32));
        // The thread that hangs is in it.
        let says = |line: &str| line.starts_with("out trigger ") && line.ends_with(mode);
        let output = app.output(instance);
        let threads: Vec<u32> = output
            .lines()
            .filter(|line| says(line))
            .map(|line| line.split(' ').nth(2).unwrap().parse().unwrap())
            .collect();
        assert!(
            threads.iter().any(|thread| facts.threads.contains(thread)),
            "{threads:?} {:?}",
            facts.threads
        );
        // Its record has the end.
        let record = folder.join(file.replace(".dmp", ".json"));
        let record: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
        assert_eq!(record["trigger"], "hangWatchdog");
        assert_eq!(record["dumpFile"], file);
        assert_eq!(record["pid"], first["pid"]);
        assert_eq!(
            (&record["endClass"], &record["exitCode"]),
            (&json!("hang"), &json!("0x20550010"))
        );
    }
    app.cleanup();
}
