// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(windows)]
#[path = "support/driver_cases.rs"]
mod driver_cases;

#[test]
fn real_page_finish_consumes_the_driver_and_is_idempotent() {
    use utai_drill_kit::{
        application::{Page, RealPage},
        driver::Driver,
    };
    let wait = Deadline::after("page finish", "driver exit", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &wait).unwrap();
    let mut driver = Driver::start(&folder.media, None, &wait).unwrap();
    driver.answer_margin = HANG;
    let mut page = RealPage::from_driver(driver);
    page.finish(&wait).unwrap();
    page.finish(&wait).unwrap();
}

#[test]
fn driver_window_commands_reject_an_element_from_another_process() {
    use serde_json::json;
    use utai_drill_kit::driver::{Driver, SCRIPT};
    let wait = Deadline::after("driver ownership", "window command answers", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &wait).unwrap();
    let begin = SCRIPT.find("function Fail-Driver").unwrap();
    let end = SCRIPT.find("function Control-Element").unwrap();
    let functions = SCRIPT[begin..end].replace(
        "[System.Windows.Automation.AutomationElement]::FromHandle",
        "[DrillElement]::FromHandle",
    );
    let fixture = r#"
class DrillCurrent { [int] $ProcessId = 42 }
class DrillElement {
    [DrillCurrent] $Current = [DrillCurrent]::new()
    static [DrillElement] FromHandle([IntPtr] $handle) { return [DrillElement]::new() }
}
"#;
    let protocol = r#"
$reader=[IO.StreamReader]::new([Console]::OpenStandardInput(),[Text.UTF8Encoding]::new($false))
$writer=[IO.StreamWriter]::new([Console]::OpenStandardOutput(),[Text.UTF8Encoding]::new($false))
$writer.AutoFlush=$true
while ($null -ne ($line=$reader.ReadLine())) {
    $request=ConvertFrom-Json $line
    try { $element=Window-Element $request; $answer=@{id=$request.id;ok=$true;data=@{owner=$element.Current.ProcessId}} }
    catch { $answer=@{id=$request.id;ok=$false;code=$_.Exception.Data['driverCode'];step=$_.Exception.Data['driverStep'];hresult=0} }
    $writer.WriteLine((ConvertTo-Json -Compress $answer))
}
"#;
    let mut driver = Driver::start_script(
        &folder.media,
        None,
        &wait,
        &format!("{fixture}\n{functions}\n{protocol}"),
    )
    .unwrap();
    driver.answer_margin = HANG;
    for command in ["read", "press", "set", "close"] {
        let limit = Duration::from_secs(10);
        assert_eq!(
            driver
                .request(command, json!({"pid":42,"window":"123"}), limit, &wait)
                .unwrap()
                .value["ok"],
            true
        );
        assert_eq!(
            driver
                .request(command, json!({"pid":43,"window":"123"}), limit, &wait)
                .unwrap()
                .value["code"],
            "notFound"
        );
    }
    assert_eq!(driver.end_input(&wait).unwrap(), 0);
}

#[test]
fn powershell_path_conversion_preserves_long_and_non_drive_paths() {
    use utai_drill_kit::driver::script_folder;
    let drive = format!("{}{}", 'C', ':');
    let short = format!(r"{drive}\drill");
    assert_eq!(
        script_folder(Path::new(&format!(r"\\?\{short}"))),
        PathBuf::from(&short)
    );
    assert_eq!(
        script_folder(Path::new(r"\\?\UNC\server\share\drill")),
        PathBuf::from(r"\\server\share\drill")
    );
    let volume = Path::new(r"\\?\Volume{fixture}\drill");
    assert_eq!(script_folder(volume), volume);
    let long = format!(r"\\?\{drive}\{}", "x".repeat(260));
    assert_eq!(script_folder(Path::new(&long)), PathBuf::from(long));
}

