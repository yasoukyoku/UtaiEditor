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
        "missing {name}; run cargo build -p utai-guardian -p utai-stand-in-audio"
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
                r#loop: None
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
fn command_doc(op: &str, fields: Value) -> DocCommand {
    support::command(op, None, fields)
}
