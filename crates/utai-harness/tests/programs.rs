// SPDX-License-Identifier: GPL-3.0-or-later
#![cfg(windows)]
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline,
    client::Client,
    end,
    members::{ExpectedProgram, HeldMember, HeldMembers, Opened, open_process},
    plan::Program,
    run::{App, PreparedRun, RunFolder, tests_parent},
    smoke,
    verdict::ExpectedEnd,
    wav,
};
use utai_ipc::pipe::PipeSuffix;
use utai_protocol::types::*;

static SERIAL: Mutex<()> = Mutex::new(());
fn deadline(what: &str, seconds: u64) -> Deadline {
    Deadline::after("programs", what, Duration::from_secs(seconds))
}
fn profile() -> PathBuf {
    let this = std::env::current_exe().unwrap();
    let folder = this.parent().unwrap();
    if folder.file_name().is_some_and(|name| name == "out") {
        let build = folder.ancestors().nth(3).expect("Cargo artifact layout");
        assert_eq!(build.file_name().unwrap(), "build", "Cargo artifact layout");
        build.parent().unwrap().into()
    } else {
        assert_eq!(folder.file_name().unwrap(), "deps", "Cargo artifact layout");
        folder.parent().unwrap().into()
    }
}
fn program(name: &str, package: &str) -> PathBuf {
    let path = profile().join(name);
    assert!(
        path.is_file(),
        "{name} is missing; run cargo build --locked --offline -p {package}"
    );
    path
}
fn child(instance: &str, args: &[&str], connects: bool) -> Program {
    let mut child = Program::new(
        program("test-child.exe", "utai-test-child"),
        "test",
        instance,
    );
    child.args = args.iter().map(|s| (*s).into()).collect();
    child.connects = connects;
    child
}
fn prepared(children: Vec<Program>) -> PreparedRun {
    let overall = deadline("whole test run", 30);
    let folder = RunFolder::create(&tests_parent(env!("CARGO_TARGET_TMPDIR")), &overall).unwrap();
    PreparedRun::new(
        folder,
        &program("UtaiEditor.exe", "utai-guardian --features diag"),
        children,
        true,
        overall,
    )
    .unwrap()
}
fn cleanup(app: App) {
    let App {
        folder, guardian, ..
    } = app;
    drop(guardian);
    folder
        .remove_passed(&deadline("passed run cleanup", 5))
        .unwrap();
}
/// A refused start drops its folder with the guardian; the job may still be ending children whose
/// current folder is the root.
fn remove_refused(root: &Path) {
    let wait = deadline("refused run folder removal", 5);
    while let Err(error) = fs::remove_dir_all(root) {
        if wait.pause().is_err() {
            panic!("{}", wait.os("RemoveDirectoryW refused run", error));
        }
    }
}
fn kill_planned(app: &mut App, client: &mut Client, instance: &str) {
    let lines = app.logs("guardian", &deadline("proc.started", 5)).unwrap();
    let fields = &lines
        .iter()
        .find(|l| l.value["evt"] == "proc.started" && l.value["f"]["instance"] == instance)
        .unwrap()
        .value["f"];
    let pid = fields["pid"].as_u64().unwrap() as u32;
    let start = fields["processStartTime"].as_str().unwrap();
    app.mark_external(instance);
    let answer = end::by_guardian(client, pid, start, Some(0), &deadline("diag.kill", 5));
    // The last answer can race the guardian's session closure. Its own process log proves the end.
    if let Err(error) = answer {
        assert!(
            error.detail.contains("IPC_PEER_GONE") || error.detail.contains("connection ended"),
            "{error}"
        );
    }
    app.wait_event(
        "guardian",
        "proc.ended",
        |v| v["f"]["instance"] == instance && v["f"]["exitCode"] == "0x00000000",
        &deadline("proc.ended", 5),
    )
    .unwrap();
}

