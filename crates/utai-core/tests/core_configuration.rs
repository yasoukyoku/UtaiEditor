// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{io::Read, process::Stdio, sync::mpsc, thread, time::Duration};
use support::*;
use utai_ipc::RunId;
use utai_protocol::constants::*;

#[test]
fn invalid_configuration_names_the_variable_on_one_stderr_line() {
    let watchdog = Watchdog::new();
    let run = RunId::generate().unwrap();
    let folder = Folder::new(&run, &watchdog);
    let other_run = RunId::generate().unwrap();
    let other_pipe = format!("{PIPE_PREFIX}{other_run}-{PIPE_CORE_SUFFIX}");
    for (key, value) in [
        ("UTAI_RUN_ID", None),
        ("UTAI_ROLE", Some("worker")),
        ("UTAI_PIPE_CORE", Some(other_pipe.as_str())),
        ("UTAI_APP_ROOT", None),
        ("UTAI_APP_ROOT", Some("relative")),
        ("UTAI_DATA_ROOT", None),
        ("UTAI_DATA_ROOT", Some("relative")),
        ("UTAI_LOG_DIR", Some("relative")),
    ] {
        let mut command = core_command(&run, &folder.0, false);
        match value {
            Some(value) => {
                command.env(key, value);
            }
            None => {
                command.env_remove(key);
            }
        }
        command.stderr(Stdio::piped());
        let child = watchdog.spawn(&mut command);
        let mut stderr = child.0.lock().unwrap().stderr.take().unwrap();
        let (send, receive) = mpsc::channel();
        let draining = thread::spawn(move || {
            let mut text = String::new();
            let result = stderr.read_to_string(&mut text);
            let _ = send.send((result, text));
        });
        assert_eq!(child.wait(5).code(), Some(1));
        let (result, text) = receive
            .recv_timeout(Duration::from_secs(5))
            .expect("stderr drain deadline");
        result.unwrap();
        draining.join().unwrap();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains(key));
    }
}

#[test]
fn valid_configuration_without_a_guardian_exits_with_failure() {
    let watchdog = Watchdog::new();
    let run = RunId::generate().unwrap();
    let folder = Folder::new(&run, &watchdog);
    let child = watchdog.spawn(&mut core_command(&run, &folder.0, false));
    assert_eq!(child.wait(15).code(), Some(1));
}
