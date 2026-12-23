// SPDX-License-Identifier: GPL-3.0-or-later
//! What a child in the role of core hears of the other children: their starts, ends and restarts, and, when it becomes
//! ready, the last word about each of them (docs/dev/guardian.md, "What core hears").
mod support;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use support::*;

/// The notifications that a child printed, in their order: the method and the parameters.
fn heard(output: &str) -> Vec<(String, Value)> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("out heard "))
        .map(|rest| {
            let (method, params) = rest.split_once(' ').unwrap();
            (method.to_owned(), serde_json::from_str(params).unwrap())
        })
        .collect()
}

/// The notifications in a stdio file, whose lines begin with the time at which the guardian read them.
fn heard_in(file: &Path) -> Vec<(String, Value)> {
    heard(&untimed(&fs::read_to_string(file).unwrap()))
}

/// The fields of the lines of the guardian of this kind about this child.
fn about(lines: &[Value], event: &str, instance: &str) -> Vec<Value> {
    lines
        .iter()
        .filter(|line| line["evt"] == event && line["f"]["instance"] == instance)
        .map(|line| line["f"].clone())
        .collect()
}

/// Whether a notification says what the line of the guardian said, in each of its own fields.
fn says(params: &Value, line: &Value) -> bool {
    let params = params.as_object().unwrap();
    !params.is_empty() && params.iter().all(|(key, value)| line[key] == *value)
}

fn on_failure(mut entry: Value) -> Value {
    entry["restart"] = "onFailure".into();
    entry
}

/// Under `never`, the default of a plan entry, nothing in the log says that a child stays off, but core hears why.
#[test]
fn core_hears_why_a_child_under_never_stays_off_also_when_no_process_of_it_ever_ran() {
    let test = Test::new(60);
    let mut core = entry("core", &["connect"], true);
    core["role"] = "core".into();
    let missing = |instance| {
        let mut entry = entry(instance, &[], false);
        entry["exe"] = "absent-program.exe".into();
        entry
    };
    let children = vec![
        // Its start fails before core can hear anything.
        missing("early"),
        core,
        missing("late"),
        entry("fails", &["exitCode", "1"], false),
        entry("clean", &["connect", "--done-after-ms", "0"], true),
    ];
    let app = App::start(&test, children, false);
    let ends = |output: &str| -> Vec<Value> {
        let heard = heard(output).into_iter();
        heard
            .filter(|(method, _)| method == "proc.ended")
            .map(|(_, params)| params)
            .collect()
    };
    let output = app.output_until(&test, "core", |output| ends(output).len() == 4);
    let ends = ends(&output);
    let lines = app.logs();
    let end_of = |instance: &str| {
        let mut of = ends.iter().filter(|params| params["instance"] == instance);
        let end = of.next().unwrap().clone();
        assert_eq!(of.next(), None, "{instance}");
        end
    };
    for instance in ["early", "late"] {
        let mut end = end_of(instance);
        let error = end.as_object_mut().unwrap().remove("error").unwrap();
        assert_eq!(error["code"], "PROC_START_FAILED");
        let failed = &about(&lines, "proc.startFailed", instance)[0];
        for (name, value) in error["params"].as_object().unwrap() {
            assert_eq!(*value, failed[name], "{name}");
        }
        // Nothing names a process or says how it ended.
        let nothing = json!({"role": "test", "instance": instance, "lastLogLines": []});
        assert_eq!(end, nothing);
    }
    let fails = end_of("fails");
    assert_eq!(
        fails["pid"],
        about(&lines, "proc.started", "fails")[0]["pid"]
    );
    assert_eq!(fails["endClass"], "errorExit");
    assert_eq!(fails["error"]["code"], "PROC_STAYS_OFF");
    assert_eq!(fails["error"]["params"], json!({"component": "test"}));
    let clean = end_of("clean");
    assert_eq!(clean["endClass"], "cleanExit");
    assert_eq!(clean.get("error"), None);
    let said = lines.iter().any(|line| line["evt"] == "proc.notRestarted");
    assert!(!said);
    app.cleanup();
}

