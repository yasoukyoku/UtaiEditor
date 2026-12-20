// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::PathBuf;
use utai_drill_kit::{
    Status,
    processes::{self, Answer, CallError, Identity, Member, Process, Request, Required},
};
struct Good {
    root: String,
    base: String,
    processes: Vec<Process>,
    answer: Answer,
    required: Vec<Required>,
}
impl Good {
    fn new() -> Self {
        let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .to_string_lossy()
            .to_string();
        let root = format!("{base}/app");
        let items = [
            (1, 0, 10, "UtaiEditor.exe"),
            (2, 1, 11, "utai-core.exe"),
            (3, 1, 12, "audio.exe"),
            (4, 1, 13, "utai-ui.exe"),
            (5, 4, 14, "msedgewebview2.exe"),
            (6, 5, 15, "msedgewebview2.exe"),
        ];
        let processes: Vec<_> = items
            .into_iter()
            .map(|(pid, parent, start, name)| Process {
                pid,
                parent,
                start: Ok(start),
                name: name.into(),
                image: Ok(format!("{root}/{name}")),
            })
            .collect();
        let answer = Answer {
            members: processes
                .iter()
                .skip(1)
                .map(|process| Member {
                    pid: process.pid,
                    start: process.start.unwrap(),
                    image: Some(process.name.clone()),
                })
                .collect(),
            skipped: vec![],
        };
        let required = [
            ("UtaiEditor.exe", 1),
            ("utai-core.exe", 1),
            ("audio.exe", 1),
            ("utai-ui.exe", 1),
            ("msedgewebview2.exe", 2),
        ]
        .into_iter()
        .map(|(name, minimum)| Required {
            name: name.into(),
            minimum,
        })
        .collect();
        Self {
            root,
            base,
            processes,
            answer,
            required,
        }
    }
    fn request(&self) -> Request<'_> {
        Request {
            root: &self.root,
            base: &self.base,
            guardian: Identity { pid: 1, start: 10 },
            shell: Identity { pid: 4, start: 13 },
            required: &self.required,
            engine: "msedgewebview2.exe",
            engine_minimum: 2,
        }
    }
    fn bad(&self, code: &str, status: Status) {
        let checks = processes::judge(
            &self.processes,
            &self.processes,
            &self.answer,
            &self.request(),
        )
        .unwrap();
        let bad: Vec<_> = checks
            .iter()
            .filter(|check| check.status != Status::Pass)
            .map(|check| (check.code, check.status))
            .collect();
        assert_eq!(bad, [(code, status)], "{checks:?}");
    }
    fn pass(&self) {
        assert!(
            processes::judge(
                &self.processes,
                &self.processes,
                &self.answer,
                &self.request()
            )
            .unwrap()
            .iter()
            .all(|check| check.status == Status::Pass)
        );
    }
}
#[test]
fn stable_tree_and_root_lists_pass() {
    Good::new().pass();
}
#[test]
fn child_missing_in_job_answer_is_outside() {
    let mut data = Good::new();
    data.answer.members.retain(|member| member.pid != 6);
    data.bad("PROCESS_OUTSIDE_JOB", Status::Finding);
}
#[test]
fn same_pid_with_another_creation_time_is_outside() {
    let mut data = Good::new();
    data.answer.members[0].start += 1;
    data.bad("PROCESS_OUTSIDE_JOB", Status::Finding);
}
#[test]
fn orphan_below_root_is_seen_without_a_tree_parent() {
    let mut data = Good::new();
    data.processes.push(Process {
        pid: 7,
        parent: 99,
        start: Ok(20),
        name: "audio.exe".into(),
        image: Ok(format!("{}/audio.exe", data.root)),
    });
    data.bad("PROCESS_OUTSIDE_JOB", Status::Finding);
}
#[test]
fn reused_parent_pid_is_not_ancestry() {
    let mut data = Good::new();
    data.processes[4].start = Ok(12);
    data.answer.members[3].start = 12;
    data.bad("PROCESS_TREE", Status::Finding);
}
#[test]
fn whole_path_components_exclude_root_suffix() {
    let data = Good::new();
    assert_eq!(
        processes::relative(&format!("{}2/other.exe", data.root), &data.root, &data.base).unwrap(),
        None
    );
    data.pass();
}
#[test]
fn case_slashes_extended_and_relative_roots_match() {
    let mut data = Good::new();
    let original = processes::lists(
        &data.processes,
        &data.processes,
        &data.root,
        &data.base,
        data.request().shell,
        &data.required,
    )
    .unwrap();
    let plain = data.root.replace('/', "\\");
    let extended = format!(
        "{}?{}{}",
        char::from(92).to_string().repeat(2),
        char::from(92),
        plain.trim_start_matches("\\\\?\\")
    );
    for root in [
        data.root.to_uppercase(),
        data.root.replace('\\', "/"),
        extended,
        "app".into(),
    ] {
        data.root = root;
        let lists = processes::lists(
            &data.processes,
            &data.processes,
            &data.root,
            &data.base,
            data.request().shell,
            &data.required,
        )
        .unwrap();
        assert_eq!(lists.root.len(), original.root.len());
        data.pass();
    }
}
#[test]
fn extra_member_needs_an_explanation() {
    let mut data = Good::new();
    data.answer.members.push(Member {
        pid: 99,
        start: 100,
        image: Some("other.exe".into()),
    });
    data.processes.push(Process {
        pid: 99,
        parent: 98,
        start: Ok(100),
        name: "other.exe".into(),
        image: Ok(format!("{}/elsewhere/other.exe", data.base)),
    });
    data.bad("PROCESS_EXTRA_MEMBER", Status::Finding);
}
#[test]
fn console_host_and_child_of_plan_are_explained() {
    let mut data = Good::new();
    data.answer.members.push(Member {
        pid: 99,
        start: 100,
        image: Some("conhost.exe".into()),
    });
    data.pass();
    data.answer.members.last_mut().unwrap().image = Some("helper.exe".into());
    data.processes.push(Process {
        pid: 99,
        parent: 2,
        start: Ok(100),
        name: "helper.exe".into(),
        image: Ok(format!("{}/elsewhere/helper.exe", data.base)),
    });
    data.pass();
}
#[test]
fn skipped_identity_is_missing_evidence() {
    let mut data = Good::new();
    data.answer.skipped.push(99);
    data.bad("PROCESS_SKIPPED", Status::CouldNotJudge);
}
#[test]
fn unreadable_own_image_cannot_pass() {
    let mut data = Good::new();
    data.processes.push(Process {
        pid: 99,
        parent: 98,
        start: Ok(100),
        name: "audio.exe".into(),
        image: Ok(format!("{}/elsewhere/audio.exe", data.base)),
    });
    data.pass();
    data.processes.last_mut().unwrap().image = Err(CallError {
        call: "QueryFullProcessImageNameW",
        number: 5,
    });
    data.bad("PROCESS_UNREADABLE", Status::CouldNotJudge);
    data.answer.members.retain(|member| member.pid != 6);
    let checks = processes::judge(
        &data.processes,
        &data.processes,
        &data.answer,
        &data.request(),
    )
    .unwrap();
    assert!(
        checks
            .iter()
            .any(|check| check.code == "PROCESS_OUTSIDE_JOB" && check.status == Status::Finding)
    );
    assert!(
        checks
            .iter()
            .any(|check| check.code == "PROCESS_UNREADABLE")
    );
}

