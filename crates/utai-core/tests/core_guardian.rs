// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use serde_json::{Value, json};
use std::{
    fs,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    thread,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::RunId;
use utai_protocol::{methods::*, types::*};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

fn sibling(name: &str) -> std::path::PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_utai-core"))
        .parent()
        .unwrap()
        .join(name);
    assert!(
        path.is_file(),
        "missing {name}; run cargo build -p utai-guardian -p utai-stand-in-audio -p utai-test-child"
    );
    path
}
fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}
fn alive(pid: u32, start: &str) -> bool {
    // SAFETY: OpenProcess returns a new handle or null, without dereferencing pointers.
    let handle = unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        )
    };
    if handle.is_null() {
        let number = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        assert_eq!(
            number, ERROR_INVALID_PARAMETER as i32,
            "OpenProcess denied or failed with {number}"
        );
        return false;
    }
    // SAFETY: The successful call transfers unique handle ownership.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    if creation_time(handle.as_raw_handle()) != start {
        return false;
    }
    // SAFETY: The owned handle is live and permits synchronization.
    let result = unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) };
    match result {
        WAIT_OBJECT_0 => false,
        WAIT_TIMEOUT => true,
        _ => panic!(
            "WaitForSingleObject failed: {}",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        ),
    }
}

#[test]
fn real_guardian_starts_core_and_audio_and_owns_their_lifetimes() {
    let started = Instant::now();
    let watchdog = Watchdog::new();
    let run = RunId::generate().unwrap();
    let folder = Folder::new(&run, &watchdog);
    let plan = folder.0.join("plan.json");
    fs::write(
        &plan,
        serde_json::to_vec(&json!({"children":[
            {"role":"core","instance":"core","exe":env!("CARGO_BIN_EXE_utai-core")},
            {"role":"audio","instance":"audio","exe":sibling("stand-in-audio.exe"),"connects":false}
        ]}))
        .unwrap(),
    )
    .unwrap();
    let mut command = clean_command(sibling("UtaiEditor.exe"));
    command
        .arg("--plan")
        .arg(plan)
        .arg("--app-root")
        .arg(&folder.0)
        .arg("--run-id")
        .arg(run.as_str());
    let guardian = watchdog.spawn(&mut command);
    let log = folder
        .0
        .join("logs")
        .join(format!("guardian.{}.0.jsonl", &run.as_str()[..8]));
    wait_until(
        || {
            assert!(
                guardian.0.lock().unwrap().try_wait().unwrap().is_none(),
                "guardian exited before core was ready"
            );
            lines(&log)
                .iter()
                .any(|l| l["evt"] == "proc.ready" && l["f"]["role"] == "core")
        },
        10,
    );
    let mut client = Client::connect(&run, "shell", None)
        .unwrap_or_else(|error| panic!("core connect failed: {error:?}"));
    let running_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if client
            .notice_until::<EngineStatusMethod>(running_deadline)
            .state
            == EngineState::Running
        {
            break;
        }
    }
    for (seq, cmd) in [
        command_doc("project.setFormat", json!({"sampleRateHz":48000,"bpm":120})),
        command_doc("track.add", json!({"name":"Audio 1","kind":"audio"})),
    ]
    .into_iter()
    .enumerate()
    {
        client
            .call::<DocApplyMethod>(&DocApply {
                client_seq: seq as u64,
                command: cmd,
            })
            .unwrap();
    }
    let track = client
        .call::<DocGetSnapshotMethod>(&Empty {})
        .unwrap()
        .tracks[0]
        .track_id
        .clone();
    client.call::<DocApplyMethod>(&DocApply{client_seq:3,command:command_doc("clip.add",json!({"trackId":track,"sourcePath":folder.0.join("source.wav"),"sourceStartFrame":0,"timelineStartTick":0,"lengthFrames":1000}))}).unwrap();
    assert!(
        client
            .call::<TransportCommandMethod>(&TransportCommand {
                seq: 0,
                op: TransportOp::Play,
                frame: None,
                r#loop: None,
                stops: None
            })
            .unwrap()
            .accepted
    );
    let task = client
        .call::<ExportStartMethod>(&ExportStart {
            output_path: folder.0.join("output.wav").to_string_lossy().into_owned(),
            format: ExportFormat::Wav,
            bit_depth: 24,
            sample_format: SampleFormat::Int,
            range_frames: None,
            include_metronome: false,
        })
        .unwrap();
    assert_eq!(client.terminal(&task.task_id).state, TaskState::Completed);
    let identities: Vec<_> = lines(&log)
        .into_iter()
        .filter(|l| l["evt"] == "proc.started")
        .map(|l| {
            (
                l["f"]["pid"].as_u64().unwrap() as u32,
                l["f"]["processStartTime"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(identities.len(), 2);
    for (pid, time) in &identities {
        assert!(alive(*pid, time));
    }
    {
        let mut child = guardian.0.lock().unwrap();
        child.kill().expect("TerminateProcess guardian");
    }
    let gone_deadline = Instant::now() + Duration::from_secs(10);
    while identities.iter().any(|(pid, time)| alive(*pid, time)) {
        assert!(Instant::now() < gone_deadline, "job children gone deadline");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(guardian.wait_until(gone_deadline).code().is_some());
    assert!(
        folder
            .0
            .join("logs")
            .join(format!("core.{}.0.jsonl", &run.as_str()[..8]))
            .exists()
    );
    drop(client);
    // Let the ended-process streams close before removing the marked test folder.
    thread::sleep(Duration::from_millis(20));
    eprintln!(
        "timing real_guardian_starts_core_and_audio_and_owns_their_lifetimes: {:.3}s",
        started.elapsed().as_secs_f64()
    );
}
/// Ends a process that a guardian of this test started, as a crash does: nobody asked it to.
fn end(pid: u32, start: &str) {
    let rights = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: OpenProcess returns a new handle or null, without dereferencing pointers.
    let handle = unsafe { OpenProcess(rights, 0, pid) };
    assert!(!handle.is_null(), "{}", std::io::Error::last_os_error());
    // SAFETY: The successful call transfers unique handle ownership.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    assert_eq!(creation_time(handle.as_raw_handle()), start);
    // SAFETY: The owned handle is live and permits this.
    let ended = unsafe { TerminateProcess(handle.as_raw_handle(), 1) };
    assert_ne!(ended, 0, "{}", std::io::Error::last_os_error());
}

#[test]
fn a_core_that_the_guardian_starts_again_after_two_ends_in_the_replay_leaves_the_journal_alone() {
    let made = Fixture::new(false, None);
    let bytes = long_journal(&made);
    let watchdog = Watchdog::new();
    let run = RunId::generate().unwrap();
    let folder = Folder::new(&run, &watchdog);
    let recovery = folder.0.join(r"data\recovery");
    fs::create_dir_all(&recovery).unwrap();
    let journal = recovery.join("document.utai-journal");
    fs::write(&journal, &bytes).unwrap();
    let (lock, place) = lock_from(&journal, BLOCK);
    let plan = folder.0.join("plan.json");
    let core = json!({"role":"core","instance":"core","exe":env!("CARGO_BIN_EXE_utai-core"),
        "restart":"onFailure"});
    fs::write(&plan, json!({ "children": [core] }).to_string()).unwrap();
    let mut command = clean_command(sibling("UtaiEditor.exe"));
    command.arg("--plan").arg(plan);
    command.arg("--app-root").arg(&folder.0);
    command.arg("--run-id").arg(run.as_str());
    let guardian = watchdog.spawn(&mut command);
    let log = format!("guardian.{}.0.jsonl", &run.as_str()[..8]);
    let log = folder.0.join("logs").join(log);
    let logged = |event: &str| -> Vec<Value> {
        let lines = lines(&log).into_iter();
        let fields = lines.filter(|line| line["evt"] == event);
        fields.map(|mut line| line["f"].take()).collect()
    };
    let started = |number: usize| {
        wait_until(|| logged("proc.started").len() >= number, 15);
        let process = &logged("proc.started")[number - 1];
        let time = process["processStartTime"].as_str().unwrap().to_owned();
        (process["pid"].as_u64().unwrap() as u32, time)
    };
    let (mut starts, mut openings, mut mark) = (0, 0, None);
    while starts < 2 {
        openings += 1;
        // The guardian starts it three times again.
        assert!(openings <= 3, "core was never ended in time");
        let (pid, time) = started(openings);
        starts = stands_at(&recovery, &run, place, mark);
        mark = mark_time(&recovery);
        end(pid, &time);
    }
    drop(lock);
    let last = started(openings + 1);
    wait_until(|| logged("proc.ready").len() == openings + 1, 15);
    let mut client = Client::connect(&run, "shell", None).unwrap();
    let refused = client.call::<DocGetSnapshotMethod>(&Empty {}).unwrap_err();
    assert_eq!(refused.data.code, "JOURNAL_NOT_REPLAYED");
    let params = json!({"path":journal,"starts":2,"before":true});
    assert_eq!(json!(refused.data.params), params);
    assert_eq!(fs::read(&journal).unwrap(), bytes);
    // Nothing is wrong with the journal, and core can open it if the user asks for it.
    let choice = DocRecoverChoice::Again;
    let opened = client.call::<DocRecoverMethod>(&DocRecover { choice });
    let records = bytes.iter().filter(|byte| **byte == b'\n').count() - 1;
    assert_eq!(opened.unwrap().revision, records as u64);
    assert_eq!(logged("proc.started").len(), openings + 1);
    drop(client);
    guardian.kill().unwrap();
    wait_until(|| !alive(last.0, &last.1), 10);
    // Let the streams of the processes close before the folder is removed.
    thread::sleep(Duration::from_millis(20));
}
fn command_doc(op: &str, fields: Value) -> DocCommand {
    support::command(op, None, fields)
}

#[test]
fn a_second_start_has_the_document_while_the_first_one_waits_for_the_web_engine_of_its_shell() {
    let watchdog = Watchdog::new();
    let runs = [(); 2].map(|()| RunId::generate().unwrap());
    let folder = Folder::new(&runs[0], &watchdog);
    let start = |run: &RunId, children: Value| {
        let plan = folder.0.join(format!("plan-{run}.json"));
        fs::write(&plan, json!({"children": children}).to_string()).unwrap();
        let mut command = clean_command(sibling("UtaiEditor.exe"));
        command.arg("--plan").arg(plan);
        command.arg("--app-root").arg(&folder.0);
        command.args(["--run-id", run.as_str()]);
        watchdog.spawn(&mut command)
    };
    let ready = |run: &RunId| {
        let log = format!("logs/guardian.{}.0.jsonl", &run.as_str()[..8]);
        let is_ready = |line: &Value| line["evt"] == "proc.ready" && line["f"]["role"] == "core";
        wait_until(|| lines(&folder.0.join(&log)).iter().any(is_ready), 20);
        folder.0.join(log)
    };
    let core = json!({"role":"core","instance":"core","exe":env!("CARGO_BIN_EXE_utai-core")});
    let shell = json!({"role":"shell","instance":"shell","exe":sibling("test-child.exe"),
        "args":["connect","--commands","shell.commands"]});
    let commands = folder.0.join("shell.commands");
    fs::write(&commands, "ready\nstart idle\n").unwrap();
    let first = start(&runs[0], json!([shell, core]));
    let log = ready(&runs[0]);
    let mut client = Client::connect(&runs[0], "shell", None).unwrap();
    let track = command_doc("track.add", json!({"name":"Audio 1","kind":"audio"}));
    let change = DocApply {
        client_seq: 0,
        command: track,
    };
    let revision = client.call::<DocApplyMethod>(&change).unwrap().revision;
    fs::write(&commands, "ready\nstart idle\ndone\n").unwrap();
    // The shell and core have ended in order, and the guardian stays for what the shell left running.
    let ends = || {
        let ends = lines(&log).into_iter();
        let ends = ends.filter(|line| line["evt"] == "proc.ended");
        ends.map(|line| line["f"]["endClass"].clone())
            .collect::<Vec<_>>()
    };
    wait_until(|| ends().len() == 2, 10);
    assert_eq!(ends(), ["cleanExit"; 2]);

    let second = start(&runs[1], json!([core]));
    ready(&runs[1]);
    let mut client = Client::connect(&runs[1], "shell", None).unwrap();
    let document = client.call::<DocGetSnapshotMethod>(&Empty {}).unwrap();
    assert_eq!((document.revision, document.tracks.len()), (revision, 1));
    assert!(first.0.lock().unwrap().try_wait().unwrap().is_none());
    // The guardian says this right before it ends what the shell left running.
    let ends_them = |line: &Value| line["evt"] == "job.leftRunning";
    assert!(!lines(&log).iter().any(ends_them));
    drop(client);
    for guardian in [first, second] {
        guardian.kill().unwrap();
    }
    // Let the ended-process streams close before removing the marked test folder.
    thread::sleep(Duration::from_millis(20));
}

#[test]
fn audio_that_the_guardian_gave_up_is_let_go_although_its_link_is_still_open() {
    // The test is the guardian, and the stand-in audio runs in this process: it never answers a play.
    let test = Fixture::new(
        false,
        Some(utai_stand_in_audio::Options {
            hold_transport: true,
            ..Default::default()
        }),
    );
    let mut client = test.client("shell");
    test.running(&mut client);
    let play = TransportCommand {
        seq: 0,
        op: TransportOp::Play,
        frame: None,
        r#loop: None,
        stops: None,
    };
    let held = client.send::<TransportCommandMethod>(&play);
    let audio = test.audio.as_ref().unwrap();
    wait_until(
        || {
            audio
                .received()
                .iter()
                .any(|received| matches!(received, utai_stand_in_audio::Received::Transport(_)))
        },
        5,
    );
    // The guardian could not end audio and gave it up. Its process, and so its link, is still there.
    let error = ErrorObject {
        code: "PROC_NOT_ENDING".into(),
        params: serde_json::from_value(json!({"component": "audio"})).unwrap(),
        english_detail: "The process did not end in time after the guardian tried to end it."
            .into(),
    };
    let ended = ProcEnded {
        role: Role("audio".into()),
        instance: "audio".into(),
        pid: Some(std::process::id()),
        exit_code: None,
        exit_code_name: None,
        end_class: None,
        dump_path: None,
        no_dump_reason: None,
        stdio_log_path: None,
        last_log_lines: vec![],
        task_id: None,
        error: Some(error),
    };
    let wait = utai_ipc::SendWait::Until(Instant::now() + Duration::from_secs(5));
    test.guardian
        .sender()
        .send_notification::<ProcEndedMethod>(&ended, wait)
        .unwrap();
    // What was sent may have been carried out.
    let answer = client.answer(&held, 5);
    assert!(
        matches!(&answer, utai_ipc::Envelope::Error { error, .. } if error.data.code == "IPC_PEER_GONE"),
        "{answer:?}"
    );
    let until = Instant::now() + Duration::from_secs(5);
    let status = loop {
        let status = client.notice_until::<EngineStatusMethod>(until);
        if status.state == EngineState::Down {
            break status;
        }
    };
    assert_eq!(status.error.unwrap().code, "PROC_NOT_ENDING");
    let refused = client.call::<TransportCommandMethod>(&play).unwrap_err();
    assert_eq!(refused.data.code, "PROC_NOT_ENDING");
    // Core does not link to it again, which it would do after 100 ms, and so never says that audio runs.
    thread::sleep(Duration::from_secs(1));
    let refused = client.call::<TransportCommandMethod>(&play).unwrap_err();
    assert_eq!(refused.data.code, "PROC_NOT_ENDING");
    let core_log = log_path(&test.run, &test.folder.0);
    let down: Vec<_> = lines(&core_log)
        .into_iter()
        .filter(|line| line["evt"] == "core.audioDown" || line["evt"] == "core.audioUp")
        .collect();
    let events: Vec<_> = down
        .iter()
        .map(|line| line["evt"].as_str().unwrap())
        .collect();
    assert_eq!(events, ["core.audioUp", "core.audioDown"]);
    // Core let the link go because audio stays off, and its line says why.
    assert_eq!(down[1]["code"], "PROC_NOT_ENDING");
    test.shutdown();
}

#[test]
fn audio_of_which_no_process_ever_ran_stays_off_with_the_error_of_its_start() {
    let test = Fixture::new(false, None);
    let mut client = test.client("shell");
    let ended = json!({"role": "audio", "instance": "audio", "lastLogLines": [],
        "error": {"code": "PROC_START_FAILED", "englishDetail": "CreateProcessW failed.",
            "params": {"role": "audio", "call": "CreateProcessW", "os_error": 2}}});
    let ended: ProcEnded = serde_json::from_value(ended).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    test.guardian
        .sender()
        .send_notification::<ProcEndedMethod>(&ended, utai_ipc::SendWait::Until(until))
        .unwrap();
    // The first status is the one from before core heard it, or already this one.
    let failed = |status: EngineStatus| {
        status.state == EngineState::Down
            && status
                .error
                .is_some_and(|error| error.code == "PROC_START_FAILED")
    };
    while !failed(client.notice_until::<EngineStatusMethod>(until)) {}
    let play = TransportCommand {
        seq: 0,
        op: TransportOp::Play,
        frame: None,
        r#loop: None,
        stops: None,
    };
    let refused = client.call::<TransportCommandMethod>(&play).unwrap_err();
    assert_eq!(refused.data.code, "PROC_START_FAILED");
    test.shutdown();
}

#[test]
fn audio_that_stays_off_gives_the_error_of_its_end_to_requests_and_to_the_engine_status() {
    let watchdog = Watchdog::new();
    let run = RunId::generate().unwrap();
    let folder = Folder::new(&run, &watchdog);
    let plan = folder.0.join("plan.json");
    // Audio refuses its options and exits at once, each time that it is started again, before it connects.
    let audio = json!({"role":"audio","instance":"audio","exe":sibling("stand-in-audio.exe"),
        "args":["--export-steps","0"],"connects":true,"restart":"onFailure"});
    let core = json!({"role":"core","instance":"core","exe":env!("CARGO_BIN_EXE_utai-core")});
    let children = json!({"children": [core, audio]});
    fs::write(&plan, serde_json::to_vec(&children).unwrap()).unwrap();
    let mut command = clean_command(sibling("UtaiEditor.exe"));
    command
        .arg("--plan")
        .arg(plan)
        .arg("--app-root")
        .arg(&folder.0)
        .arg("--run-id")
        .arg(run.as_str());
    let guardian = watchdog.spawn(&mut command);
    let logs = folder.0.join("logs");
    let log = logs.join(format!("guardian.{}.0.jsonl", &run.as_str()[..8]));
    let core_log = logs.join(format!("core.{}.0.jsonl", &run.as_str()[..8]));
    let spent =
        |line: &Value| line["evt"] == "proc.ended" && line["code"] == "PROC_RESTART_BUDGET_SPENT";
    wait_until(
        || {
            assert!(
                guardian.0.lock().unwrap().try_wait().unwrap().is_none(),
                "guardian exited before audio was spent"
            );
            lines(&core_log).iter().any(spent)
        },
        30,
    );
    // Core heard every start, end and restart of audio, and the last end says why it stays off.
    let heard: Vec<_> = lines(&core_log)
        .into_iter()
        .filter(|line| {
            line["evt"]
                .as_str()
                .is_some_and(|evt| evt.starts_with("proc."))
        })
        .collect();
    let events: Vec<_> = heard
        .iter()
        .map(|line| line["evt"].as_str().unwrap())
        .collect();
    let round = ["proc.started", "proc.ended", "proc.restarting"];
    let mut expected = round.repeat(3);
    expected.extend(&round[..2]);
    assert_eq!(events, expected);
    let last = heard.last().unwrap();
    assert_eq!(last["lvl"], "warn");
    let parameters = json!({"component": "audio", "restarts": 3, "minutes": 5});
    assert_eq!(last["f"]["error"]["params"], parameters);
    assert!(
        heard[..heard.len() - 1]
            .iter()
            .all(|line| line["lvl"] == "info")
    );
    // A client hears it in the engine status, and a request for audio gets it instead of a wait for a restart.
    let mut client = Client::connect(&run, "shell", None)
        .unwrap_or_else(|error| panic!("core connect failed: {error:?}"));
    let status = client.notice::<EngineStatusMethod>(5);
    assert_eq!(status.state, EngineState::Down);
    assert_eq!(status.error.unwrap().code, "PROC_RESTART_BUDGET_SPENT");
    let play = TransportCommand {
        seq: 0,
        op: TransportOp::Play,
        frame: None,
        r#loop: None,
        stops: None,
    };
    let refused = client.call::<TransportCommandMethod>(&play).unwrap_err();
    assert_eq!(refused.data.code, "PROC_RESTART_BUDGET_SPENT");
    assert_eq!(refused.data.params["component"], "audio");
    let export = ExportStart {
        output_path: folder.0.join("output.wav").to_string_lossy().into_owned(),
        format: ExportFormat::Wav,
        bit_depth: 24,
        sample_format: SampleFormat::Int,
        range_frames: None,
        include_metronome: false,
    };
    let refused = client.call::<ExportStartMethod>(&export).unwrap_err();
    assert_eq!(refused.data.code, "PROC_RESTART_BUDGET_SPENT");
    let started: Vec<_> = lines(&log)
        .into_iter()
        .filter(|line| line["evt"] == "proc.started")
        .map(|line| {
            (
                line["f"]["pid"].as_u64().unwrap() as u32,
                line["f"]["processStartTime"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(started.len(), 5);
    {
        let mut child = guardian.0.lock().unwrap();
        child.kill().expect("TerminateProcess guardian");
    }
    let gone_deadline = Instant::now() + Duration::from_secs(10);
    while started.iter().any(|(pid, time)| alive(*pid, time)) {
        assert!(Instant::now() < gone_deadline, "job children gone deadline");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(guardian.wait_until(gone_deadline).code().is_some());
    drop(client);
    // Let the ended-process streams close before removing the marked test folder.
    thread::sleep(Duration::from_millis(20));
}
