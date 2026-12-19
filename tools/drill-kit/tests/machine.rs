// SPDX-License-Identifier: GPL-3.0-or-later

#[test]
fn loopback_ready_and_bounded_stop() {
    let mut recorder =
        utai_drill_kit::recorder::Recorder::start().unwrap_or_else(|error| panic!("{error}"));
    let start = std::time::Instant::now();
    let _recording = recorder.finish().unwrap_or_else(|error| panic!("{error}"));
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn hidden_desktop_is_distinct_and_empty() {
    let run = utai_ipc::RunId::generate().unwrap();
    let mut desktop = utai_drill_kit::desktop::Desktop::create(run.as_str())
        .unwrap_or_else(|error| panic!("{error}"));
    let lists = desktop
        .enumerate()
        .unwrap_or_else(|error| panic!("{error}"));
    assert_ne!(desktop.hidden_name, desktop.own_name);
    assert!(lists[0].windows.is_empty());
    println!(
        "hidden enumeration returned {} error {} callbacks {}",
        lists[0].returned, lists[0].error, lists[0].callbacks
    );
    desktop.close().unwrap_or_else(|error| panic!("{error}"));
}

fn profile() -> std::path::PathBuf {
    let executable = std::env::current_exe().unwrap();
    let folder = executable.parent().unwrap();
    if folder.file_name().is_some_and(|name| name == "out") {
        folder.ancestors().nth(4).unwrap().to_path_buf()
    } else {
        folder.parent().unwrap().to_path_buf()
    }
}
fn console_case(mode: utai_drill_kit::launch::Mode, console: bool) {
    use std::{fs, os::windows::io::AsHandle, time::Duration};
    use utai_drill_kit::{
        desktop::{self, Desktop},
        launch::{self, Spec},
    };
    use utai_harness::{
        Deadline,
        end::{self, ManagedProcess},
        process::command_line,
    };
    let run = utai_ipc::RunId::generate().unwrap();
    let mut desktop = Desktop::create(run.as_str()).unwrap_or_else(|error| panic!("{error}"));
    let folder =
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("desktop-child-{run}"));
    fs::create_dir(&folder).unwrap();
    let program = profile().join("test-child.exe");
    assert!(
        program.is_file(),
        "test-child.exe missing; run tools/ci/run_drill_kit.py --work WORK"
    );
    let args = vec!["idle".into()];
    let command = command_line(program.as_os_str(), &args);
    let environment = utai_harness::process::filtered_environment(std::env::vars_os(), false);
    let input = fs::File::open("NUL").unwrap();
    let output = fs::File::create(folder.join("stdout.log")).unwrap();
    let error = fs::File::create(folder.join("stderr.log")).unwrap();
    let wait = Deadline::after("desktop child", "console evidence", Duration::from_secs(15));
    let spec = Spec {
        program: &program,
        command_line: &command,
        environment: &environment,
        current_dir: &folder,
    };
    let started = launch::streams(
        &spec,
        [input.as_handle(), output.as_handle(), error.as_handle()],
        Some(&desktop.hidden_name),
        mode,
        &wait,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let process = ManagedProcess::watch(started.process, &wait).unwrap();
    loop {
        let text = fs::read_to_string(folder.join("stdout.log")).unwrap();
        if text.contains(if console {
            "console-window present"
        } else {
            "console-window none"
        }) {
            println!(
                "{}",
                if console {
                    "console-window present"
                } else {
                    "console-window none"
                }
            );
            break;
        }
        wait.pause().unwrap();
    }
    let lists = desktop
        .enumerate()
        .unwrap_or_else(|error| panic!("{error}"));
    let windows: Vec<_> = lists.into_iter().flat_map(|list| list.windows).collect();
    if console {
        for window in windows
            .iter()
            .filter(|window| window.pid == process.process().pid)
        {
            println!(
                "class {} desktop {}",
                window.class,
                if window.desktop == desktop.hidden_name {
                    "hidden"
                } else {
                    "own"
                }
            );
        }
        assert_eq!(
            desktop::judge(
                &windows,
                &[(process.process().pid, "test-child.exe".into())],
                0,
                1,
                &desktop.hidden_name,
                &desktop.own_name
            )[0]
            .status,
            utai_drill_kit::Status::Finding
        );
    } else {
        assert!(
            windows
                .iter()
                .all(|window| window.pid != process.process().pid)
        );
    }
    end::through_handle(process.process(), 0, &wait).unwrap();
    drop(process);
    desktop.close().unwrap_or_else(|error| panic!("{error}"));
}
#[test]
fn hidden_child_has_no_console() {
    console_case(utai_drill_kit::launch::Mode::NoConsole, false);
}
#[test]
fn hidden_minimized_console_is_found() {
    console_case(utai_drill_kit::launch::Mode::MinimizedConsole, true);
}
#[test]
#[ignore = "manual: may briefly open a terminal on the visible desktop"]
fn visible_console_handoff_is_found() {
    console_case(utai_drill_kit::launch::Mode::VisibleConsole, true);
}