#[test]
fn two_children_end_by_diagnostics_and_guardian_exits_cleanly() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(vec![
        child("first", &["connect"], true),
        child("second", &["connect"], true),
    ])
    .start()
    .unwrap();
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    kill_planned(&mut app, &mut client, "first");
    kill_planned(&mut app, &mut client, "second");
    assert_eq!(
        app.guardian
            .process()
            .wait(&deadline("guardian natural exit", 5))
            .unwrap(),
        0
    );
    let logs = app.all_logs(&deadline("all final logs", 5)).unwrap();
    assert!(logs.iter().any(|l| l.value["evt"] == "guardian.exiting"));
    assert_eq!(
        logs.iter()
            .filter(|l| l.value["evt"] == "proc.ended")
            .count(),
        2
    );
    drop(client);
    cleanup(app);
}

#[test]
fn minimum_alive_count_allows_ended_helpers_but_requires_the_minimum() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut app = prepared(vec![
        child("first", &["idle"], false),
        child("second", &["idle"], false),
        child("third", &["idle"], false),
    ])
    .start()
    .unwrap();
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let held = HeldMembers::capture(
        &mut client,
        &[ExpectedProgram::at_least("test-child.exe", 2)],
        &app.overall,
    )
    .unwrap();
    assert_eq!(
        held.members
            .iter()
            .filter(|member| member.image == "test-child.exe")
            .count(),
        3
    );
    kill_planned(&mut app, &mut client, "first");
    held.check_expected_alive(&app.overall).unwrap();
    kill_planned(&mut app, &mut client, "second");
    assert!(
        held.check_expected_alive(&app.overall)
            .unwrap_err()
            .detail
            .contains("at least 2 alive, found 1")
    );
    app.end(&deadline("end remaining helper guardian", 5))
        .unwrap();
    assert!(
        held.wait_ended(&deadline("all held helpers ended", 10))
            .unwrap()
            .is_empty()
    );
    drop(client);
    cleanup(app);
}

