// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(windows)]
use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use utai_harness::{
    Deadline,
    logs::Line,
    members::MemberIdentity,
    run::RunFolder,
    smoke::{
        self, Media, check_task_progress, event_findings, no_partial_exports, survivor_findings,
        unexpected_members,
    },
};

fn good() -> Value {
    json!({"taskId":"export","kind":"export","state":"running","progress":{"done":2,"total":4,"unit":"frames"},"startedAt":"2026-01-01T00:00:00.000+00:00"})
}
#[test]
fn export_progress_accepts_forward_steps_and_exact_completion() {
    let wait = Deadline::after("export", "task completion", Duration::from_secs(1));
    let mut task = good();
    assert!(
        !check_task_progress(&serde_json::from_value(task.clone()).unwrap(), 4, 1, &wait).unwrap()
    );
    task["state"] = "completed".into();
    task["progress"]["done"] = 4.into();
    assert!(check_task_progress(&serde_json::from_value(task).unwrap(), 4, 2, &wait).unwrap());
}
#[test]
fn each_progress_contract_has_its_own_control() {
    let wait = Deadline::after("export", "task completion", Duration::from_secs(1));
    for (key, value) in [
        ("done", json!(0)),
        ("done", json!(5)),
        ("total", json!(5)),
        ("total", Value::Null),
        ("unit", json!("steps")),
    ] {
        let mut task = good();
        task["progress"][key] = value;
        assert!(
            check_task_progress(&serde_json::from_value(task).unwrap(), 4, 1, &wait)
                .unwrap_err()
                .detail
                .contains("progress")
        );
    }
    let mut task = good();
    task["state"] = "completed".into();
    assert!(
        check_task_progress(&serde_json::from_value(task).unwrap(), 4, 1, &wait)
            .unwrap_err()
            .detail
            .contains("did not finish")
    );
    let mut task = good();
    task["state"] = "failed".into();
    assert!(
        check_task_progress(&serde_json::from_value(task).unwrap(), 4, 1, &wait)
            .unwrap_err()
            .detail
            .contains("without completion")
    );
}

#[test]
fn each_tap_event_and_early_error_has_one_finding_and_late_error_is_only_recorded() {
    let baseline = Line {
        file: "audio.0.jsonl".into(),
        number: 2,
        value: json!({"evt":"audio.loaded","lvl":"info","t":"2026-01-01T00:00:00.000+00:00"}),
    };
    let cutoff = 1_767_225_600_000;
    assert!(event_findings(std::slice::from_ref(&baseline), cutoff).is_empty());
    for event in ["tap.failed", "tap.overflow"] {
        let mut line = baseline.clone();
        line.value["evt"] = event.into();
        let findings = event_findings(&[line], cutoff);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].code, "TAP_RECORDING");
    }
    let mut line = baseline;
    line.value["lvl"] = "error".into();
    let findings = event_findings(std::slice::from_ref(&line), cutoff);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].code, "PROCESS_ERROR");
    line.value["t"] = "2026-01-01T00:00:00.001+00:00".into();
    assert!(event_findings(&[line], cutoff).is_empty());
}

#[test]
fn a_completed_export_cannot_leave_a_partial_file() {
    let wait = Deadline::after(
        "export",
        "no partial export siblings",
        Duration::from_secs(5),
    );
    let folder = utai_harness::run::RunFolder::create(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")),
        &wait,
    )
    .unwrap();
    no_partial_exports(&folder.media, &wait).unwrap();
    std::fs::write(
        folder.media.join("export.wav.00000000.UTAI-PARTIAL"),
        b"unfinished",
    )
    .unwrap();
    assert_eq!(
        no_partial_exports(&folder.media, &wait).unwrap_err().detail,
        "completed export left a .utai-partial file"
    );
    folder.remove_passed(&wait).unwrap();
}

fn member(image: &str, pid: u32) -> MemberIdentity {
    MemberIdentity {
        pid,
        start: format!("{pid}000"),
        image: image.into(),
    }
}
#[test]
fn only_core_audio_and_a_console_host_may_be_in_the_job() {
    let allowed = [
        member("utai-core.exe", 10),
        member("AUDIO.EXE", 11),
        member("ConHost.exe", 12),
    ];
    assert!(unexpected_members(&allowed).is_empty());
    let mut members = allowed.to_vec();
    members.push(member("helper.exe", 13));
    let findings = unexpected_members(&members);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].code, "JOB_UNEXPECTED_MEMBER");
    assert!(
        findings[0].detail.starts_with("helper.exe pid 13 "),
        "{}",
        findings[0].detail
    );
}
#[test]
fn every_survivor_is_its_own_finding_with_image_pid_and_start() {
    let findings = survivor_findings(&[member("audio.exe", 11), member("conhost.exe", 12)]);
    assert_eq!(
        findings
            .iter()
            .map(|f| (f.code.as_str(), f.detail.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "JOB_SURVIVOR",
                "audio.exe pid 11 start 11000 still runs after the guardian ended"
            ),
            (
                "JOB_SURVIVOR",
                "conhost.exe pid 12 start 12000 still runs after the guardian ended"
            ),
        ]
    );
}
#[test]
fn the_leak_samples_field_is_recorded_with_any_value_and_only_when_present() {
    let started = |fields: Value| Line {
        file: "audio.0.jsonl".into(),
        number: 1,
        value: json!({"evt":"audio.started","f":fields}),
    };
    assert_eq!(smoke::leak_samples(&[started(json!({"diag":true}))]), None);
    for value in [json!(false), json!(true), json!("yes")] {
        assert_eq!(
            smoke::leak_samples(&[started(json!({"leakSamples":value}))]),
            Some(value)
        );
    }
}
#[test]
fn path_allowance_counts_the_longest_media_path_as_json_text() {
    // runs\media.0123\export.wav has 26 characters; as JSON text its two backslashes are doubled
    // and quotes added: 30. The temporary export name adds 22.
    let media = Media::in_folder(Path::new("runs\\media.0123"));
    assert_eq!(smoke::path_json_bytes(&media), 30 + 22);
}
#[test]
fn a_passed_run_folder_that_cannot_be_removed_is_only_a_warning() {
    let wait = Deadline::after("cleanup control", "run folder", Duration::from_secs(5));
    let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let folder = RunFolder::create(parent, &wait).unwrap();
    let root = folder.root.clone();
    assert_eq!(smoke::remove_passed_run(folder), None);
    assert!(!root.exists());
    let folder = RunFolder::create(parent, &wait).unwrap();
    let root = folder.root.clone();
    fs::write(root.join("harness.marker"), b"another owner\n").unwrap();
    let warning = smoke::remove_passed_run(folder).unwrap();
    assert!(warning.starts_with("WARNING: "), "{warning}");
    assert!(warning.contains("run marker differs"), "{warning}");
    fs::remove_dir_all(root).unwrap();
}
