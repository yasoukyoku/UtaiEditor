// SPDX-License-Identifier: GPL-3.0-or-later
mod support;
use std::{
    io::Read,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[test]
fn idle_ends_after_its_time_if_it_has_one() {
    for (args, code) in [
        (&["idle", "--exit-after-ms", "300"][..], 0),
        (&["idle", "--exit-after-ms"], 2),
        (&["idle", "--exit-after-ms", "x"], 2),
        (&["idle", "--done-after-ms", "300"], 2),
    ] {
        let from = Instant::now();
        let child = support::Guard::spawn(
            Command::new(env!("CARGO_BIN_EXE_test-child"))
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
        assert_eq!(child.wait().code(), Some(code), "{args:?}");
        assert!(code != 0 || from.elapsed() >= Duration::from_millis(300));
    }
}

/// Runs test-child with these arguments and gives its exit code.
fn code_of(args: &[&str], data: Option<&std::path::Path>) -> Option<i32> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_test-child"));
    command
        .args(args)
        .env_remove("UTAI_DATA_ROOT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(data) = data {
        command.env("UTAI_DATA_ROOT", data);
    }
    support::Guard::spawn(&mut command).wait().code()
}

#[test]
fn fail_first_fails_the_first_starts_in_a_data_folder_and_then_does_its_mode() {
    // A new folder for each run: the starts that an earlier run with the same process id left in its folder would count.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("test-child starts {} {stamp}", std::process::id());
    let data = std::env::temp_dir().join(name);
    std::fs::create_dir(&data).unwrap();
    std::fs::create_dir(data.join("temp")).unwrap();
    let args = ["failFirst", "2", "0x9", "exitCode", "5"];
    let codes: Vec<_> = (0..3).map(|_| code_of(&args, Some(&data))).collect();
    assert_eq!(codes, [Some(9), Some(9), Some(5)]);
    for start in 1..=3 {
        assert!(data.join("temp").join(format!("starts.{start}")).is_file());
    }
    // Without its folder, or with a mode that it cannot take.
    assert_eq!(code_of(&args, None), Some(2));
    let nested: Vec<_> = "failFirst 1 1 failFirst 1 1 exitCode 0"
        .split(' ')
        .collect();
    for args in [
        &["failFirst", "x", "1", "exitCode", "0"][..],
        &["failFirst", "1", "1"],
        &nested[..],
    ] {
        assert_eq!(code_of(args, Some(&data)), Some(2), "{args:?}");
    }
    std::fs::remove_dir_all(&data).unwrap();
}

#[test]
fn the_clock_writer_refuses_options_that_do_not_fit() {
    let run = "--run 0123456789abcdef0123456789abcdef";
    let section = "--section Local\\utai-0123456789abcdef0123456789abcdef-clock-0123456789abcdef";
    for options in [
        format!("--kind static {run} {section}"),
        format!("--kind static {section} {run}"),
        format!("--kind sequence {run} --epoch 1"),
        format!("--kind sequence {section} --notify-ms 1"),
        format!("--kind other {run}"),
        "--kind static".into(),
        run.into(),
    ] {
        let args: Vec<_> = ["clockWriter"]
            .into_iter()
            .chain(options.split(' '))
            .collect();
        assert_eq!(code_of(&args, None), Some(2), "{options}");
    }
}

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