#[test]
fn orderly_end_skips_a_planned_client_whose_end_is_logged() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut programs = real_programs();
    programs.push(child("shell", &["idle"], false));
    let mut app = prepared(programs).start().unwrap();
    let mut guardian = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let mut core =
        Client::connect(&app.folder.run, PipeSuffix::Core, "core", &app.overall).unwrap();
    smoke::wait_engine_running(&mut core, &app.overall).unwrap();
    kill_planned(&mut app, &mut guardian, "shell");
    let held = HeldMembers::capture(&mut guardian, &real_expected(), &app.overall).unwrap();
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
    let report = smoke::orderly_end(
        &mut app,
        &mut guardian,
        &mut core,
        &held,
        &smoke::expected_links(core_pid, audio_pid),
        &deadline("orderly end after client ended", 15),
    )
    .unwrap();
    assert!(report.survivors.is_empty());
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].instance, "shell");
    assert_eq!(report.skipped[0].exit_code, "0x00000000");
    assert!(smoke::skipped_findings(&report.skipped, 0).is_empty());
    assert_eq!(smoke::skipped_findings(&report.skipped, 1).len(), 1);
    drop((guardian, core));
    cleanup(app);
}
/// The shell is a stand-in, so that no window comes up: the test tells it to say goodbye.
#[test]
fn closing_the_main_window_ends_a_program_that_plays_and_exports() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    // Too long to be exported before the goodbye arrives.
    const FRAMES: u64 = 300 * 48_000;
    let mut programs = real_programs();
    let commands = "shell.commands";
    let mut shell = child("shell", &["connect", "--commands", commands], true);
    shell.role = "shell".into();
    programs.push(shell);
    let ready = prepared(programs);
    let commands = ready.folder.root.join(commands);
    fs::write(&commands, "ready\n").unwrap();
    let app = ready.start().unwrap();
    let media = smoke::Media::in_folder(&app.folder.media);
    let run = app.folder.run.clone();
    let mut guardian =
        Client::connect(&run, PipeSuffix::Guardian, "guardian", &app.overall).unwrap();
    let mut core = Client::connect(&run, PipeSuffix::Core, "core", &app.overall).unwrap();
    smoke::wait_engine_running(&mut core, &app.overall).unwrap();
    wav::fixture(&media.source, FRAMES as usize, &app.overall).unwrap();
    let revision = smoke::new_project(&mut core, &media.source, FRAMES, &app.overall).unwrap();
    smoke::wait_loaded(&app, revision, &app.overall).unwrap();
    let (play, playing) = (TransportOp::Play, TransportState::Playing);
    smoke::transport(&mut core, 1, play, None, playing, &app.overall).unwrap();
    let held = HeldMembers::capture(&mut guardian, &real_expected(), &app.overall).unwrap();
    let task = smoke::start_export(&mut core, &media.export, &app.overall).unwrap();

    fs::write(&commands, "ready\ndone\n").unwrap();
    let ended = smoke::closed_end(&app, &held, &deadline("end after the goodbye", 15)).unwrap();
    assert!(ended.survivors.is_empty(), "{:?}", ended.survivors);
    assert_eq!(ended.skipped.len(), 3);
    assert!(smoke::skipped_findings(&ended.skipped, 0).is_empty());
    // Nothing is there that looks like the whole export, and nothing of what was written of it.
    let lines = app.all_logs(&deadline("final logs", 5)).unwrap();
    let export = lines
        .iter()
        .find(|line| line.value["evt"] == "export.ended" && line.value["f"]["taskId"] == task);
    assert_eq!(export.unwrap().value["f"]["outcome"], "cancelled");
    let left: Vec<_> = fs::read_dir(&app.folder.media).unwrap().collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(media.source.is_file());
    drop((guardian, core));
    cleanup(app);
}
#[test]
fn missing_event_wait_names_event_and_stops_at_its_deadline() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(vec![child("idle", &["idle"], false)])
        .start()
        .unwrap();
    let began = Instant::now();
    let error = app
        .wait_event(
            "guardian",
            "never.arrives",
            |_| true,
            &Deadline::after("control", "event wait", Duration::from_millis(200)),
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("guardian: never.arrives"),
        "{error}"
    );
    assert!(error.elapsed >= Duration::from_millis(200));
    assert!(began.elapsed() < Duration::from_secs(2));
    app.end(&deadline("guardian cleanup", 5)).unwrap();
    cleanup(app);
}
#[test]
fn refused_plan_fails_with_its_event_well_before_deadline() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let ready = prepared(vec![
        child("duplicate", &["idle"], false),
        child("duplicate", &["idle"], false),
    ]);
    let root = ready.folder.root.clone();
    let began = Instant::now();
    let error = ready
        .start()
        .err()
        .expect("guardian must refuse duplicate instance plan");
    assert!(error.detail.contains("guardian.failed"), "{error}");
    assert_eq!(error.code.as_deref(), Some("STORAGE_CORRUPT"));
    assert!(began.elapsed() < Duration::from_secs(5));
    remove_refused(&root);
}
// In each start control the failing child comes last: the harness ends the guardian on its event,
// and a child started after that event would be cut off in the middle of its start.
#[test]
fn missing_program_fails_with_start_failed_event_early() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut missing = child("missing", &["idle"], false);
    missing.program = "missing-program.exe".into();
    let ready = prepared(vec![child("idle", &["idle"], false), missing]);
    let root = ready.folder.root.clone();
    let began = Instant::now();
    let error = ready.start().err().expect("missing program must fail");
    assert!(error.detail.contains("proc.startFailed"), "{error}");
    assert!(began.elapsed() < Duration::from_secs(5));
    remove_refused(&root);
}
#[test]
fn child_exit_before_readiness_names_exit_and_stdio_file_early() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let ready = prepared(vec![
        child("idle", &["idle"], false),
        child("early", &["exitCode", "1"], true),
    ]);
    let root = ready.folder.root.clone();
    let began = Instant::now();
    let error = ready.start().err().expect("early child must fail");
    assert!(error.detail.contains("proc.ended"), "{error}");
    assert!(error.detail.contains("0x00000001"));
    assert!(error.detail.contains("early.") && error.detail.contains(".stdio.0.log"));
    assert!(error.detail.contains("plain build"));
    assert!(began.elapsed() < Duration::from_secs(5));
    remove_refused(&root);
}
#[test]
fn runtime_diagnostics_off_names_diagnostic_build_command() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // The harness reacts to guardian.started, which comes before the plan is read: start nothing.
    let mut ready = prepared(vec![]);
    ready
        .start
        .environment
        .retain(|(key, _)| key != "UTAI_DIAG");
    let root = ready.folder.root.clone();
    let error = ready
        .start()
        .err()
        .expect("diagnostics expected but disabled");
    assert!(
        error
            .detail
            .contains("cargo build --locked --offline -p utai-guardian --features diag"),
        "{error}"
    );
    remove_refused(&root);
}