#[test]
fn tree_without_engines_is_a_finding() {
    let mut data = Good::new();
    data.processes[4].parent = 99;
    data.bad("PROCESS_TREE", Status::Finding);
}
#[test]
fn one_snapshot_only_does_not_prove_a_stable_process() {
    let data = Good::new();
    let mut after = data.processes.clone();
    after.push(Process {
        pid: 99,
        parent: 4,
        start: Ok(100),
        name: "helper.exe".into(),
        image: Ok(format!("{}/helper.exe", data.root)),
    });
    assert!(
        processes::judge(&data.processes, &after, &data.answer, &data.request())
            .unwrap()
            .iter()
            .all(|check| check.status == Status::Pass)
    );
}
#[test]
fn empty_root_list_and_missing_named_program_are_findings() {
    let mut data = Good::new();
    for process in &mut data.processes {
        process.image = Ok(format!("{}2/{}", data.root, process.name));
    }
    data.bad("PROCESS_ROOT_PROGRAMS", Status::Finding);
    let mut data = Good::new();
    data.processes[2].image = Ok(format!("{}2/audio.exe", data.root));
    data.bad("PROCESS_ROOT_PROGRAMS", Status::Finding);
}
#[test]
fn empty_post_end_list_needs_pre_end_proof_with_the_same_root() {
    let data = Good::new();
    assert_eq!(
        processes::judge_end(&data.processes, &[], &data.request())
            .unwrap()
            .status,
        Status::Pass
    );
    assert_eq!(
        processes::judge_end(&[], &[], &data.request())
            .unwrap()
            .code,
        "PROCESS_END_PROOF"
    );
    let mut missing = data.processes.clone();
    missing.remove(2);
    assert_eq!(
        processes::judge_end(&missing, &[], &data.request())
            .unwrap()
            .status,
        Status::CouldNotJudge
    );
    let result =
        processes::judge_end(&data.processes, &data.processes[2..3], &data.request()).unwrap();
    assert_eq!(
        (result.code, result.status),
        ("PROCESS_END_EMPTY", Status::Finding)
    );
}
#[test]
fn unreadable_possible_survivor_is_missing_evidence() {
    let mut data = Good::new();
    data.processes[2].image = Err(CallError {
        call: "OpenProcess",
        number: 5,
    });
    assert_eq!(
        processes::judge_end(&[], &data.processes, &data.request())
            .unwrap()
            .code,
        "PROCESS_END_UNREADABLE"
    );
}

