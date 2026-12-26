// SPDX-License-Identifier: GPL-3.0-or-later
//! Children whose plan entries say `restart: onFailure`: they are started again after a failure (ADR-0030 item 1), and one
//! that hangs is ended after its dump (ADR-0013 item 27).
mod support;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, File},
    path::Path,
    sync::PoisonError,
    time::Duration,
};
use support::*;
use utai_crash_format::read_dump;
use utai_ipc::RunId;
use utai_protocol::constants::LOG_ROTATION_BYTES;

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
fn failures_and_failed_starts_are_started_again_three_times() {
    let test = Test::new();
    // Only a child that connects may be started again, also when it ends before it has connected.
    let early = on_failure(entry("early", &["exitCode", "1"], true));
    let mut missing = on_failure(entry("missing", &[], true));
    missing["exe"] = "absent-program.exe".into();
    // It is ready each time.
    let fails = ["connect", "--exit-after-ms", "500", "--exit-code", "1"];
    let later = ["failFirst", "2", "1", "connect", "--done-after-ms", "500"];
    let children = vec![
        on_failure(entry("fails", &fails, true)),
        early,
        missing,
        entry("once", &["exitCode", "1"], false),
        on_failure(entry("later", &later, true)),
    ];
    let app = App::start(&test, children, false);
    assert!(app.process.wait(&test, HANG).success());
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
    assert_eq!(counts("early"), [4, 0, 3, 1]);
    assert_eq!(counts("missing"), [0, 4, 3, 1]);
    assert_eq!(counts("once"), [1, 0, 0, 0]);
    assert_eq!(counts("later"), [3, 0, 2, 1]);
    let never_ready = json!({"component": "test", "starts": 4});
    let spent = json!({"component": "test", "restarts": 3, "minutes": 5});
    for (instance, reason, code, params) in [
        ("fails", "spent", "PROC_RESTART_BUDGET_SPENT", &spent),
        ("early", "neverReady", "PROC_NEVER_READY", &never_ready),
        ("missing", "neverReady", "PROC_NEVER_READY", &never_ready),
    ] {
        let fields = ["role", "attempt", "budgetRemaining", "backoffMs"];
        let restarts = about(&lines, "proc.restarting", instance);
        let restarts: Vec<_> = restarts
            .iter()
            .map(|f| json!(fields.map(|field| &f[field])))
            .collect();
        let expected = [[1, 2, 0], [2, 1, 1000], [3, 0, 5000]]
            .map(|[attempt, left, wait]| json!(["test", attempt, left, wait]));
        assert_eq!(restarts, expected, "{instance}");
        let off = lines
            .iter()
            .find(|line| line["evt"] == "proc.notRestarted" && line["f"]["instance"] == instance)
            .unwrap();
        assert_eq!(off["lvl"], "error");
        assert_eq!(off["code"], code);
        assert_eq!(off["f"]["reason"], reason);
        assert_eq!(off["f"]["error"]["params"], *params);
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

/// A child that is started again writes its output above the files of its earlier start, also where the bound of the chain
/// of that start freed lower numbers: the order of the indexes is that of time (docs/dev/logs.md, "A chain of files").
#[test]
fn a_start_again_writes_above_the_files_of_the_earlier_start() {
    let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
    let test = Test::new();
    // Lines of 4 KiB, a little more with the prefix of the guardian, for five files of 16 MiB and part of a sixth: the
    // chain of each start keeps its first file and its last three, and frees the two in between.
    let bytes = (5 * LOG_ROTATION_BYTES + LOG_ROTATION_BYTES / 2).to_string();
    // Only a child that connects may be started again; it ends with a failure once it has written its lines.
    let args = [
        "connect",
        "--flood",
        bytes.as_str(),
        "--exit-after-ms",
        "0",
        "--exit-code",
        "1",
    ];
    let mut child = on_failure(entry("flood", &args, true));
    // It sends no heartbeat while it writes, which takes seconds on a busy machine.
    child["heartbeatTimeoutMs"] = 120_000.into();
    let app = App::start(&test, vec![child], false);
    let ended = |lines: &[Value]| about(lines, "proc.ended", "flood").len() >= 2;
    let lines = app.until_within(&test, Duration::from_secs(90), ended);
    let index = |path: &Path| -> u64 {
        let stem = path.file_stem().unwrap().to_str().unwrap();
        stem.rsplit('.').next().unwrap().parse().unwrap()
    };
    // The last file of each of the first two starts.
    let last: Vec<u64> = about(&lines, "proc.ended", "flood")[..2]
        .iter()
        .map(|f| index(Path::new(f["stdioLogPath"].as_str().unwrap())))
        .collect();
    let mut indexes: Vec<u64> = app.output_files("flood").iter().map(|p| index(p)).collect();
    indexes.sort_unstable();
    let of = |low: Option<u64>, high: u64| -> Vec<u64> {
        let after = |index: &u64| low.is_none_or(|low| *index > low);
        indexes
            .iter()
            .copied()
            .filter(|i| after(i) && *i <= high)
            .collect()
    };
    let first = of(None, last[0]);
    assert_eq!(first, [0, 3, 4, 5], "{indexes:?}");
    // The second start begins above the highest file of the first one and keeps its own first file and last three.
    let second = of(Some(last[0]), last[1]);
    assert_eq!(second, [6, 9, 10, 11], "{indexes:?}");
    app.cleanup();
}

/// The first start again of a shell gets every window that was open, the next one the main window alone, and a child in
/// another role nothing at all.
#[test]
fn a_shell_that_is_started_again_hears_which_windows_were_open() {
    let test = Test::new();
    let mut shell = on_failure(commanded("shell"));
    shell["role"] = "shell".into();
    let window = |number, x| {
        let place =
            json!({"x": x, "y": -20, "width": 900, "height": 700, "maximized": number == 1});
        json!({"number": number, "kind": "main", "params": {"text": "\u{e9}"}, "place": place})
    };
    let open = json!({"windows": [window(1, -1900), window(3, 40)], "next": 4});
    let main = json!({"windows": [window(1, -1900)], "next": 4});
    let none = json!({"windows": [], "next": 2});
    // Each start does the same. The second answer comes when the guardian has heard of the windows.
    let commands = format!("ask-windows\nready\nwindows {open}\nask-windows\n");
    let root = new_root(|run| format!("u{}", &run.as_str()[..4]));
    fs::write(root.join("shell.commands"), commands).unwrap();
    // Every other child is told that there is no such request.
    let mut core = commanded("core");
    core["role"] = "core".into();
    fs::write(root.join("core.commands"), "ask-windows\n").unwrap();
    let run = RunId::generate().unwrap();
    let app = App::start_in(root, run, &test, vec![core, shell], false, &[]);
    let refused = |output: &str| {
        let answer = |line: &str| line.strip_prefix("out ask-windows ").map(str::to_owned);
        output.lines().find_map(answer)
    };
    let output = app.output_until(&test, "core", |output| refused(output).is_some());
    let expected = "error -32601 IPC_METHOD_NOT_FOUND";
    assert_eq!(refused(&output).as_deref(), Some(expected));
    let answers = |output: &str| {
        let lines = output.lines();
        let answers = lines.filter_map(|line| line.strip_prefix("out windows-before "));
        let answers = answers.map(|answer| serde_json::from_str(answer).unwrap());
        answers.collect::<Vec<Value>>()
    };
    for start in 1..=3 {
        app.output_until(&test, "shell", |output| answers(output).len() >= 2 * start);
        let started = app.until(&test, |lines| {
            about(lines, "proc.started", "shell").len() == start
        });
        end(&about(&started, "proc.started", "shell")[start - 1], 7);
    }
    let answers = answers(&app.output("shell"));
    let expected = [&none, &none, &open, &open, &main, &main];
    assert_eq!(answers[..6].iter().collect::<Vec<_>>(), expected);
    // The user waits only for the first one, and it may come to the front.
    let lines = app.logs();
    let first = &about(&lines, "proc.started", "shell")[0]["pid"];
    let in_front = about(&lines, "shell.toTheFront", "shell");
    assert_eq!(in_front.len(), 2, "one for each question");
    assert!(in_front.iter().all(|fields| fields["pid"] == *first));
    app.stop();
    app.cleanup();
}

#[test]
fn a_child_that_hangs_under_on_failure_is_dumped_ended_and_started_again() {
    let test = Test::new();
    // The shell has a job of its own inside that of the guardian, and it never says that it is ready.
    let modes = [
        ("lock", "holdLock"),
        ("loop", "busyLoop"),
        ("shell", "holdLock"),
    ];
    let children = modes.map(|(instance, mode)| {
        let mut entry = on_failure(entry(instance, &[mode], true));
        if instance == "shell" {
            entry["role"] = "shell".into();
            // As long as the others may be silent. On a busy machine a process can need seconds until it runs.
            entry["readyTimeoutMs"] = 10_000.into();
        }
        if instance == "loop" {
            // It uses the processor, so it hangs only after three limits: with this one about as soon as the others.
            entry["heartbeatTimeoutMs"] = 3000.into();
        }
        entry
    });
    let app = App::start(&test, children.into(), false);
    let folder = app.root.join("logs").join("crash");
    for (instance, mode) in modes {
        // On a busy machine the guardian itself has no turn for a while, and then each silence begins again.
        let lines = app.until_within(&test, Duration::from_secs(120), |lines| {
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