#[test]
fn bad_guardian_option_reports_its_exit_without_waiting_for_a_log() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut ready = prepared(vec![child("idle", &["idle"], false)]);
    ready.start.args.push("--bad-option".into());
    let root = ready.folder.root.clone();
    let began = Instant::now();
    let error = ready.start().err().expect("bad option must fail");
    assert!(
        error
            .detail
            .contains("guardian ended before readiness; exitCode 1"),
        "{error}"
    );
    assert!(began.elapsed() < Duration::from_secs(5));
    remove_refused(&root);
}

#[test]
fn guardian_readiness_timeout_is_reported_early() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut unready = child("unready", &["idle"], true);
    unready.ready_timeout_ms = 100;
    let ready = prepared(vec![child("idle", &["idle"], false), unready]);
    let root = ready.folder.root.clone();
    let began = Instant::now();
    let error = ready
        .start()
        .err()
        .expect("unconnected child must fail readiness");
    assert!(error.detail.contains("proc.readyTimeout"), "{error}");
    assert!(began.elapsed() < Duration::from_secs(5));
    remove_refused(&root);
}

#[test]
fn a_wait_on_the_log_of_an_ended_child_names_its_end_early() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // The idle sibling keeps the guardian running, so the child's own end must stop the wait.
    let mut app = prepared(vec![
        child("idle", &["idle"], false),
        child("exiting", &["exitCode", "0"], false),
    ])
    .start()
    .unwrap();
    let began = Instant::now();
    let error = app
        .wait_event(
            "exiting",
            "never.arrives",
            |_| true,
            &deadline("event of an ended child", 10),
        )
        .unwrap_err();
    assert!(error.detail.contains("proc.ended"), "{error}");
    assert!(error.detail.contains("instance exiting"), "{error}");
    assert!(began.elapsed() < Duration::from_secs(5));
    app.end(&deadline("guardian cleanup", 5)).unwrap();
    cleanup(app);
}

#[test]
fn a_tap_growth_wait_ends_early_when_audio_has_ended() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut audio = child("audio", &["exitCode", "0"], false);
    audio.role = "audio".into();
    let mut ready = prepared(vec![child("idle", &["idle"], false), audio]);
    // A test child in the audio role writes no audio.started to check.
    ready.diagnostics = false;
    let mut app = ready.start().unwrap();
    let began = Instant::now();
    let error = smoke::wait_tap_growth(
        &app,
        &app.folder.media.join("tap.wav"),
        1,
        &deadline("tap growth of an ended audio", 10),
    )
    .unwrap_err();
    assert!(
        error.detail.contains("audio ended before tap growth"),
        "{error}"
    );
    assert!(began.elapsed() < Duration::from_secs(5));
    app.end(&deadline("guardian cleanup", 5)).unwrap();
    cleanup(app);
}

#[test]
fn only_the_deadline_of_a_link_wait_lets_the_orderly_end_go_on() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(vec![child("idle", &["idle"], false)])
        .start()
        .unwrap();
    let nobody = ExpectedEnd::new("guardian", "test", "guardian", 0);
    smoke::wait_link(
        &app,
        &nobody,
        &Deadline::after("control", "link wait", Duration::from_millis(200)),
    )
    .unwrap();
    app.end(&deadline("guardian cleanup", 5)).unwrap();
    let error =
        smoke::wait_link(&app, &nobody, &deadline("link wait after the end", 5)).unwrap_err();
    assert!(error.detail.contains("guardian ended"), "{error}");
    cleanup(app);
}