#[test]
fn helper_in_one_snapshot_is_not_judged_but_stable_unrelated_helper_is_extra() {
    let mut data = Good::new();
    let helper = Process {
        pid: 99,
        parent: 98,
        start: Ok(100),
        name: "helper.exe".into(),
        image: Ok(format!("{}/elsewhere/helper.exe", data.base)),
    };
    data.answer.members.push(Member {
        pid: 99,
        start: 100,
        image: Some("helper.exe".into()),
    });
    let mut after = data.processes.clone();
    after.push(helper.clone());
    let checks = processes::judge(&data.processes, &after, &data.answer, &data.request()).unwrap();
    assert!(
        checks.iter().all(|check| check.status == Status::Pass),
        "{checks:?}"
    );
    assert_eq!(
        checks
            .iter()
            .find(|check| check.code == "PROCESS_EXTRA_MEMBER")
            .unwrap()
            .numbers["notJudged"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        processes::judge(&after, &data.processes, &data.answer, &data.request())
            .unwrap()
            .iter()
            .all(|check| check.status == Status::Pass)
    );
    data.processes.push(helper);
    data.bad("PROCESS_EXTRA_MEMBER", Status::Finding);
}
#[test]
fn only_absolute_drive_or_unc_images_can_be_below_root() {
    let data = Good::new();
    for image in [
        "Registry",
        "MemCompression",
        r"\\?\Volume{fixture}\x.exe",
        "helper.exe",
    ] {
        assert!(!processes::absolute_image(image));
        assert_eq!(
            processes::relative(image, &data.root, &data.base).unwrap(),
            None
        );
    }
    let drive = format!("{}{}", 'C', ':');
    assert!(!processes::absolute_image(&format!("{drive}relative.exe")));
    let unc = r"\\server\share\app";
    assert_eq!(
        processes::relative(r"\\?\UNC\server\share\app\x.exe", unc, &data.base).unwrap(),
        Some("x.exe".into())
    );
    assert!(processes::normalize(r"\\?\Volume{fixture}\x.exe", &data.base).is_err());
}

#[test]
fn prestart_refuses_readable_root_members_and_only_notes_unreadable_names() {
    let data = Good::new();
    let mut rows = vec![data.processes[2].clone()];
    let scan = processes::prestart(&rows, &data.root, &data.base, &data.required).unwrap();
    assert_eq!(scan.below_root.len(), 1);
    assert!(scan.unreadable.is_empty());
    rows[0].image = Err(CallError {
        call: "OpenProcess",
        number: 87,
    });
    rows[0].start = Err(CallError {
        call: "OpenProcess",
        number: 87,
    });
    let scan = processes::prestart(&rows, &data.root, &data.base, &data.required).unwrap();
    assert!(scan.below_root.is_empty());
    assert_eq!(scan.unreadable.len(), 1);
}

#[test]
fn unreadable_creation_time_is_never_a_stable_identity() {
    let data = Good::new();
    let mut rows = data.processes.clone();
    rows.push(Process {
        pid: 99,
        parent: 4,
        start: Err(CallError {
            call: "GetProcessTimes",
            number: 5,
        }),
        name: "helper.exe".into(),
        image: Ok(format!("{}/helper.exe", data.root)),
    });
    let lists = processes::lists(
        &rows,
        &rows,
        &data.root,
        &data.base,
        data.request().shell,
        &data.required,
    )
    .unwrap();
    assert!(
        !lists
            .root
            .iter()
            .chain(&lists.tree)
            .any(|process| process.pid == 99)
    );
}
#[test]
fn changed_shell_start_guardian_answer_and_old_unreadable_survivor_are_isolated() {
    let mut data = Good::new();
    let mut request = data.request();
    request.shell.start += 1;
    let checks =
        processes::judge(&data.processes, &data.processes, &data.answer, &request).unwrap();
    assert_eq!(
        checks
            .iter()
            .filter(|check| check.status != Status::Pass)
            .map(|check| check.code)
            .collect::<Vec<_>>(),
        ["PROCESS_TREE"]
    );
    data.answer.members.push(Member {
        pid: 1,
        start: 10,
        image: Some("UtaiEditor.exe".into()),
    });
    data.bad("PROCESS_EXTRA_MEMBER", Status::Finding);
    let mut old = data.processes[2].clone();
    old.start = Ok(9);
    old.image = Err(CallError {
        call: "OpenProcess",
        number: 5,
    });
    assert_eq!(
        processes::judge_end(&data.processes, &[old], &data.request())
            .unwrap()
            .status,
        Status::Pass
    );
}
#[test]
fn reused_pid_in_plan_ancestry_does_not_explain_a_stable_extra() {
    let mut data = Good::new();
    let helper = Process {
        pid: 99,
        parent: 2,
        start: Ok(10),
        name: "helper.exe".into(),
        image: Ok(format!("{}/elsewhere/helper.exe", data.base)),
    };
    data.processes.push(helper);
    data.answer.members.push(Member {
        pid: 99,
        start: 10,
        image: Some("helper.exe".into()),
    });
    data.bad("PROCESS_EXTRA_MEMBER", Status::Finding);
    data.processes.last_mut().unwrap().start = Ok(12);
    data.answer.members.last_mut().unwrap().start = 12;
    data.pass();
}

#[test]
fn unopened_matching_process_in_either_snapshot_is_unreadable_once() {
    let good = Good::new();
    let denied = Process {
        pid: 77,
        parent: 0,
        start: Err(CallError {
            call: "OpenProcess",
            number: 5,
        }),
        image: Err(CallError {
            call: "OpenProcess",
            number: 5,
        }),
        name: "utai-core.exe".into(),
    };
    for (before_denied, after_denied) in [(true, false), (false, true), (true, true)] {
        let mut before = good.processes.clone();
        let mut after = good.processes.clone();
        if before_denied {
            before.push(denied.clone());
        }
        if after_denied {
            after.push(denied.clone());
        }
        let lists = processes::lists(
            &before,
            &after,
            &good.root,
            &good.base,
            good.request().shell,
            &good.required,
        )
        .unwrap();
        assert_eq!(lists.unreadable.len(), 1);
        assert_eq!(lists.unreadable[0].pid, 77);
        let checks = processes::judge(&before, &after, &good.answer, &good.request()).unwrap();
        assert_eq!(
            checks
                .iter()
                .filter(|check| check.status != Status::Pass)
                .map(|check| (check.code, check.status))
                .collect::<Vec<_>>(),
            [("PROCESS_UNREADABLE", Status::CouldNotJudge)]
        );
        assert!(checks.len() > 1);
        assert!(checks[0].detail.contains("OpenProcess OS 5"));
    }
}
#[cfg(windows)]
#[test]
fn ended_process_kept_open_by_a_handle_is_left_out() {
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    assert!(child.wait().unwrap().success());
    // The child still holds the handle of the ended process, so its object and pid remain.
    assert!(processes::query(pid, 0, "ended.exe".into()).is_none());
    let own = processes::query(std::process::id(), 0, "own.exe".into()).unwrap();
    assert!(own.start.is_ok() && own.image.is_ok());
    drop(child);
}

struct GoodB(Good);

impl GoodB {
    fn new() -> Self {
        let mut data = Good::new();
        data.processes.truncate(4);
        data.answer.members.truncate(3);
        data.required.truncate(4);
        data.required[3].minimum = 5;
        for pid in 5..=8 {
            let start = u64::from(pid) + 9;
            data.processes.push(Process {
                pid,
                parent: 4,
                start: Ok(start),
                name: "utai-ui.exe".into(),
                image: Ok(format!("{}/electron/utai-ui.exe", data.root)),
            });
            data.answer.members.push(Member {
                pid,
                start,
                image: Some("utai-ui.exe".into()),
            });
        }
        Self(data)
    }

    fn failures(&self, minimum: usize) -> Vec<(&'static str, Status)> {
        let data = &self.0;
        let request = Request {
            engine: "utai-ui.exe",
            engine_minimum: minimum,
            ..data.request()
        };
        processes::judge(&data.processes, &data.processes, &data.answer, &request)
            .unwrap()
            .into_iter()
            .filter(|check| check.status != Status::Pass)
            .map(|check| (check.code, check.status))
            .collect()
    }
}

#[test]
fn electron_tree_counts_only_descendant_helpers() {
    let mut good = GoodB::new();
    assert!(good.failures(4).is_empty());
    assert_eq!(good.failures(5), [("PROCESS_TREE", Status::Finding)]);
    good.0.processes[4].parent = 99;
    assert_eq!(good.failures(4), [("PROCESS_TREE", Status::Finding)]);
}

#[test]
fn electron_unreadable_rows_follow_required_names() {
    for name in ["utai-ui.exe", "msedgewebview2.exe"] {
        let mut good = GoodB::new();
        good.0.processes.push(Process {
            pid: 9,
            parent: 99,
            start: Ok(18),
            name: name.into(),
            image: Err(CallError {
                call: "QueryFullProcessImageNameW",
                number: 5,
            }),
        });
        if name == "utai-ui.exe" {
            assert_eq!(
                good.failures(4),
                [("PROCESS_UNREADABLE", Status::CouldNotJudge)]
            );
        } else {
            assert!(good.failures(4).is_empty());
        }
    }
}

#[test]
fn list_selects_a_stable_child_of_the_root_guardian() {
    let mut data = GoodB::new().0;
    data.processes.reverse();
    let rows = &data.processes;
    let find = |before: &[Process], after: &[Process]| {
        processes::find_shell(before, after, &data.root, &data.base)
    };
    assert_eq!(find(rows, rows), Some(data.request().shell));
    let mut changed = rows.clone();
    changed[4].start = Ok(100);
    assert_eq!(find(rows, &changed), None);
    let mut changed = rows.clone();
    changed[7].start = Ok(100);
    assert_eq!(find(&changed, &changed), None);
    let mut changed = rows.clone();
    changed[7].image = Ok(format!("{}/other/UtaiEditor.exe", data.base));
    assert_eq!(find(&changed, &changed), None);
}