#[test]
fn driver_lifetime_outlasts_command_cap_in_a_run_folder() {
    use serde_json::json;
    use utai_drill_kit::driver::Driver;
    let overall = Deadline::after("driver lifetime", "late ping", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
    let mut driver = Driver::start(&folder.media, None, &overall).unwrap();
    driver.answer_margin = HANG;
    driver
        .command(
            "ping",
            json!({"text":"first"}),
            Duration::from_millis(100),
            &overall,
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        driver
            .command(
                "ping",
                json!({"text":"late"}),
                Duration::from_secs(1),
                &overall
            )
            .unwrap()
            .value["data"]["text"],
        "late"
    );
    driver.quit(&overall).unwrap();
}

#[test]
fn driver_lost_answers_end_the_process_and_refuse_later_commands() {
    use serde_json::json;
    use utai_drill_kit::driver::Driver;
    let overall = Deadline::after("driver lost", "answer", HANG);
    for script in [
        "Start-Sleep -Seconds 60",
        "[Console]::Out.WriteLine('unreadable'); Start-Sleep -Seconds 60",
    ] {
        let folder =
            RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
        let mut driver = Driver::start_script(&folder.media, None, &overall, script).unwrap();
        driver.answer_margin = HANG;
        // The deadline of the caller gives up the driver that says nothing. The other one may start as slowly as it likes.
        let caller = if script.contains("unreadable") {
            overall.clone()
        } else {
            overall.capped("driver lost", "answer", Duration::from_secs(1))
        };
        let error = driver
            .command(
                "ping",
                json!({"text":"first"}),
                Duration::from_secs(1),
                &caller,
            )
            .err()
            .unwrap();
        assert!(error.to_string().contains("lost"));
        assert!(error.to_string().contains("watchdog"));
        // The code of a driver that was ended. One that ends by itself has 0.
        assert_eq!(driver.end_input(&overall).unwrap(), 1);
        assert!(
            driver
                .command(
                    "ping",
                    json!({"text":"late"}),
                    Duration::from_secs(1),
                    &overall
                )
                .err()
                .unwrap()
                .to_string()
                .contains("lost")
        );
        let transcript = fs::read_to_string(folder.media.join("driver.transcript.jsonl")).unwrap();
        assert!(transcript.contains("\"kind\":\"lost\""));
        if script.contains("unreadable") {
            assert!(transcript.contains("unreadable"));
        }
    }
}

#[test]
fn driver_protocol_recovers_and_round_trips_utf8() {
    driver_cases::protocol();
}
#[test]
fn driver_end_of_stdin_exits_zero() {
    driver_cases::end_of_input();
}
#[test]
fn driver_missing_window_is_not_found() {
    driver_cases::missing_window();
}
#[test]
fn process_command_line_type_is_queryable_with_limited_access() {
    let wait = Deadline::after("command line query", "current creation-time identity", HANG);
    let start = utai_harness::client::hello(&wait)
        .unwrap()
        .process_start_time
        .parse()
        .unwrap();
    assert_eq!(
        utai_drill_kit::engine::process_type(std::process::id(), start)
            .unwrap_or_else(|error| panic!("{error}")),
        None
    );
}
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use utai_drill_kit::{
    Status,
    watch::{self, Watch},
};
use utai_harness::{
    Deadline, HANG,
    client::Client,
    members::{ExpectedProgram, HeldMembers},
    plan::Program,
    run::{PreparedRun, RunFolder, tests_parent},
    smoke, wav,
};
use utai_ipc::pipe::PipeSuffix;

fn profile() -> PathBuf {
    let executable = std::env::current_exe().unwrap();
    let folder = executable.parent().unwrap();
    if folder.file_name().is_some_and(|name| name == "out") {
        folder.ancestors().nth(4).unwrap().to_path_buf()
    } else {
        folder.parent().unwrap().to_path_buf()
    }
}
fn binary(name: &str) -> PathBuf {
    let path = profile().join(name);
    assert!(
        path.is_file(),
        "{name} is missing; run tools/ci/run_drill_kit.py --work WORK"
    );
    path
}

#[test]
fn real_core_audio_export_uses_the_task_temporary_rename() {
    let overall = Deadline::after("watched export", "real diagnostic export", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
    let source = folder.media.join("source.wav");
    let destination = folder.media.join("export");
    fs::create_dir(&destination).unwrap();
    let mut core = Program::new(binary("utai-core.exe"), "core", "core");
    core.ready_event = Some("core.started".into());
    let mut audio = Program::new(binary("audio.exe"), "audio", "audio");
    audio.ready_event = Some("audio.started".into());
    audio.args = vec!["--output".into(), "null".into()];
    let mut app = PreparedRun::new(
        folder,
        &binary("UtaiEditor.exe"),
        vec![core, audio],
        true,
        overall.clone(),
    )
    .unwrap()
    .start()
    .unwrap();
    let mut guardian =
        Client::connect(&app.folder.run, PipeSuffix::Guardian, "guardian", &overall).unwrap();
    let mut core = Client::connect(&app.folder.run, PipeSuffix::Core, "core", &overall).unwrap();
    smoke::wait_engine_running(&mut core, &overall).unwrap();
    let held = HeldMembers::capture(
        &mut guardian,
        &[
            ExpectedProgram::new("utai-core.exe", 1),
            ExpectedProgram::new("audio.exe", 1),
        ],
        &overall,
    )
    .unwrap();
    wav::fixture(&source, 96000, &overall).unwrap();
    let revision = smoke::new_project(&mut core, &source, 96000, &overall).unwrap();
    smoke::wait_loaded(&app, revision, &overall).unwrap();
    let mut watch = Watch::start(&destination).unwrap_or_else(|error| panic!("{error}"));
    let completed_capture =
        watch::CompletionCapture::attach(&mut core, &destination, &overall).unwrap();
    let task = smoke::start_export(&mut core, &destination.join("out.wav"), &overall).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    smoke::wait_export(&mut core, &task, 96000, &overall).unwrap();
    watch.evidence.at_completed = completed_capture.take(&task, None, &overall).unwrap().names;
    core.set_notice_observer(None, &overall).unwrap();
    while watch.poll(30).unwrap() {
        overall.check().unwrap();
    }
    watch.stop().unwrap();
    watch.evidence.at_end = Watch::snapshot(&destination).unwrap();
    assert_eq!(
        watch::judge(&watch.evidence, "out.wav", &task)
            .unwrap()
            .status,
        Status::Pass
    );
    let other = if task.starts_with("ffffffff") {
        "00000000-0000-0000-0000-000000000000"
    } else {
        "ffffffff-ffff-ffff-ffff-ffffffffffff"
    };
    assert_eq!(
        watch::judge(&watch.evidence, "out.wav", other)
            .unwrap()
            .status,
        Status::Finding
    );
    let core_pid = held
        .members
        .iter()
        .find(|member| member.image == "utai-core.exe")
        .unwrap()
        .pid;
    let audio_pid = held
        .members
        .iter()
        .find(|member| member.image == "audio.exe")
        .unwrap()
        .pid;
    let survivors = smoke::orderly_end(
        &mut app,
        &mut guardian,
        &mut core,
        &held,
        &smoke::expected_links(core_pid, audio_pid),
        &overall,
    )
    .unwrap();
    assert!(survivors.survivors.is_empty());
}

#[test]
fn independent_scan_finds_an_outside_child_and_proves_descendant_end() {
    use utai_drill_kit::processes::{self, Answer, Identity, Request, Required};
    use utai_harness::{
        end::{self, ManagedProcess},
        process::{PreparedStart, command_line, filtered_environment},
    };
    use utai_protocol::{methods::DiagJobMembersMethod, types::Empty};
    // Each step has the whole time against a hang, because they start four programs one after the other. The guardian and its
    // client, which end at the deadline of the run, have it four times.
    let step = |limit| Deadline::after("process scan", "copied diagnostic process tree", limit);
    let wait = || step(HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &wait()).unwrap();
    for name in ["UtaiEditor.exe", "test-child.exe"] {
        fs::copy(binary(name), folder.root.join(name)).unwrap();
    }
    let root = folder.root.clone();
    let mut child = Program::new(root.join("test-child.exe"), "test", "parent");
    child.connects = false;
    child.args = vec!["spawnGrandchild".into()];
    let mut app = PreparedRun::new(
        folder,
        &root.join("UtaiEditor.exe"),
        vec![child],
        true,
        step(4 * HANG),
    )
    .unwrap()
    .start()
    .unwrap();
    let mut guardian = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let required = vec![
        Required {
            name: "UtaiEditor.exe".into(),
            minimum: 1,
        },
        Required {
            name: "test-child.exe".into(),
            minimum: 2,
        },
    ];
    let root_text = root.to_str().unwrap();
    let limit = wait();
    loop {
        let snapshot = processes::snapshot().unwrap();
        let count = snapshot
            .iter()
            .filter(|process| {
                process.image.as_ref().is_ok_and(|image| {
                    processes::relative(image, root_text, root_text)
                        .unwrap()
                        .is_some()
                })
            })
            .count();
        if count >= 3 {
            break;
        }
        limit.pause().unwrap();
    }
    let held = HeldMembers::capture(
        &mut guardian,
        &[ExpectedProgram::new("test-child.exe", 2)],
        &wait(),
    )
    .unwrap();
    let starts = app.logs("guardian", &wait()).unwrap();
    let started = starts
        .iter()
        .find(|line| line.value["evt"] == "proc.started")
        .unwrap();
    let shell = Identity {
        pid: started.value["f"]["pid"].as_u64().unwrap() as u32,
        start: started.value["f"]["processStartTime"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap(),
    };
    let guardian_identity = Identity {
        pid: app.guardian.process().pid,
        start: app
            .guardian
            .process()
            .creation_time(&wait())
            .unwrap()
            .parse()
            .unwrap(),
    };
    let request = Request {
        root: root_text,
        base: root_text,
        guardian: guardian_identity,
        shell,
        required: &required,
        engine: "",
        engine_minimum: 0,
    };
    let before = processes::snapshot().unwrap();
    let answer = Answer::from_protocol(
        &guardian
            .call::<DiagJobMembersMethod>(&Empty {}, &wait())
            .unwrap()
            .value,
    )
    .unwrap();
    let after = processes::snapshot().unwrap();
    let bad: Vec<_> = processes::judge(&before, &after, &answer, &request)
        .unwrap()
        .into_iter()
        .filter(|check| check.status != Status::Pass)
        .collect();
    assert!(bad.is_empty(), "{bad:#?}");
    let program = root.join("test-child.exe");
    let args = vec!["idle".into()];
    let prepared = PreparedStart {
        command_line: command_line(program.as_os_str(), &args),
        program,
        args,
        environment: filtered_environment(std::env::vars_os(), false),
        current_dir: root.clone(),
        stdout: fs::File::create(root.join("outside.stdout")).unwrap(),
        stderr: fs::File::create(root.join("outside.stderr")).unwrap(),
    };
    let outside = ManagedProcess::watch(prepared.spawn(&wait()).unwrap(), &wait()).unwrap();
    let before = processes::snapshot().unwrap();
    let answer = Answer::from_protocol(
        &guardian
            .call::<DiagJobMembersMethod>(&Empty {}, &wait())
            .unwrap()
            .value,
    )
    .unwrap();
    let after = processes::snapshot().unwrap();
    let checks = processes::judge(&before, &after, &answer, &request).unwrap();
    let bad: Vec<_> = checks
        .iter()
        .filter(|check| check.status != Status::Pass)
        .map(|check| check.code)
        .collect();
    assert_eq!(bad, ["PROCESS_OUTSIDE_JOB"]);
    let report = end::guardian_and_members(&mut app, &held, &wait()).unwrap();
    assert!(report.survivors.is_empty());
    let scan_wait = Deadline::after(
        "scan",
        "outside child still present",
        Duration::from_millis(50),
    );
    let remaining =
        processes::scan_until_empty(root_text, root_text, &required, &scan_wait).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].pid, outside.process().pid);
    assert_eq!(
        processes::judge_end(&before, &remaining, &request)
            .unwrap()
            .status,
        Status::Finding
    );
    end::through_handle(outside.process(), 0, &wait()).unwrap();
    let scan_wait = Deadline::after("scan", "empty after outside child end", HANG);
    let remaining =
        processes::scan_until_empty(root_text, root_text, &required, &scan_wait).unwrap();
    assert!(remaining.is_empty());
    assert_eq!(
        processes::judge_end(&before, &remaining, &request)
            .unwrap()
            .status,
        Status::Pass
    );
}

#[test]
fn explicit_handle_launcher_preserves_environment_streams_and_end() {
    use utai_drill_kit::launch;
    use utai_harness::end;
    let overall = Deadline::after("alternate launcher", "real guardian and child", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
    let guardian = folder.root.join("guardian space.exe");
    fs::copy(binary("UtaiEditor.exe"), &guardian).unwrap();
    let mut env = Program::new(binary("test-child.exe"), "test", "env");
    env.connects = false;
    env.args = vec!["printEnv".into()];
    env.environment
        .insert("DRILL_VALUE".into(), "spaces \"quotes\" \u{4e2d}".into());
    let mut idle = Program::new(binary("test-child.exe"), "test", "idle");
    idle.args = vec!["connect".into()];
    let mut prepared =
        PreparedRun::new(folder, &guardian, vec![env, idle], true, overall.clone()).unwrap();
    prepared
        .start
        .environment
        .retain(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case("SystemRoot"));
    prepared
        .start
        .environment
        .push(("UTAI_DIAG".into(), "1".into()));
    let mut query = None;
    let mut app = prepared
        .start_with(|start| {
            let started = launch::prepared(start, None, &overall)?;
            query = Some(started.query);
            Ok(started.process)
        })
        .unwrap();
    assert!(launch::private_bytes(query.as_ref().unwrap(), &overall).unwrap() > 0);
    app.wait_event(
        "guardian",
        "proc.ended",
        |line| line["f"]["instance"] == "env" && line["f"]["exitCode"] == "0x00000000",
        &overall,
    )
    .unwrap();
    let paths = utai_harness::logs::numbered(
        &app.folder.root.join("logs"),
        &format!("env.{}.stdio.", utai_harness::logs::run8(&app.folder.run)),
        ".log",
        &overall,
    )
    .unwrap();
    let text = paths
        .iter()
        .map(|path| fs::read_to_string(path).unwrap())
        .collect::<String>();
    assert!(text.contains("DRILL_VALUE=spaces \"quotes\" \u{4e2d}"));
    let mut client =
        Client::connect(&app.folder.run, PipeSuffix::Guardian, "guardian", &overall).unwrap();
    let held = HeldMembers::capture(
        &mut client,
        &[ExpectedProgram::new("test-child.exe", 1)],
        &overall,
    )
    .unwrap();
    assert!(
        end::guardian_and_members(&mut app, &held, &overall)
            .unwrap()
            .survivors
            .is_empty()
    );
}

/// With the evidence of real crashes, each check passes as the matrix expects them and fails alone as soon as one
/// expectation of its own is wrong.
#[test]
fn each_check_of_the_crash_matrix_fails_when_its_expectation_is_wrong() {
    use utai_drill_kit::matrix::{
        cells::{CELLS, GUARDIAN, Leaves},
        drive::{self, Place},
        judge::{Expected, judge},
        new_folder,
    };
    let parent = fs::canonicalize(tests_parent(env!("CARGO_TARGET_TMPDIR"))).unwrap();
    let folder = new_folder(&parent).unwrap();
    binary("UtaiEditor.exe");
    binary("test-child.exe");
    let place = Place {
        folder: &folder,
        programs: &profile(),
        slower: 4,
    };
    type Wrong = fn(&mut Expected);
    // The last start of each cell is the one that is judged.
    let cells: [(&str, &[(&str, Wrong)]); 4] = [
        (
            "accessViolation",
            &[
                ("CELL_ENDED", |expected| expected.within = Duration::ZERO),
                ("CELL_WINDOW", |expected| expected.windows = 1),
                ("CELL_TRIGGER", |expected| {
                    expected.says = Some("accessViolation --thread");
                }),
                ("CELL_EXIT", |expected| {
                    expected.ends[0].1.exit = 0xC000_0374
                }),
                ("CELL_EXIT", |expected| expected.guardian = 1),
                ("CELL_CLASS", |expected| {
                    expected.ends[0].1.class = "errorExit"
                }),
                ("CELL_CLASS", |expected| expected.ends[0].1.name = "unknown"),
                ("CELL_DUMP", |expected| {
                    if let Leaves::Dumps { code, .. } = &mut expected.ends[0].1.leaves {
                        *code = 0xC000_0374;
                    }
                }),
                ("CELL_DUMP", |expected| {
                    if let Leaves::Dumps { count, .. } = &mut expected.ends[0].1.leaves {
                        *count = 2;
                    }
                }),
                ("CELL_RECORD", |expected| {
                    if let Leaves::Dumps { trigger, .. } = &mut expected.ends[0].1.leaves {
                        *trigger = "panicHook";
                    }
                }),
                ("CELL_CAPTURE", |expected| {
                    expected.captures = vec![(GUARDIAN, true)]
                }),
            ],
        ),
        (
            "noClient",
            &[("CELL_RECORD", |expected| {
                expected.ends[0].1.leaves = Leaves::Reason("noChannel");
            })],
        ),
        (
            "guardianEnded",
            &[("CELL_LEFT", |expected| {
                expected.finished = Some("crash.folderTrimmed");
            })],
        ),
        (
            "hang",
            &[("CELL_NEWS", |expected| {
                // As if the next process had not ended in order.
                expected.news.as_mut().unwrap().guardian.pop();
            })],
        ),
    ];
    let (mut codes, mut can_fail) = (Vec::new(), Vec::new());
    for (number, (name, wrong)) in cells.into_iter().enumerate() {
        let cell = CELLS.iter().find(|cell| cell.name == name).unwrap();
        let (_, seen) = drive::cell(&place, cell, 1, number + 1);
        let evidence = seen.last().unwrap().as_ref().unwrap();
        let mut expected = cell.expected().pop().unwrap();
        expected.within *= place.slower;
        for check in judge(&expected, evidence) {
            assert_eq!(
                check.status,
                Status::Pass,
                "{name} {}: {}",
                check.code,
                check.detail
            );
            codes.push(check.code);
        }
        for (code, change) in wrong {
            let mut expected = expected.clone();
            change(&mut expected);
            let failed: Vec<_> = judge(&expected, evidence)
                .into_iter()
                .filter(|check| check.status != Status::Pass)
                .map(|check| (check.code, check.status))
                .collect();
            assert_eq!(failed, [(*code, Status::Finding)], "{name}");
            can_fail.push(*code);
        }
    }
    codes.retain(|code| !can_fail.contains(code));
    assert!(
        codes.is_empty(),
        "nothing shows that these can fail: {codes:?}"
    );
}

/// It does not show that the start address works in an engine: this child has no Control Flow Guard.
#[test]
fn only_the_process_with_the_given_start_is_crashed() {
    use utai_drill_kit::{crash::crash, processes::Identity};
    use utai_harness::{
        end::ManagedProcess,
        process::{PreparedStart, command_line, filtered_environment},
    };
    // The child sets the same mode itself. Here it stays for the whole test program and every child of its tests, so it
    // is never set back; no test of the kit or the harness reads it.
    // SAFETY: The call has no conditions.
    unsafe { windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode(0x8003) };
    let wait = Deadline::after(
        "crash one child",
        "its end with the code of the crash",
        HANG,
    );
    let run = utai_ipc::RunId::generate().unwrap();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("crash-child-{run}"));
    fs::create_dir(&folder).unwrap();
    let program = binary("test-child.exe");
    let args = vec!["idle".into()];
    let started = PreparedStart {
        command_line: command_line(program.as_os_str(), &args),
        program,
        args,
        environment: filtered_environment(std::env::vars_os(), false),
        current_dir: folder.clone(),
        stdout: fs::File::create(folder.join("stdout.log")).unwrap(),
        stderr: fs::File::create(folder.join("stderr.log")).unwrap(),
    }
    .spawn(&wait)
    .unwrap();
    let child = ManagedProcess::watch(started, &wait).unwrap();
    // From this line on the child has its error mode.
    while !fs::read_to_string(folder.join("stderr.log"))
        .unwrap()
        .contains("idle ready")
    {
        wait.pause().unwrap();
    }
    let pid = child.process().pid;
    let start = child
        .process()
        .creation_time(&wait)
        .unwrap()
        .parse()
        .unwrap();
    let refused = crash(Identity {
        pid,
        start: start + 1,
    })
    .unwrap_err();
    assert!(
        refused.to_string().contains("same creation time"),
        "{refused}"
    );
    assert_eq!(child.process().exit_code(&wait).unwrap(), None);
    assert_ne!(crash(Identity { pid, start }).unwrap(), 0);
    assert_eq!(child.process().wait(&wait).unwrap(), 0xC000_0005);
    fs::remove_dir_all(folder).unwrap();
}

/// The folder of a run, for the test program that stands in for the kit.
const KIT_FOLDER: &str = "DRILL_KIT_FOLDER";

/// Nothing else ends a clock writer: it does not notice the end of the kit, whose cleanup may never have run.
#[test]
fn a_clock_writer_ends_with_a_kit_that_ends_without_a_cleanup() {
    use std::{
        io::{BufRead, BufReader},
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    use utai_drill_kit::processes;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    let wait = Deadline::after("writer of a kit", "its end", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &wait).unwrap();
    let mut kit = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_kit_with_a_clock_writer"])
        .args(["--ignored", "--nocapture"])
        .env(KIT_FOLDER, &folder.media)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // The output ends with the kit, so this does not wait for ever: the kit has a deadline of its own.
    let writer = BufReader::new(kit.stdout.take().unwrap())
        .lines()
        .find_map(|line| line.unwrap().split_once("writer ")?.1.parse::<u32>().ok())
        .expect("the kit has a writer");
    let found = |start: Option<u64>| {
        let processes = processes::snapshot().unwrap_or_else(|error| panic!("{error}"));
        let writer = processes.into_iter().find(|process| process.pid == writer);
        let writer = writer.filter(|process| process.name == "test-child.exe")?;
        let of = writer.start.ok()?;
        start.is_none_or(|start| start == of).then_some(of)
    };
    let start = found(None).expect("the writer runs");
    drop(kit.stdin.take());
    while kit.try_wait().unwrap().is_none() {
        wait.pause().unwrap();
    }
    while found(Some(start)).is_some() {
        wait.pause().unwrap();
    }
}

/// Holds a writer until its input ends, and then ends without giving it back.
#[test]
#[ignore = "the program of the test above, which starts it"]
fn a_kit_with_a_clock_writer() {
    use utai_drill_kit::clock::writer::{Kind, Writer};
    let folder = PathBuf::from(std::env::var_os(KIT_FOLDER).unwrap());
    let wait = Deadline::after("writer", "its first record", HANG);
    let run = utai_ipc::RunId::generate().unwrap();
    let child = binary("test-child.exe");
    let kind = Kind::Paced { epoch: 3 };
    let mut writer = Writer::start(&child, run.as_str(), kind, None, &folder, &wait).unwrap();
    let course = writer.course.unwrap();
    assert!(course.start > 0 && course.frequency > 0 && course.rate == 48_000);
    // No handle of the writer has this value: ERROR_INVALID_HANDLE.
    assert_eq!(writer.map("1", &wait).unwrap(), Some(6));
    println!("writer {}", writer.pid());
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    // No destructor of this function runs.
    std::process::exit(0);
}

fn rehearsal(
    mode: utai_drill_kit::application::Mode,
    ignore_stop: bool,
    wrong_export: bool,
    leave_guardian: bool,
) -> utai_drill_kit::application::Outcome {
    rehearsal_with_capture(
        mode,
        ignore_stop,
        wrong_export,
        leave_guardian,
        "null",
        &mut utai_drill_kit::application::MadeUpCapture::default(),
    )
}
fn rehearsal_with_capture(
    mode: utai_drill_kit::application::Mode,
    ignore_stop: bool,
    wrong_export: bool,
    leave_guardian: bool,
    output: &str,
    capture: &mut dyn utai_drill_kit::application::Capture,
) -> utai_drill_kit::application::Outcome {
    rehearsal_with_fault(
        mode,
        ignore_stop,
        wrong_export,
        leave_guardian,
        output,
        capture,
        "",
    )
}
fn rehearsal_with_fault(
    mode: utai_drill_kit::application::Mode,
    ignore_stop: bool,
    wrong_export: bool,
    leave_guardian: bool,
    output: &str,
    capture: &mut dyn utai_drill_kit::application::Capture,
    fault: &str,
) -> utai_drill_kit::application::Outcome {
    use utai_drill_kit::application::{self, Options, ShellDescription, TestPage};
    let wait = Deadline::after("rehearsal setup", "copied real programs", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &wait).unwrap();
    for name in [
        "UtaiEditor.exe",
        "utai-core.exe",
        "audio.exe",
        "test-child.exe",
    ] {
        fs::copy(binary(name), folder.root.join(name)).unwrap();
    }
    let root = folder.root.clone();
    let mut description = ShellDescription::rehearsal();
    if fault == "not ready" {
        description.ready = true;
    }
    let options = Options {
        mode,
        output: output.into(),
        guardian: root.join("UtaiEditor.exe"),
        core: root.join("utai-core.exe"),
        audio: root.join("audio.exe"),
        shell: root.join("test-child.exe"),
        description,
        leave_guardian,
    };
    let mut page = TestPage::with_faults(ignore_stop, wrong_export);
    page.fail_finish = fault == "extra finding";
    page.missing_transport = fault == "missing reading";
    page.fail_play = fault == "page failure";
    page.fail_open = fault == "open failure";
    page.block_final_evidence = fault == "evidence write";
    let outcome = application::execute(folder, options, &mut page, Some(capture))
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(
        !outcome.result.to_string().contains(root.to_str().unwrap()),
        "result holds an absolute local path"
    );
    outcome
}

#[test]
fn early_stopped_recording_preserves_rehearsal_checks_and_exits_four() {
    use utai_drill_kit::application::{MadeUpCapture, Mode};
    let mut capture = MadeUpCapture {
        stopped_early: true,
        ..MadeUpCapture::default()
    };
    let outcome = rehearsal_with_capture(Mode::Plain, false, false, false, "null", &mut capture);
    assert_eq!(outcome.exit_code, 4, "{}", outcome.result);
    assert_eq!(outcome.result["findings"], serde_json::json!([]));
    assert!(
        outcome.result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["code"] == "SOUND_RECORDER_EARLY")
    );
    assert!(outcome.media.join("recording/recording.json").is_file());
}

#[test]
fn recording_errors_do_not_escape_the_start_or_skip_cleanup() {
    use utai_drill_kit::application::{Capture, MadeUpCapture, Mode};
    struct Broken(bool);
    impl Capture for Broken {
        fn finish(
            &mut self,
            moments: &[utai_drill_kit::sound::Moments],
            frequency: u64,
            wait: &Deadline,
        ) -> utai_harness::Result<utai_drill_kit::sound::Recording> {
            if self.0 {
                return Err(wait.fail("collector ended without sending a recording"));
            }
            let mut recording = MadeUpCapture::default().finish(moments, frequency, wait)?;
            recording.rate = 0;
            recording.frequency = 0;
            Ok(recording)
        }
    }
    for missing in [true, false] {
        let outcome = rehearsal_with_capture(
            Mode::Plain,
            false,
            false,
            false,
            "null",
            &mut Broken(missing),
        );
        assert_eq!(outcome.exit_code, 4, "{}", outcome.result);
        assert!(outcome.root_empty);
        assert_eq!(outcome.result["findings"], serde_json::json!([]));
        let codes: Vec<_> = outcome.result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|check| check["code"].as_str().unwrap())
            .collect();
        if missing {
            assert!(codes.contains(&"SOUND_RECORDER_EARLY"));
        } else {
            assert!(codes.contains(&"SOUND_RECORDING_WRITE"));
            assert!(codes.contains(&"SOUND_ENDPOINT"));
        }
    }
}
#[test]
fn plain_rehearsal_with_real_programs_has_only_missing_sound_evidence() {
    use utai_drill_kit::{
        application::{Capture, MadeUpCapture, Mode},
        sound,
    };
    let outcome = rehearsal(Mode::Plain, false, false, false);
    assert_eq!(outcome.exit_code, 4, "{}", outcome.result);
    assert_eq!(outcome.result["findings"], serde_json::json!([]));
    for check in outcome.result["checks"].as_array().unwrap() {
        if check["result"] == "could not judge" {
            assert!(
                check["code"].as_str().unwrap().starts_with("SOUND_"),
                "{check}"
            );
        }
    }
    assert!(
        outcome.result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |check| check["code"].as_str().unwrap().starts_with("SOUND_FIRST")
                    && check["numbers"]["streamSnapshotSeconds"]
                        .as_f64()
                        .is_some_and(|seconds| seconds > 0.0)
            )
    );
    let moments: Vec<_> = outcome.result["moments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| sound::Moments {
            press: value["pressQpc"].as_str().unwrap().parse().unwrap(),
            playing: value["playingQpc"].as_str().unwrap().parse().unwrap(),
            stopped: value["stoppedQpc"].as_str().unwrap().parse().unwrap(),
        })
        .collect();
    let wait = Deadline::after("counterfactual sound", "device evidence", HANG);
    let frequency = utai_harness::client::hello(&wait).unwrap().qpc_frequency as u64;
    let stream = vec![
        serde_json::json!({"evt":"stream.open","f":{"endpointId":"fixture-endpoint","sampleRateHz":48000,"channels":2,"bufferFrames":512,"periodFrames":512,"fillTargetFrames":512,"serial":1,"openMs":0,"defaultPeriodHns":100000,"minimumPeriodHns":30000,"streamLatencyHns":0,"spatialMaxDynamicObjects":0,"effects":[]}}),
    ];
    let mut capture = MadeUpCapture::default();
    let recording = capture.finish(&moments, frequency, &wait).unwrap();
    assert!(
        sound::judge(&recording, &stream, moments[1])
            .unwrap()
            .iter()
            .all(|check| check.status == Status::Pass)
    );
    capture.long_tail = true;
    let recording = capture.finish(&moments, frequency, &wait).unwrap();
    let checks = sound::judge(&recording, &stream, moments[1]).unwrap();
    assert_eq!(
        checks
            .iter()
            .filter(|check| check.status != Status::Pass)
            .map(|check| check.code)
            .collect::<Vec<_>>(),
        ["SOUND_TAIL"]
    );
    println!(
        "plain rehearsal: exit 4; no finding; sound evidence missing; counterfactual device passes; long tail found"
    );
}
#[test]
fn tapped_rehearsal_with_real_programs_has_only_missing_sound_evidence() {
    let outcome = rehearsal(
        utai_drill_kit::application::Mode::Tapped,
        false,
        false,
        false,
    );
    assert_eq!(outcome.exit_code, 4, "{}", outcome.result);
    assert_eq!(outcome.result["findings"], serde_json::json!([]));
    println!(
        "tapped rehearsal: exit 4; no finding; sound evidence missing; tap, export, watch and headless links pass"
    );
}
#[test]
fn rehearsal_that_ignores_stop_is_red() {
    let outcome = rehearsal(utai_drill_kit::application::Mode::Plain, true, false, false);
    assert!(
        !outcome.result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["code"] == "GUARDIAN_LEFT_ALIVE")
    );
    assert!(
        !outcome.result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "GUARDIAN_LEFT_ALIVE")
    );
    assert_eq!(outcome.exit_code, 1);
    assert!(
        outcome.result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "STEP_FAILED")
    );
}
#[test]
fn rehearsal_that_exports_to_another_path_is_red() {
    let outcome = rehearsal(
        utai_drill_kit::application::Mode::Tapped,
        false,
        true,
        false,
    );
    assert_eq!(outcome.exit_code, 1);
    let codes: Vec<_> = outcome.result["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["code"].as_str().unwrap())
        .collect();
    assert!(
        codes.contains(&"EXPORT_OTHER_NAME") && codes.contains(&"EXPORT_WAV"),
        "{codes:?}"
    );
    assert!(!codes.contains(&"STEP_FAILED"));
}
#[test]
fn rehearsal_that_leaves_guardian_alive_is_red_then_cleans_its_handle() {
    let outcome = rehearsal(utai_drill_kit::application::Mode::Plain, false, false, true);
    assert_eq!(outcome.exit_code, 1);
    assert!(outcome.root_empty);
    assert!(
        outcome.result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["code"] == "GUARDIAN_LEFT_ALIVE" && check["result"] == "finding")
    );
}

