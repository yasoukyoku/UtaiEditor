// SPDX-License-Identifier: GPL-3.0-or-later
use std::{fs, path::Path, time::Duration};
use utai_harness::{
    Deadline,
    logs::{self, Completion},
    run::{PreparedRun, RunFolder},
};
use utai_ipc::RunId;

fn wait() -> Deadline {
    Deadline::after("files", "run folder and logs", Duration::from_secs(5))
}
fn folder() -> RunFolder {
    RunFolder::create(Path::new(env!("CARGO_TARGET_TMPDIR")), &wait()).unwrap()
}

#[test]
fn rotation_is_numeric_and_other_runs_are_excluded() {
    let folder = folder();
    let logs = folder.root.join("logs");
    fs::create_dir(&logs).unwrap();
    for index in [10, 9, 0] {
        fs::write(
            logs.join(logs::log_name("core", &folder.run, index)),
            format!("{{\"index\":{index}}}\n"),
        )
        .unwrap();
    }
    fs::write(logs.join("core.other.0.jsonl"), b"invalid\n").unwrap();
    let lines = logs::read(&logs, "core", &folder.run, Completion::Finished, &wait()).unwrap();
    assert_eq!(
        lines
            .iter()
            .map(|l| l.value["index"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [0, 9, 10]
    );
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn an_existing_nonempty_run_folder_is_refused_and_untouched() {
    let folder = folder();
    let before = fs::read(folder.root.join("harness.marker")).unwrap();
    let run = RunId::generate().unwrap();
    let error = RunFolder::create_at(&folder.root, run, &wait()).unwrap_err();
    assert!(error.detail.contains("must not exist"));
    assert_eq!(
        fs::read(folder.root.join("harness.marker")).unwrap(),
        before
    );
    folder.remove_passed(&wait()).unwrap();
}
#[test]
fn a_run_in_an_assembled_root_keeps_its_plan_and_never_removes_it() {
    let owner = folder();
    fs::write(owner.root.join("plan.json"), b"original").unwrap();
    let assembled = RunFolder::assembled(&owner.root, &wait()).unwrap();
    let run = assembled.run.clone();
    let PreparedRun { folder, start, .. } = PreparedRun::new(
        assembled,
        Path::new("UtaiEditor.exe"),
        vec![],
        false,
        wait(),
    )
    .unwrap();
    drop(start);
    assert_eq!(fs::read(owner.root.join("plan.json")).unwrap(), b"original");
    assert!(folder.plan.is_file());
    let name = folder.plan.file_name().unwrap().to_str().unwrap();
    assert!(name.contains(run.as_str()), "{name}");
    assert!(folder.media.is_dir());
    folder.remove_passed(&wait()).unwrap();
    assert!(owner.root.is_dir());
    owner.remove_passed(&wait()).unwrap();
}
#[test]
fn an_assembled_root_refuses_a_media_folder_that_exists() {
    let owner = folder();
    let run = RunId::generate().unwrap();
    let media = owner.root.join(format!("media.{}", logs::run8(&run)));
    fs::create_dir(&media).unwrap();
    fs::write(media.join("export.wav"), b"earlier").unwrap();
    let error = RunFolder::assembled_at(&owner.root, run, &wait()).unwrap_err();
    assert!(error.detail.contains("exclusive media folder"), "{error}");
    assert_eq!(fs::read(media.join("export.wav")).unwrap(), b"earlier");
    owner.remove_passed(&wait()).unwrap();
}
#[test]
fn a_rotated_file_cannot_leave_a_half_line_even_while_next_file_lives() {
    let folder = folder();
    let logs = folder.root.join("logs");
    fs::create_dir(&logs).unwrap();
    fs::write(logs.join(logs::log_name("core", &folder.run, 0)), b"{").unwrap();
    fs::write(logs.join(logs::log_name("core", &folder.run, 1)), b"{}\n").unwrap();
    let error = logs::read(&logs, "core", &folder.run, Completion::Live, &wait()).unwrap_err();
    assert!(error.detail.contains(":1: incomplete last line"));
    folder.remove_passed(&wait()).unwrap();
}