#[test]
fn core_hears_what_becomes_of_the_others_and_their_state_when_it_is_ready_again() {
    let test = Test::new(120);
    let mut core = on_failure(entry("core", &["connect"], true));
    core["role"] = "core".into();
    let children = vec![
        entry("before", &["idle"], false),
        core,
        // A child that may be started again connects; this one ends before it can.
        on_failure(entry("fails", &["exitCode", "1"], true)),
    ];
    let app = App::start(&test, children, false);
    // `fails` starts after core is ready, and is started again until its restarts are used up.
    let spent = |lines: &[Value]| !about(lines, "proc.notRestarted", "fails").is_empty();
    app.until_within(&test, Duration::from_secs(60), spent);
    let last_end = |output: &str| {
        heard(output)
            .iter()
            .any(|(method, params)| method == "proc.ended" && params.get("error").is_some())
    };
    let output = app.output_until(&test, "core", last_end);
    let lines = app.logs();
    let heard = heard(&output);
    // When it became ready: the one that had started before.
    let (method, params) = &heard[0];
    assert_eq!(method, "proc.started");
    assert!(
        says(params, &about(&lines, "proc.started", "before")[0]),
        "{params}"
    );
    // Then all that became of `fails`, as it came, and nothing about anybody else.
    let methods: Vec<_> = heard[1..]
        .iter()
        .map(|(method, _)| method.as_str())
        .collect();
    let round = ["proc.started", "proc.ended", "proc.restarting"];
    let mut expected = round.repeat(3);
    expected.extend(&round[..2]);
    assert_eq!(methods, expected);
    let of = |method: &str| -> Vec<&Value> {
        let said = heard[1..].iter().filter(|(said, _)| said == method);
        said.map(|(_, params)| params).collect()
    };
    for params in heard[1..].iter().map(|(_, params)| params) {
        assert_eq!(params["instance"], "fails", "{params}");
    }
    let lines_of = |event| about(&lines, event, "fails");
    for (method, event) in [
        ("proc.started", "proc.started"),
        ("proc.restarting", "proc.restarting"),
    ] {
        let said = of(method);
        let logged = lines_of(event);
        assert_eq!(said.len(), logged.len(), "{method}");
        for (params, line) in said.iter().zip(&logged) {
            assert!(says(params, line), "{params} {line}");
        }
    }
    let ends = of("proc.ended");
    let logged = lines_of("proc.ended");
    assert_eq!(ends.len(), 4);
    for (index, (params, line)) in ends.iter().zip(&logged).enumerate() {
        let mut params = (*params).clone();
        let error = params.as_object_mut().unwrap().remove("error");
        assert!(says(&params, line), "{params} {line}");
        assert_eq!(params["endClass"], "errorExit");
        assert_eq!(error.is_some(), index == 3, "{params}");
    }
    // The last end says why it stays off.
    let error = &ends[3]["error"];
    assert_eq!(error["code"], "PROC_RESTART_BUDGET_SPENT");
    let parameters = json!({"component": "test", "restarts": 3, "minutes": 5});
    assert_eq!(error["params"], parameters);
    assert_eq!(*error, lines_of("proc.notRestarted")[0]["error"]);

    // A new core hears the state of the others when it is ready: the one that runs, and the last end of the one that stays
    // off, with its error.
    let first = about(&lines, "proc.started", "core").remove(0);
    end(&first, 1);
    let ready_twice = |lines: &[Value]| about(lines, "proc.ready", "core").len() == 2;
    app.until(&test, ready_twice);
    let files = app.output_files("core");
    assert_eq!(files.len(), 2, "{files:?}");
    let second = &files[1];
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while heard_in(second).len() < 2 {
        test.check();
        assert!(std::time::Instant::now() < deadline, "the state deadline");
        std::thread::sleep(Duration::from_millis(10));
    }
    let state = heard_in(second);
    let said: Vec<_> = state
        .iter()
        .map(|(method, params)| (method.as_str(), &params["instance"]))
        .collect();
    assert_eq!(
        said,
        [
            ("proc.started", &json!("before")),
            ("proc.ended", &json!("fails"))
        ]
    );
    assert_eq!(state[0].1, heard[0].1);
    assert_eq!(state[1].1, *ends[3]);
    // Nothing failed to go.
    let lines = app.logs();
    let failed: Vec<_> = lines
        .iter()
        .filter(|line| line["evt"] == "session.notifyFailed")
        .collect();
    assert!(failed.is_empty(), "{failed:?}");
    app.cleanup();
}
