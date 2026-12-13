// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{
    io::Read,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[test]
fn missing_mode_exits_two() {
    let child = support::Guard::spawn(
        Command::new(env!("CARGO_BIN_EXE_test-child"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped()),
    );
    let mut stderr = child.child.lock().unwrap().stderr.take().unwrap();
    let (sent, received) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut text = String::new();
        let _ = sent.send(stderr.read_to_string(&mut text).map(|_| text));
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        child.check();
        if let Some(status) = child.child.lock().unwrap().try_wait().unwrap() {
            assert_eq!(status.code(), Some(2));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "test-child missing-mode deadline"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        received
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap()
            .trim(),
        "a mode is required"
    );
}