#[test]
fn complete_saved_rehearsal_folder_judges_shell_lines_and_five_leaking_ends() {
    use serde_json::{Value, json};
    use std::{collections::BTreeMap, io::Write};
    use utai_drill_kit::{
        app_judge,
        page_links::{self, PageExpected},
        watch,
    };
    use utai_harness::{
        audit,
        logs::{self, Completion, Line},
        verdict::{Context, Pair},
    };
    let outcome = rehearsal(
        utai_drill_kit::application::Mode::Tapped,
        false,
        false,
        false,
    );
    assert_eq!(outcome.exit_code, 4);
    let root = outcome.media.parent().unwrap();
    let run = utai_ipc::RunId::parse(outcome.result["runId"].as_str().unwrap()).unwrap();
    let wait = Deadline::after("saved folder", "all common judgements", HANG);
    let guardian = logs::read(
        &root.join("logs"),
        "guardian",
        &run,
        Completion::EndedExternally,
        &wait,
    )
    .unwrap();
    let pid = |instance: &str| {
        guardian
            .iter()
            .find(|line| {
                line.value["evt"] == "proc.started" && line.value["f"]["instance"] == instance
            })
            .unwrap()
            .value["f"]["pid"]
            .as_u64()
            .unwrap() as u32
    };
    let (core, audio, shell) = (pid("core"), pid("audio"), pid("shell"));
    let table = page_links::table();
    let stats = |pair: Pair| {
        let methods: BTreeMap<_, _> = table[&pair]
            .methods
            .keys()
            .map(|method| {
                (
                    method.clone(),
                    json!({"msgsIn":1,"bytesIn":80,"msgsOut":1,"bytesOut":70,"maxBytes":80}),
                )
            })
            .collect();
        json!({"sinceQpc":1,"byMethod":methods})
    };
    let core_shell = json!({"peer":"shell","peerPid":shell,"stats":stats(Pair::new("core","shell")),"uncountedFrames":0,"uncountedBytes":0,"unsentFrames":0,"inboundWaits":0,"discardedEvents":0,"panickedThreads":0});
    let make = |role: &str, event: &str, fields: Value| json!({"t":"2026-01-01T00:00:01.000+00:00","lvl":"info","role":role,"pid":if role=="shell"{shell}else{core},"tid":1,"run":run.as_str(),"evt":event,"msg":"Saved fixture event.","f":fields});
    let core_file = logs::numbered(
        &root.join("logs"),
        &format!("core.{}.", logs::run8(&run)),
        ".jsonl",
        &wait,
    )
    .unwrap()
    .pop()
    .unwrap();
    writeln!(
        fs::OpenOptions::new().append(true).open(core_file).unwrap(),
        "{}",
        make("core", "link.stats", core_shell)
    )
    .unwrap();
    let shell_lines = vec![
        make("shell", "shell.policies", json!({"policies":[]})),
        make(
            "shell",
            "shell.pinCheck",
            json!({"engine":"webview2","loadedVersion":"158.0.4370.61","bundledVersion":"158.0.4370.61","loadedModulePaths":[root.join("app").join(env!("CARGO_PKG_VERSION")).join("webview2/EmbeddedBrowserWebView.dll")],"crashDumpFolder":root.join("dumps"),"userDataFolder":root.join("webview/158"),"expectedUserDataFolder":root.join("webview/158"),"policies":[],"ok":true}),
        ),
        make(
            "shell",
            "window.opened",
            json!({"window":"main","kind":"main","engine":1}),
        ),
        make(
            "shell",
            "window.closed",
            json!({"window":"main","stats":stats(Pair::new("shell","page")),"missedNotifications":0}),
        ),
        make(
            "shell",
            "link.stats",
            json!({"peer":"core","peerPid":core,"generation":1,"stats":stats(Pair::new("core","shell")),"uncountedFrames":0,"uncountedBytes":0,"unsentFrames":0,"inboundWaits":0,"discardedEvents":0,"panickedThreads":0}),
        ),
    ];
    let mut shell_file = fs::File::create_new(
        root.join("logs")
            .join(format!("shell.{}.0.jsonl", logs::run8(&run))),
    )
    .unwrap();
    for line in shell_lines {
        writeln!(shell_file, "{line}").unwrap();
    }
    drop(shell_file);
    let mut lines = Vec::new();
    for name in ["guardian", "core", "audio", "shell"] {
        lines.extend(
            logs::read(
                &root.join("logs"),
                name,
                &run,
                Completion::EndedExternally,
                &wait,
            )
            .unwrap(),
        );
    }
    let streams = vec![
        audit::guardian_stream(root, "stdout", &run, &wait).unwrap(),
        audit::guardian_stream(root, "stderr", &run, &wait).unwrap(),
        audit::child_stream(root, "core", &run, audit::StreamPolicy::Empty, &wait).unwrap(),
        audit::child_stream(root, "audio", &run, audit::StreamPolicy::Empty, &wait).unwrap(),
        audit::child_stream(root, "shell", &run, audit::StreamPolicy::Shell, &wait).unwrap(),
    ];
    let source = wav::Wav::read(&outcome.media.join("source.wav"), &wait).unwrap();
    let tap = wav::Wav::read(&outcome.media.join("tap.wav"), &wait).unwrap();
    let export = wav::Wav::read(&outcome.media.join("export/export.wav"), &wait).unwrap();
    wav::compare_tap(
        &source,
        &tap,
        &[wav::Part {
            source_frame: 0,
            minimum_frames: 96000,
        }],
        &wait,
    )
    .unwrap();
    wav::compare_export(&source, &export, &wait).unwrap();
    let evidence: Value =
        serde_json::from_str(&fs::read_to_string(outcome.media.join("watch.json")).unwrap())
            .unwrap();
    let events = evidence["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| watch::Event {
            action: match event["action"].as_str().unwrap() {
                "Added" => watch::Action::Added,
                "Removed" => watch::Action::Removed,
                "Modified" => watch::Action::Modified,
                "RenamedFrom" => watch::Action::RenamedFrom,
                "RenamedTo" => watch::Action::RenamedTo,
                _ => panic!("bad saved action"),
            },
            name: event["name"].as_str().unwrap().into(),
        })
        .collect();
    let names = |field: &str| {
        evidence[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().into())
            .collect()
    };
    assert_eq!(
        watch::judge(
            &watch::Evidence {
                ready_before_press: true,
                overflow: false,
                events,
                at_completed: names("atCompleted"),
                at_end: names("atEnd")
            },
            "export.wav",
            evidence["task"].as_str().unwrap()
        )
        .unwrap()
        .status,
        Status::Pass
    );
    let expected = page_links::expected_process_links(core, audio, shell, std::process::id());
    let pages = vec![PageExpected::new(
        "main",
        1,
        1,
        &[
            "shell.qpcSync",
            "transport.command",
            "transport.stateChanged",
            "export.start",
            "task.updated",
        ],
    )];
    let context = Context {
        tap_frames: tap.frames() as u64,
        path_json_bytes: smoke::path_json_bytes(&smoke::Media {
            source: outcome.media.join("source.wav"),
            tap: outcome.media.join("tap.wav"),
            export: outcome.media.join("export/export.wav"),
        }),
        members: 10,
    };
    let assess = |lines: &[Line]| {
        let process_logs: Vec<_> = [
            ("guardian", "guardian.started"),
            ("core", "core.started"),
            ("audio", "audio.started"),
            ("shell", "shell.policies"),
        ]
        .into_iter()
        .map(|(name, event)| {
            audit::process_log(
                root,
                name,
                event,
                &run,
                lines
                    .iter()
                    .filter(|line| line.value["role"] == name)
                    .cloned()
                    .collect(),
                &wait,
            )
            .unwrap()
        })
        .collect();
        let logs = app_judge::logs(
            lines,
            &process_logs,
            &streams,
            root.to_str().unwrap(),
            env!("CARGO_PKG_VERSION"),
            i64::MAX,
            utai_drill_kit::application::ShellDescription::tauri()
                .engine
                .as_ref(),
        );
        let mut codes: Vec<_> = logs
            .findings
            .into_iter()
            .map(|finding| finding.code)
            .collect();
        codes.extend(
            logs.checks
                .iter()
                .filter(|check| check.status != Status::Pass)
                .map(|check| check.code.into()),
        );
        let bytes = page_links::judge(lines, &expected, &pages, &context, &wait)
            .unwrap()
            .0;
        codes.extend(bytes.findings.into_iter().map(|finding| finding.code));
        codes
    };
    assert_eq!(assess(&lines), Vec::<String>::new());
    let mut leaking = lines.clone();
    for (link, end, method) in page_links::CONTROL {
        let source = leaking
            .iter_mut()
            .find(|line| {
                if *link == "page<->shell" {
                    line.value["evt"] == "window.closed"
                } else {
                    line.value["role"] == *end
                        && line.value["evt"] == "link.stats"
                        && Pair::new(end, line.value["f"]["peer"].as_str().unwrap()).name() == *link
                }
            })
            .unwrap();
        source.value["f"]["stats"]["byMethod"][method]["maxBytes"] = json!(20000);
    }
    leaking
        .iter_mut()
        .find(|line| line.value["evt"] == "audio.started")
        .unwrap()
        .value["f"]["leakSamples"] = json!(true);
    let control = page_links::judge(&leaking, &expected, &pages, &context, &wait)
        .unwrap()
        .0
        .findings;
    assert_eq!(control.len(), 5);
    assert_eq!(
        page_links::assess_control(&control, true).status,
        Status::Pass
    );
    for case in [
        "pin false",
        "module elsewhere",
        "ui audio",
        "early shell",
        "no closed",
        "peer pid",
        "core lost",
    ] {
        let mut changed = lines.clone();
        let expected_code = match case {
            "pin false" => {
                changed
                    .iter_mut()
                    .find(|line| line.value["evt"] == "shell.pinCheck")
                    .unwrap()
                    .value["f"]["ok"] = json!(false);
                "SHELL_PIN_OK"
            }
            "module elsewhere" => {
                changed
                    .iter_mut()
                    .find(|line| line.value["evt"] == "shell.pinCheck")
                    .unwrap()
                    .value["f"]["loadedModulePaths"] = json!([root.join("elsewhere/module.dll")]);
                "SHELL_PIN_PATHS"
            }
            "ui audio" | "core lost" => {
                let event = if case == "ui audio" {
                    "shell.uiAudioEmitted"
                } else {
                    "core.lost"
                };
                changed.push(Line {
                    file: "shell.control.jsonl".into(),
                    number: 1,
                    value: make("shell", event, json!({})),
                });
                if case == "ui audio" {
                    "SHELL_UI_AUDIO"
                } else {
                    "SHELL_LINK_LOSS"
                }
            }
            "early shell" => {
                let at = changed
                    .iter()
                    .position(|line| {
                        line.value["evt"] == "proc.ready" && line.value["f"]["instance"] == "audio"
                    })
                    .unwrap();
                let line = changed.remove(at);
                let at = changed
                    .iter()
                    .position(|line| {
                        line.value["evt"] == "proc.started"
                            && line.value["f"]["instance"] == "shell"
                    })
                    .unwrap();
                changed.insert(at + 1, line);
                "START_ORDER"
            }
            "no closed" => {
                changed.retain(|line| line.value["evt"] != "window.closed");
                "LINK_MISSING"
            }
            "peer pid" => {
                changed
                    .iter_mut()
                    .find(|line| {
                        line.value["role"] == "core"
                            && line.value["evt"] == "link.stats"
                            && line.value["f"]["peer"] == "shell"
                    })
                    .unwrap()
                    .value["f"]["peerPid"] = json!(99);
                "LINK_MISSING"
            }
            _ => unreachable!(),
        };
        assert_eq!(assess(&changed), [expected_code], "{case}");
    }
}