#[test]
fn watchdog_ends_held_guardian_at_the_overall_deadline() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut ready = prepared(vec![child("idle", &["idle"], false)]);
    ready.overall = Deadline::after("watchdog control", "whole test run", Duration::from_secs(2));
    let app = ready.start().unwrap();
    assert_eq!(
        app.guardian
            .process()
            .wait(&deadline("watchdog guardian exit", 5))
            .unwrap(),
        1
    );
    let wait = deadline("watchdog failure report", 5);
    let error = loop {
        if let Err(error) = app.guardian.check() {
            break error;
        }
        wait.pause().unwrap();
    };
    assert!(error.detail.contains("overall deadline reached"), "{error}");
    cleanup(app);
}

fn real_programs() -> Vec<Program> {
    let mut core = Program::new(
        program("utai-core.exe", "utai-core --features diag"),
        "core",
        "core",
    );
    core.ready_event = Some("core.started".into());
    let mut audio = Program::new(
        program("audio.exe", "utai-audio-engine --features diag"),
        "audio",
        "audio",
    );
    audio.args = vec!["--output".into(), "null".into()];
    audio.ready_event = Some("audio.started".into());
    vec![core, audio]
}
fn real_expected() -> Vec<ExpectedProgram> {
    vec![
        ExpectedProgram::new("utai-core.exe", 1),
        ExpectedProgram::new("audio.exe", 1),
    ]
}
fn identity(app: &App, instance: &str) -> (u32, String) {
    let lines = app.logs("guardian", &deadline("proc.started", 5)).unwrap();
    let value = &lines
        .iter()
        .find(|l| l.value["evt"] == "proc.started" && l.value["f"]["instance"] == instance)
        .unwrap()
        .value["f"];
    (
        value["pid"].as_u64().unwrap() as u32,
        value["processStartTime"].as_str().unwrap().into(),
    )
}
fn external_idle(app: &App) -> end::ManagedProcess {
    use utai_harness::process::{PreparedStart, command_line, filtered_environment};
    let program = program("test-child.exe", "utai-test-child");
    let args = vec!["idle".into()];
    let start = PreparedStart {
        command_line: command_line(program.as_os_str(), &args),
        program,
        args,
        environment: filtered_environment(std::env::vars_os(), false),
        current_dir: app.folder.root.clone(),
        stdout: fs::File::create_new(app.folder.root.join("outside.stdout.log")).unwrap(),
        stderr: fs::File::create_new(app.folder.root.join("outside.stderr.log")).unwrap(),
    };
    end::ManagedProcess::watch(start.spawn(&app.overall).unwrap(), &app.overall).unwrap()
}
fn outside_member(outside: &end::ManagedProcess) -> JobMember {
    JobMember {
        pid: outside.process().pid,
        process_start_time: outside
            .process()
            .creation_time(&deadline("outside creation time", 5))
            .unwrap(),
        image_name: Some("test-child.exe".into()),
        private_bytes: None,
        errors: vec![],
        in_our_job: false,
        in_any_job: true,
    }
}

#[test]
fn nested_and_plain_grandchildren_are_held_and_end_with_guardian() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(vec![
        child("idle", &["idle"], false),
        child("parent", &["spawnGrandchild"], false),
        child("nested", &["spawnNestedGrandchild"], false),
    ])
    .start()
    .unwrap();
    let wait = deadline("both grandchildren stdout identities", 5);
    for instance in ["parent", "nested"] {
        loop {
            wait.check().unwrap();
            let paths = utai_harness::logs::numbered(
                &app.folder.root.join("logs"),
                &format!(
                    "{instance}.{}.stdio.",
                    utai_harness::logs::run8(&app.folder.run)
                ),
                ".log",
                &wait,
            )
            .unwrap();
            let text = paths
                .iter()
                .map(|p| fs::read_to_string(p).unwrap())
                .collect::<String>();
            let mut lines = text.lines().map(utai_log::without_time);
            if lines.any(|l| l.starts_with("out grandchild ")) {
                break;
            }
            assert!(
                app.guardian.process().exit_code(&wait).unwrap().is_none(),
                "guardian ended before grandchildren stdout identities"
            );
            wait.pause().unwrap();
        }
    }
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let held = HeldMembers::capture(
        &mut client,
        &[ExpectedProgram::new("test-child.exe", 5)],
        &deadline("stable complete job members", 5),
    )
    .unwrap();
    assert_eq!(
        held.members
            .iter()
            .filter(|m| m.image == "test-child.exe")
            .count(),
        5
    );
    let report = end::guardian_and_members(
        &mut app,
        &held,
        &deadline("guardian and descendants exit", 15),
    )
    .unwrap();
    assert!(report.survivors.is_empty(), "{:?}", report.survivors);
    assert_eq!(report.held.len(), held.members.len());
    drop(client);
    cleanup(app);
}

