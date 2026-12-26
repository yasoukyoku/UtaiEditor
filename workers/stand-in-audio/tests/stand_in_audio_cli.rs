// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

/// Only a test that hangs gets there.
const HANG: Duration = Duration::from_secs(90);

struct Guard(Arc<Mutex<Child>>);
fn end_child(child: &mut Child) -> Result<(), String> {
    if child
        .try_wait()
        .map_err(|e| format!("GetExitCodeProcess: {e}"))?
        .is_none()
    {
        child.kill().map_err(|e| format!("TerminateProcess: {e}"))?;
    }
    let until = Instant::now() + HANG;
    while child
        .try_wait()
        .map_err(|e| format!("GetExitCodeProcess cleanup: {e}"))?
        .is_none()
    {
        if Instant::now() >= until {
            return Err("process cleanup deadline exceeded".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
impl Drop for Guard {
    fn drop(&mut self) {
        let mut child = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(error) = end_child(&mut child) {
            if thread::panicking() {
                eprintln!("{error}");
            } else {
                panic!("{error}");
            }
        }
    }
}

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_stand-in-audio"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("UTAI_")
        {
            command.env_remove(key);
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
}
fn run(command: &mut Command) -> (i32, String) {
    use std::io::Read;
    let mut child = command.spawn().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let guard = Guard(Arc::new(Mutex::new(child)));
    let watched = guard.0.clone();
    let (finish, done) = mpsc::channel();
    let watchdog = thread::spawn(move || {
        if done.recv_timeout(HANG + HANG / 2).is_err() {
            if let Err(error) = end_child(&mut watched.lock().unwrap_or_else(|e| e.into_inner())) {
                eprintln!("{error}");
            }
            return false;
        }
        true
    });
    let (drained, received) = mpsc::channel();
    let draining = thread::spawn(move || {
        let mut text = String::new();
        let result = stderr.read_to_string(&mut text);
        let _ = drained.send((result, text));
    });
    let until = Instant::now() + HANG;
    let status = loop {
        if let Some(status) = guard.0.lock().unwrap().try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < until,
            "configuration exit deadline exceeded"
        );
        thread::sleep(Duration::from_millis(10));
    };
    finish.send(()).unwrap();
    assert!(watchdog.join().unwrap(), "watchdog fired");
    // The drain has its own deadline, so that a late exit does not leave it no time.
    let (result, text) = received.recv_timeout(HANG).unwrap();
    result.unwrap();
    draining.join().unwrap();
    assert_eq!(text.lines().count(), 1);
    (status.code().unwrap(), text)
}
fn configured(run: &utai_ipc::RunId) -> Command {
    use utai_protocol::constants::*;
    let mut command = command();
    command.env("UTAI_RUN_ID", run.as_str()).env(
        "UTAI_PIPE_AUDIO",
        format!("{PIPE_PREFIX}{run}-{PIPE_AUDIO_SUFFIX}"),
    );
    command
}
#[test]
fn missing_environment_exits_with_the_configuration_code() {
    assert_eq!(run(&mut command()).0, 2);
}
#[test]
fn mismatched_pipe_and_zero_steps_exit_with_the_configuration_code() {
    let id = utai_ipc::RunId::generate().unwrap();
    let other = utai_ipc::RunId::generate().unwrap();
    use utai_protocol::constants::*;
    assert_eq!(
        run(configured(&id).env(
            "UTAI_PIPE_AUDIO",
            format!("{PIPE_PREFIX}{other}-{PIPE_AUDIO_SUFFIX}")
        ))
        .0,
        2
    );
    assert_eq!(run(configured(&id).args(["--export-steps", "0"])).0, 2);
}
#[test]
fn non_unicode_options_exit_with_the_configuration_code() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let id = utai_ipc::RunId::generate().unwrap();
    assert_eq!(
        run(configured(&id)
            .arg("--export-steps")
            .arg(OsString::from_wide(&[0xd800])))
        .0,
        2
    );
    assert_eq!(
        run(configured(&id).arg(OsString::from_wide(&[0xd800])).arg("1")).0,
        2
    );
}
#[test]
fn listener_start_failure_exits_with_the_runtime_code() {
    let id = utai_ipc::RunId::generate().unwrap();
    let _server =
        utai_stand_in_audio::start(id.clone(), utai_stand_in_audio::Options::default()).unwrap();
    assert_eq!(run(&mut configured(&id)).0, 1);
}
