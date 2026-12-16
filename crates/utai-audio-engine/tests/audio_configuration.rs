// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{io::Read, process::Stdio, sync::mpsc, thread, time::Duration};
use support::*;
use utai_ipc::RunId;
use utai_protocol::constants::*;
#[test]
fn invalid_environment_and_arguments_emit_one_stderr_line() {
    let watchdog = Watchdog::new();
    let run = RunId::generate().unwrap();
    let folder = Folder::new(&run, &watchdog);
    let other = RunId::generate().unwrap();
    let bad_pipe = format!("{PIPE_PREFIX}{other}-{PIPE_AUDIO_SUFFIX}");
    let tap = folder.0.join("tap.wav");
    let tap = tap.to_str().unwrap();
    for (key, value, args, expected) in [
        ("UTAI_RUN_ID", None, vec![], "UTAI_RUN_ID"),
        ("UTAI_ROLE", Some("worker"), vec![], "UTAI_ROLE"),
        (
            "UTAI_PIPE_AUDIO",
            Some(bad_pipe.as_str()),
            vec![],
            "UTAI_PIPE_AUDIO",
        ),
        ("UTAI_ROLE", Some("audio"), vec!["--unknown"], "--unknown"),
        (
            "UTAI_ROLE",
            Some("audio"),
            vec!["--output", "bad"],
            "--output requires default, null or id:<endpoint id>",
        ),
        (
            "UTAI_ROLE",
            Some("audio"),
            vec!["--output", "id:"],
            "--output requires default, null or id:<endpoint id>",
        ),
        (
            "UTAI_ROLE",
            Some("audio"),
            vec!["--output", "null:48000:2"],
            "--output null:<rate>:<channels> is unavailable because diagnostics are off",
        ),
        (
            "UTAI_ROLE",
            Some("audio"),
            vec!["--tap", tap],
            "--tap is unavailable because diagnostics are off",
        ),
    ] {
        let mut command = audio_command(&run, &folder.0, false);
        if let Some(value) = value {
            command.env(key, value);
        } else {
            command.env_remove(key);
        }
        command.args(args).stderr(Stdio::piped());
        let child = watchdog.spawn(&mut command);
        let mut stderr = child.0.lock().unwrap().stderr.take().unwrap();
        let (send, receive) = mpsc::channel();
        let drain = thread::spawn(move || {
            let mut text = String::new();
            let result = stderr.read_to_string(&mut text);
            let _ = send.send((result, text));
        });
        assert_eq!(child.wait(5).code(), Some(1));
        let (result, text) = receive
            .recv_timeout(Duration::from_secs(5))
            .expect("stderr drain deadline");
        result.unwrap();
        drain.join().unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains(expected));
    }
}
#[test]
fn valid_configuration_without_guardian_exits_one() {
    let watchdog = Watchdog::new();
    let run = RunId::generate().unwrap();
    let folder = Folder::new(&run, &watchdog);
    let child = watchdog.spawn(&mut audio_command(&run, &folder.0, false));
    assert_eq!(child.wait(15).code(), Some(1));
}