#[test]
fn real_core_and_null_audio_are_held_and_end_with_guardian() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(real_programs()).start().unwrap();
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let held = HeldMembers::capture(
        &mut client,
        &real_expected(),
        &deadline("stable real members", 5),
    )
    .unwrap();
    let report =
        end::guardian_and_members(&mut app, &held, &deadline("real children exit", 15)).unwrap();
    assert!(report.survivors.is_empty(), "{:?}", report.survivors);
    drop(client);
    cleanup(app);
}

#[test]
fn alternate_instances_and_log_names_use_the_same_orderly_end() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut programs = real_programs();
    for (program, name) in programs.iter_mut().zip(["document", "engine"]) {
        program.instance = name.into();
        program.log_name = name.into();
    }
    let mut app = prepared(programs).start().unwrap();
    let mut guardian = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let mut core =
        Client::connect(&app.folder.run, PipeSuffix::Core, "core", &app.overall).unwrap();
    smoke::wait_engine_running(&mut core, &deadline("running real audio", 5)).unwrap();
    let held = HeldMembers::capture(
        &mut guardian,
        &real_expected(),
        &deadline("stable named members", 5),
    )
    .unwrap();
    let (core_pid, _) = identity(&app, "document");
    let (audio_pid, _) = identity(&app, "engine");
    let links = smoke::expected_links(core_pid, audio_pid);
    let survivors = smoke::orderly_end(
        &mut app,
        &mut guardian,
        &mut core,
        &held,
        &links,
        &deadline("parameterized orderly end", 15),
    )
    .unwrap();
    assert!(survivors.survivors.is_empty(), "{survivors:?}");
    let lines = app
        .all_logs(&deadline("all parameterized logs", 5))
        .unwrap();
    assert!(
        lines
            .iter()
            .any(|line| line.file.starts_with("document.") && line.value["evt"] == "link.stats")
    );
    assert!(
        lines
            .iter()
            .any(|line| line.file.starts_with("engine.") && line.value["evt"] == "audio.started")
    );
    drop(core);
    drop(guardian);
    cleanup(app);
}

#[test]
fn outside_child_is_the_only_reported_survivor_and_ends_through_own_handle() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(real_programs()).start().unwrap();
    let outside = external_idle(&app);
    let member = outside_member(&outside);
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let mut held = HeldMembers::capture(
        &mut client,
        &real_expected(),
        &deadline("stable real members", 5),
    )
    .unwrap();
    let Opened::Held(held_outside) =
        HeldMember::open(&member, open_process, &deadline("hold outside identity", 5)).unwrap()
    else {
        panic!("the outside child was not held");
    };
    held.members.push(held_outside);
    let report =
        end::guardian_and_members(&mut app, &held, &deadline("survivor control", 15)).unwrap();
    assert_eq!(report.survivors.len(), 1);
    assert_eq!(report.survivors[0].pid, member.pid);
    assert_eq!(report.survivors[0].start, member.process_start_time);
    end::through_handle(
        outside.process(),
        0,
        &deadline("outside control cleanup", 5),
    )
    .unwrap();
    drop(outside);
    drop(client);
    cleanup(app);
}

