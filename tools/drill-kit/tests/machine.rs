// SPDX-License-Identifier: GPL-3.0-or-later

#[test]
fn loopback_ready_and_bounded_stop() {
    let mut recorder =
        utai_drill_kit::recorder::Recorder::start().unwrap_or_else(|error| panic!("{error}"));
    let start = std::time::Instant::now();
    let _recording = recorder.finish().unwrap_or_else(|error| panic!("{error}"));
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

/// This process plays nothing, so whatever the machine plays meanwhile must not be in the recording.
#[test]
fn the_loopback_of_a_process_tree_hears_only_that_tree() {
    let mut recorder = utai_drill_kit::recorder::Recorder::of_tree(std::process::id())
        .unwrap_or_else(|error| panic!("{error}"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let start = std::time::Instant::now();
    let recording = recorder.finish().unwrap_or_else(|error| panic!("{error}"));
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!((recording.rate, recording.channels), (48_000, 2));
    let peak = utai_drill_kit::silence::loudest(recording);
    assert_eq!(peak.unwrap_or_else(|error| panic!("{error}")), 0.0);
}

/// Compares the watch with a reading of this test's own, for each program that has a session at the moment. It makes no
/// sound, and nothing is printed of the programs.
#[test]
fn a_watch_finds_the_sessions_of_the_process_that_it_is_asked_for() {
    use std::collections::BTreeMap;
    use utai_drill_kit::{
        processes::{self, Identity},
        sessions::{Seen, Watch},
    };
    use wasapi::{DeviceEnumerator, Direction, SessionState};
    let watch = |shell| -> Seen {
        let watch = Watch::start(shell).unwrap_or_else(|error| panic!("{error}"));
        let seen = watch.finish().unwrap_or_else(|error| panic!("{error}"));
        assert!(seen.looks > 0 && seen.failed == 0, "{:?}", seen.error);
        seen
    };
    wasapi::initialize_mta().ok().unwrap();
    // The pids that own a session, and whether one of theirs is active.
    let sessions = || {
        let mut owners = BTreeMap::<u32, bool>::new();
        let all = DeviceEnumerator::new().unwrap();
        for device in &all.get_device_collection(Direction::Render).unwrap() {
            let manager = device.unwrap().get_iaudiosessionmanager().unwrap();
            for session in &manager.get_audiosessionenumerator().unwrap() {
                let session = session.unwrap();
                let active = session.get_state().unwrap() == SessionState::Active;
                *owners.entry(session.get_process_id().unwrap()).or_default() |= active;
            }
        }
        owners
    };
    let now = sessions();
    let mut compared = 0;
    for process in processes::snapshot().unwrap_or_else(|error| panic!("{error}")) {
        let Ok(start) = process.start else { continue };
        let pid = process.pid;
        let identity = Identity { pid, start };
        if pid == std::process::id() {
            assert!(watch(identity).owners.is_empty());
        }
        if pid == 0 || !now.contains_key(&pid) {
            continue;
        }
        // A program may begin or end to play between two readings; then the watch is asked once more.
        let agrees = (0..10).any(|_| {
            let before = sessions().get(&pid).copied();
            let seen = watch(identity).owners.get(&identity).copied();
            let steady = before == sessions().get(&pid).copied();
            assert!(!steady || seen == before, "{seen:?} is not {before:?}");
            steady
        });
        assert!(agrees, "the session did not stay as it was during a watch");
        compared += 1;
    }
    assert!(
        compared > 0,
        "no program has a session now; start one that plays something and run this again"
    );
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
        job: None,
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

/// The placements of the stacked case and of the clock cases on a real hidden desktop, with two plain windows of a
/// thread of this test.
#[test]
fn placements_cover_one_window_with_another_and_lay_them_apart() {
    use std::{
        ffi::OsStr,
        os::windows::ffi::OsStrExt,
        ptr,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };
    use utai_drill_kit::desktop::{self, Desktop};
    use windows_sys::Win32::{
        Foundation::GetLastError,
        System::{
            StationsAndDesktops::{
                CloseDesktop, DESKTOP_CREATEWINDOW, DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS,
                GetThreadDesktop, OpenDesktopW, SetThreadDesktop,
            },
            Threading::GetCurrentThreadId,
        },
        UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
            TranslateMessage, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    };
    let run = utai_ipc::RunId::generate().unwrap();
    let mut desktop = Desktop::create(run.as_str()).unwrap_or_else(|error| panic!("{error}"));
    let name: Vec<u16> = OsStr::new(&desktop.hidden_name)
        .encode_wide()
        .chain(Some(0))
        .collect();
    let stop = Arc::new(AtomicBool::new(false));
    let (send, receive) = mpsc::channel();
    let ending = stop.clone();
    // The windows' own thread serves the messages that the placement thread's calls send to them.
    let owner = thread::spawn(move || {
        let last = |call: &'static str| {
            // SAFETY: Read this thread's immediately preceding error.
            (call, unsafe { GetLastError() })
        };
        // SAFETY: Read the id of this new thread.
        let id = unsafe { GetCurrentThreadId() };
        // SAFETY: Borrow this thread's desktop before attaching it to another one.
        let own = unsafe { GetThreadDesktop(id) };
        // SAFETY: A terminated desktop name on this window station; the rights are named.
        let hidden = unsafe {
            OpenDesktopW(
                name.as_ptr(),
                0,
                0,
                DESKTOP_CREATEWINDOW | DESKTOP_READOBJECTS | DESKTOP_WRITEOBJECTS,
            )
        };
        if own.is_null() || hidden.is_null() {
            let _ = send.send(Err(last("GetThreadDesktop or OpenDesktopW")));
            return;
        }
        // SAFETY: This thread owns no window yet.
        if unsafe { SetThreadDesktop(hidden) } == 0 {
            let _ = send.send(Err(last("SetThreadDesktop hidden")));
            return;
        }
        let class: Vec<u16> = OsStr::new("STATIC").encode_wide().chain(Some(0)).collect();
        let mut windows = Vec::new();
        for (x, y) in [(40, 60), (600, 420)] {
            // SAFETY: A system class with null parent, menu and instance; the window belongs to this thread.
            let window = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    class.as_ptr(),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    x,
                    y,
                    480,
                    320,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            if window.is_null() {
                let _ = send.send(Err(last("CreateWindowExW")));
                return;
            }
            windows.push(window);
        }
        // A new window goes to the top of the z-order, so the one created first lies below: it becomes the covering
        // window, which the placement must raise.
        let placed = [windows[1] as isize, windows[0] as isize];
        // The list of the crash matrix, which looks at the desktop of its thread.
        let _ = send.send(Ok((placed, desktop::shown())));
        let mut message = MSG::default();
        while !ending.load(Ordering::SeqCst) {
            // SAFETY: A writable message record; any window of this thread.
            while unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                // SAFETY: The message just removed from this thread's queue.
                unsafe { TranslateMessage(&message) };
                // SAFETY: The same message, for a window of this thread.
                unsafe { DispatchMessageW(&message) };
            }
            thread::sleep(Duration::from_millis(5));
        }
        for window in windows {
            // SAFETY: A window that this thread created.
            unsafe { DestroyWindow(window) };
        }
        // SAFETY: The thread has no window left, so it may return to its own desktop.
        unsafe { SetThreadDesktop(own) };
        // SAFETY: The handle opened above, which no thread uses any longer.
        unsafe { CloseDesktop(hidden) };
    });
    let ([lower, upper], shown) = receive
        .recv_timeout(Duration::from_secs(10))
        .unwrap()
        .unwrap_or_else(|(call, number)| panic!("{call}: Win32 {number}"));
    let is_ours = |window: &desktop::Shown| [lower, upper].contains(&window.handle);
    let shown = shown.unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(shown.iter().filter(|window| is_ours(window)).count(), 2);
    for window in shown.iter().filter(|window| is_ours(window)) {
        assert_eq!(
            (window.pid, window.class.as_str()),
            (std::process::id(), "Static")
        );
    }
    let own_desktop = desktop::shown().unwrap_or_else(|error| panic!("{error}"));
    assert!(!own_desktop.iter().any(is_ours));
    let limit = Duration::from_secs(5);
    // At the start the covering window lies below the other one, and the two do not overlap.
    let start = desktop::place(&desktop.hidden_name, lower, upper, false, limit);
    println!("start {}", start.json());
    assert_eq!(start.failed, None);
    assert_eq!(start.upper_above, Some(false));
    let placed = desktop::place(&desktop.hidden_name, lower, upper, true, limit);
    println!("placed {}", placed.json());
    assert_eq!(placed.problem(), None);
    // The move raised it and laid it exactly on the lower window's rectangle, which did not move.
    assert_eq!(placed.upper_above, Some(true));
    assert_eq!(placed.lower, Some([600, 420, 1080, 740]));
    assert_eq!(placed.upper, placed.lower);
    let checked = desktop::place(&desktop.hidden_name, lower, upper, false, limit);
    assert_eq!(checked.problem(), None);
    assert_eq!(checked.lower, placed.lower);
    // The other way round the covering window lies below: not covered.
    let swapped = desktop::place(&desktop.hidden_name, upper, lower, false, limit);
    assert_eq!(swapped.upper_above, Some(false));
    assert!(swapped.problem().is_some());
    // The clock cases need every window in part free: each one lies above the one before, and the sizes stay.
    desktop::spread(&desktop.hidden_name, &[upper, lower], limit)
        .unwrap_or_else(|error| panic!("{error}"));
    let spread = desktop::place(&desktop.hidden_name, lower, upper, false, limit);
    assert_eq!(spread.upper_above, Some(false));
    assert_eq!(spread.upper, Some([0, 0, 480, 320]));
    assert_eq!(spread.lower, Some([100, 100, 580, 420]));
    stop.store(true, Ordering::SeqCst);
    owner.join().unwrap();
    // Windows that ended give the stale-handle error.
    let error = desktop::spread(&desktop.hidden_name, &[upper], limit).unwrap_err();
    assert!(error.to_string().contains("1400"), "{error}");
    let gone = desktop::place(&desktop.hidden_name, lower, upper, false, limit);
    assert_eq!(gone.failed, Some(("GetWindowRect lower", 1400)));
    desktop.close().unwrap_or_else(|error| panic!("{error}"));
}