#[test]
fn planned_child_ending_before_readiness_is_an_application_finding() {
    use utai_drill_kit::application::{MadeUpCapture, Mode};
    let outcome = rehearsal_with_fault(
        Mode::Plain,
        false,
        false,
        false,
        "null",
        &mut MadeUpCapture::default(),
        "not ready",
    );
    assert_eq!(outcome.exit_code, 1, "{}", outcome.result);
    assert!(outcome.root_empty);
    let check = outcome.result["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|check| check["code"] == "APP_NOT_READY")
        .unwrap();
    assert_eq!(check["numbers"]["child"], "shell");
    assert!(check["numbers"]["ended"]["line"].as_u64().unwrap() > 0);
    assert!(outcome.media.join("startup-failure.json").is_file());
}
#[test]
fn evidence_write_failure_keeps_prior_checks_and_final_result() {
    use utai_drill_kit::application::{MadeUpCapture, Mode};
    let outcome = rehearsal_with_fault(
        Mode::Plain,
        false,
        false,
        false,
        "null",
        &mut MadeUpCapture::default(),
        "evidence write",
    );
    assert_eq!(outcome.exit_code, 1, "{}", outcome.result);
    assert!(outcome.root_empty);
    assert!(
        outcome.result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["code"] == "PAGE_PLAYING" && check["result"] == "pass"),
        "{}",
        outcome.result
    );
    assert!(
        outcome.result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["code"] == "PROCESS_EVIDENCE")
    );
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(outcome.media.join("result.json")).unwrap())
            .unwrap();
    let expected: serde_json::Value = serde_json::from_str(&outcome.result.to_string()).unwrap();
    assert_eq!(saved, expected);
}
#[test]
fn test_page_play_failures_keep_their_distinct_source_codes() {
    use utai_drill_kit::application::{MadeUpCapture, Mode};
    for (fault, code, source) in [
        ("page failure", "PAGE_PLAY_FAILED", "IPC_PEER_GONE"),
        (
            "open failure",
            "SOUND_OPEN_FAILED",
            "AUDIO_OUTPUT_UNAVAILABLE",
        ),
    ] {
        let outcome = rehearsal_with_fault(
            Mode::Plain,
            false,
            false,
            false,
            "null",
            &mut MadeUpCapture::default(),
            fault,
        );
        assert_eq!(outcome.exit_code, 1, "{}", outcome.result);
        assert!(outcome.root_empty);
        let findings = outcome.result["findings"].as_array().unwrap();
        assert!(
            !findings
                .iter()
                .any(|finding| finding["code"] == "STEP_FAILED")
        );
        assert!(findings.iter().any(|finding| finding["code"] == code
            && finding["detail"].as_str().unwrap().contains(source)));
    }
}