/// A debugger that reads no events holds the end of a process: it runs nothing any more, and it is still there.
#[test]
fn a_member_that_windows_has_yet_to_clear_up_is_no_survivor() {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        DebugActiveProcess, DebugActiveProcessStop,
    };
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(real_programs()).start().unwrap();
    let outside = external_idle(&app);
    let member = outside_member(&outside);
    let wait = deadline("the held outside child", 5);
    let Opened::Held(held_outside) = HeldMember::open(&member, open_process, &wait).unwrap() else {
        panic!("the outside child was not held");
    };
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let mut held = HeldMembers::capture(&mut client, &real_expected(), &wait).unwrap();
    held.members = vec![held_outside];
    let soon = || Deadline::after("programs", "one look", Duration::from_millis(100));
    assert_eq!(held.wait_ended(&soon()).unwrap().len(), 1);
    // SAFETY: The child is ours, and this thread stays until it lets the child go.
    assert_ne!(unsafe { DebugActiveProcess(member.pid) }, 0);
    let ending = end::through_handle(outside.process(), 7, &soon());
    let gone = held.members[0].ended(&wait).unwrap();
    let left = held.wait_ended(&soon()).unwrap().len();
    // SAFETY: As above.
    assert_ne!(unsafe { DebugActiveProcessStop(member.pid) }, 0);
    assert!(
        ending.is_err() && !gone,
        "the debugger did not hold the child"
    );
    assert_eq!(left, 0);
    assert_eq!(outside.process().wait(&wait).unwrap(), 7);
    drop(outside);
    drop(client);
    app.end(&wait).unwrap();
    cleanup(app);
}

#[test]
fn expected_child_ended_before_capture_is_named_and_rejected() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(real_programs()).start().unwrap();
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    kill_planned(&mut app, &mut client, "audio");
    let error = HeldMembers::capture(
        &mut client,
        &real_expected(),
        &deadline("complete expected members", 5),
    )
    .unwrap_err();
    assert!(error.detail.contains("audio.exe"), "{error}");
    app.end(&deadline("control cleanup", 5)).unwrap();
    drop(client);
    cleanup(app);
}

#[test]
fn expected_child_ended_after_capture_is_named_and_guardian_is_not_ended() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(real_programs()).start().unwrap();
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let held = HeldMembers::capture(
        &mut client,
        &real_expected(),
        &deadline("stable real members", 5),
    )
    .unwrap();
    kill_planned(&mut app, &mut client, "audio");
    let error =
        end::guardian_and_members(&mut app, &held, &deadline("pre-end liveness", 15)).unwrap_err();
    assert!(
        error.detail.contains("audio.exe ended before guardian"),
        "{error}"
    );
    assert!(
        app.guardian
            .process()
            .exit_code(&app.overall)
            .unwrap()
            .is_none()
    );
    app.end(&deadline("control cleanup", 5)).unwrap();
    drop(client);
    cleanup(app);
}

#[test]
fn diagnostic_kills_refuse_outside_identity_and_wrong_start_without_ending_either() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut app = prepared(vec![child("inside", &["connect"], true)])
        .start()
        .unwrap();
    let outside = external_idle(&app);
    let outside_id = outside_member(&outside);
    let mut client = Client::connect(
        &app.folder.run,
        PipeSuffix::Guardian,
        "guardian",
        &app.overall,
    )
    .unwrap();
    let (pid, start) = identity(&app, "inside");
    let held = HeldMembers::capture(
        &mut client,
        &[ExpectedProgram::new("test-child.exe", 1)],
        &deadline("hold inside identity", 5),
    )
    .unwrap();
    let error = end::by_guardian(
        &mut client,
        outside_id.pid,
        &outside_id.process_start_time,
        Some(0),
        &deadline("refused outside diagnostic target", 5),
    )
    .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("DIAG_TARGET_NOT_IN_JOB"));
    let wrong = (start.parse::<u64>().unwrap() + 1).to_string();
    let error = end::by_guardian(
        &mut client,
        pid,
        &wrong,
        Some(0),
        &deadline("refused mismatched diagnostic target", 5),
    )
    .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("DIAG_TARGET_MISMATCH"));
    assert!(outside.process().exit_code(&app.overall).unwrap().is_none());
    held.check_expected_alive(&app.overall).unwrap();
    end::through_handle(
        outside.process(),
        0,
        &deadline("outside control cleanup", 5),
    )
    .unwrap();
    app.end(&deadline("control cleanup", 5)).unwrap();
    drop(outside);
    drop(client);
    cleanup(app);
}
