// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

struct Guard(Arc<Mutex<Child>>);
fn end_child(child: &mut Child) -> Result<(), String> {
    if child
        .try_wait()
        .map_err(|e| format!("GetExitCodeProcess: {e}"))?
        .is_none()
    {
        child.kill().map_err(|e| format!("TerminateProcess: {e}"))?;
    }
    let until = Instant::now() + Duration::from_secs(5);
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

#[test]
fn missing_environment_exits_with_the_configuration_code() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_utai-core"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("UTAI_")
        {
            command.env_remove(key);
        }
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let guard = Guard(Arc::new(Mutex::new(child)));
    let watched = guard.0.clone();
    let (finish, done) = mpsc::channel();
    let watchdog = thread::spawn(move || {
        if done.recv_timeout(Duration::from_secs(60)).is_err() {
            if let Err(error) = end_child(&mut watched.lock().unwrap_or_else(|e| e.into_inner())) {
                eprintln!("{error}");
            }
            return false;
        }
        true
    });
    let until = Instant::now() + Duration::from_secs(5);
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
    assert_eq!(status.code(), Some(1));
}