/// Its first read begins within the two seconds of `poll_reading` and ends after them.
const SLOW_READING_DRIVER: &str = r#"
$reads=0
$reader=[IO.StreamReader]::new([Console]::OpenStandardInput(),[Text.UTF8Encoding]::new($false))
$writer=[IO.StreamWriter]::new([Console]::OpenStandardOutput(),[Text.UTF8Encoding]::new($false))
$writer.AutoFlush=$true
while ($null -ne ($line=$reader.ReadLine())) {
    $request=ConvertFrom-Json $line
    if ($request.command -eq 'read') { $reads++; if ($reads -eq 1) { Start-Sleep -Milliseconds 2100 } }
    $data=@{text="read $reads";windows=@('123')}
    if ($request.command -eq 'ping') { $data=@{text=$request.text} }
    $writer.WriteLine((ConvertTo-Json -Compress @{id=$request.id;ok=$true;data=$data}))
    if ($request.command -eq 'quit') { break }
}
"#;

#[test]
fn page_attach_preserves_the_start_deadline_after_first_window_cap() {
    use utai_drill_kit::application::{Page, RealPage};
    let overall = Deadline::after("attach lifetime", "late page command", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
    // The cap is over as soon as it begins. The start of the script comes before it, and the driver outlives it.
    let mut page = RealPage::with_driver(SLOW_READING_DRIVER, Duration::ZERO);
    let error = page
        .attach(&folder.media, 1, None, &overall)
        .expect_err("the cap was over");
    assert_eq!(&*error.waiting_for, "first window", "{error}");
    let transcript = fs::read_to_string(folder.media.join("driver.transcript.jsonl")).unwrap();
    assert!(transcript.contains("attached"), "{transcript}");
    assert_eq!(page.ping("late", &overall).unwrap(), "late");
    page.finish(&overall).unwrap();
}

#[test]
fn polled_slow_reading_keeps_the_driver_after_a_page_finding() {
    use utai_drill_kit::application::{Page, RealPage, is_playing, poll_reading};
    let overall = Deadline::after("slow page", "poll and ping", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
    let mut page = RealPage::with_driver(SLOW_READING_DRIVER, HANG);
    assert_eq!(
        page.attach(&folder.media, 1, None, &overall).unwrap(),
        ["123"]
    );
    let check = poll_reading(
        &mut page,
        "123",
        "transport",
        "PAGE_PLAYING",
        is_playing,
        &overall,
    )
    .unwrap();
    assert_eq!(check.status, Status::Finding);
    // One more read follows a slow one.
    assert_eq!(check.numbers["last"], "read 2");
    assert_eq!(page.ping("still here", &overall).unwrap(), "still here");
    page.finish(&overall).unwrap();
}

#[test]
fn missing_page_readings_fail_the_step_without_a_page_finding() {
    use utai_drill_kit::application::{MadeUpCapture, Mode};
    let outcome = rehearsal_with_fault(
        Mode::Plain,
        false,
        false,
        false,
        "null",
        &mut MadeUpCapture::default(),
        "missing reading",
    );
    assert_eq!(outcome.exit_code, 1);
    let findings = outcome.result["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["code"] == "STEP_FAILED"
                && finding["detail"].as_str().unwrap().contains("notFound")),
        "{}",
        outcome.result
    );
    assert!(
        !findings
            .iter()
            .any(|finding| finding["code"] == "PAGE_PLAYING")
    );
    assert!(outcome.root_empty);
}

#[test]
fn driver_answer_limit_plus_margin_loses_before_the_caller_deadline() {
    use serde_json::json;
    use utai_drill_kit::driver::Driver;
    let overall = Deadline::after("command timeout", "lost driver", HANG);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
    let mut driver =
        Driver::start_script(&folder.media, None, &overall, "Start-Sleep -Seconds 60").unwrap();
    driver.answer_margin = Duration::from_millis(100);
    let error = driver
        .command(
            "ping",
            json!({"text":"pending"}),
            Duration::from_millis(100),
            &overall,
        )
        .err()
        .unwrap();
    // On a busy machine the command may not even be written within the limit.
    let error = error.to_string();
    assert!(
        error.contains("command limit plus ten seconds") && error.contains("(limit 0.200s)"),
        "{error}"
    );
    overall.check().unwrap();
    assert!(
        driver
            .command(
                "ping",
                json!({"text":"late"}),
                Duration::from_secs(1),
                &overall
            )
            .err()
            .unwrap()
            .to_string()
            .contains("lost")
    );
    assert_eq!(driver.end_input(&overall).unwrap(), 1);
    let transcript = fs::read_to_string(folder.media.join("driver.transcript.jsonl")).unwrap();
    assert!(transcript.contains("\"kind\":\"lost\""));
}

#[test]
fn control_rehearsal_with_an_extra_step_finding_fails_its_expectation() {
    use utai_drill_kit::{
        app_judge::start_expectation,
        application::{MadeUpCapture, Mode},
    };
    let outcome = rehearsal_with_fault(
        Mode::Control,
        false,
        false,
        false,
        "null",
        &mut MadeUpCapture::default(),
        "extra finding",
    );
    assert_eq!(outcome.exit_code, 1);
    assert!(!start_expectation("control", &outcome.result));
    let checks = outcome.result["checks"].as_array().unwrap();
    assert_eq!(
        checks
            .iter()
            .filter(|check| check["code"] == "CONTROL_LEAK" && check["result"] == "finding")
            .count(),
        1
    );
    let findings = outcome.result["findings"].as_array().unwrap();
    assert_eq!(
        findings
            .iter()
            .filter(|finding| finding["code"] == "STEP_FAILED")
            .count(),
        1
    );
    assert!(outcome.root_empty);
}
