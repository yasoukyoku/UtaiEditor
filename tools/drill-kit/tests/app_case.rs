// SPDX-License-Identifier: GPL-3.0-or-later
//! What the cases for the whole application take from the plan of the app root, and which processes may start only once.
#![cfg(windows)]
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};
use utai_drill_kit::app_case::{as_planned, started_once};
use utai_harness::{Deadline, plan::Program};

#[test]
fn a_process_that_starts_again_in_a_case_may_start_more_than_once_there() {
    for (audio_comes_back, for_a_user, expected) in [
        (false, false, &["core", "audio", "shell"][..]),
        (true, false, &["core", "shell"]),
        // Audio has the restart of the plan there too, but it does not end.
        (false, true, &["core", "audio"]),
        (true, true, &["core"]),
    ] {
        let once = started_once(audio_comes_back, for_a_user);
        assert_eq!(once, expected, "{audio_comes_back} {for_a_user}");
    }
}

#[test]
fn a_process_connects_and_starts_again_as_the_plan_of_the_root_says() {
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("planned-{}", std::process::id()));
    let folder = root.join("app").join(env!("CARGO_PKG_VERSION"));
    fs::create_dir_all(&folder).unwrap();
    let wait = Deadline::after("app_case", "the plan", Duration::from_secs(20));
    let said = |program: &Program| -> Value {
        json!([program.connects, program.ready_timeout_ms, program.restart])
    };
    let mut programs = ["core", "audio", "shell"].map(|role| {
        let mut program = Program::new(folder.join(role), role, role);
        program.connects = role != "shell";
        program.ready_timeout_ms = 45_000;
        program
    });
    let plan = json!({"children": [
        {"role": "core", "connects": true, "restart": "never"},
        {"role": "audio", "connects": true, "restart": "onFailure"},
        {"role": "shell", "connects": true, "restart": "onFailure", "readyTimeoutMs": 300_000},
    ]});
    fs::write(folder.join("plan.json"), plan.to_string()).unwrap();
    as_planned(&root, &mut programs, "audio", &wait).unwrap();
    let before = [
        json!([true, 45_000, null]),
        json!([true, 45_000, "onFailure"]),
        json!([false, 45_000, null]),
    ];
    assert_eq!(programs.each_ref().map(said), before);
    as_planned(&root, &mut programs, "shell", &wait).unwrap();
    assert_eq!(said(&programs[2]), json!([true, 300_000, "onFailure"]));

    // A plan that does not say it is an error: with a guess the case would judge something else than the product.
    let without = json!({"children": [{"role": "shell", "connects": true}]});
    fs::write(folder.join("plan.json"), without.to_string()).unwrap();
    for role in ["shell", "audio"] {
        let error = as_planned(&root, &mut programs, role, &wait).unwrap_err();
        let expected = format!("does not say how {role} starts again");
        assert!(error.to_string().contains(&expected), "{error}");
    }
    fs::remove_dir_all(root).unwrap();
}
