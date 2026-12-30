// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use utai_supervise::{
    Child, EndReport, Job, Process, Spawn, Stopped, TargetError, environment::Environment,
};

/// Limits only against a hang, for one step and for a whole test: a busy machine can take tens of seconds to create a process
/// or to let it go.
const HANG: Duration = Duration::from_secs(60);
const TEST_HANG: Duration = Duration::from_secs(240);

/// Captured text without the time at which each line was read.
fn untimed(text: &str) -> String {
    text.split_inclusive('\n')
        .map(utai_log::without_time)
        .collect()
}

/// Tests run in parallel threads of one process and can read the same clock value, so folder names also count.
static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);

struct Run {
    child: Option<Child>,
    process: Arc<Process>,
    job: Job,
    folder: PathBuf,
    finished: Option<mpsc::Sender<()>>,
    watchdog: Option<thread::JoinHandle<()>>,
    failed: Arc<AtomicBool>,
}
fn cleanup_error(detail: &str) {
    if thread::panicking() {
        eprintln!("{detail}");
    } else {
        panic!("{detail}");
    }
}
impl Run {
    fn start(args: &[&str]) -> Self {
        Self::start_program("test-child.exe", args)
    }
    /// `program` is one of the package utai-test-child.
    fn start_program(program: &str, args: &[&str]) -> Self {
        let folder = std::env::temp_dir().join(format!(
            "supervise start caf\u{e9} {}-{}-{}",
            std::process::id(),
            NEXT_FOLDER.fetch_add(1, Ordering::Relaxed),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test-owned"), b"utai-supervise").unwrap();
        let executable = folder.join("test child caf\u{e9}.exe");
        fs::copy(test_program(program), &executable).unwrap();
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let child = job
            .spawn(&Spawn {
                exe: executable,
                args: args.iter().map(Into::into).collect(),
                current_dir: folder.clone(),
                environment: Environment::default(),
                log_dir: folder.clone(),
                events_on_stdout: false,
                role: "test".into(),
                instance: "child".into(),
                run: "0123456789abcdef0123456789abcdef".into(),
            })
            .expect("CreateProcessW with handle and job lists, and ResumeThread");
        let process = child.process.clone();
        let watched = process.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let timed_out = failed.clone();
        let (finished, until_finished) = mpsc::channel();
        let watchdog = thread::spawn(move || {
            if until_finished.recv_timeout(TEST_HANG) == Err(mpsc::RecvTimeoutError::Timeout) {
                timed_out.store(true, Ordering::Release);
                if let Err(error) = watched.terminate(1) {
                    eprintln!("{error}");
                }
                if let Err(error) = watched.wait_until(Instant::now() + HANG) {
                    eprintln!("{error}");
                }
            }
        });
        Self {
            child: Some(child),
            process,
            job,
            folder,
            finished: Some(finished),
            watchdog: Some(watchdog),
            failed,
        }
    }
    fn wait(&mut self) -> EndReport {
        let child = self.child.take().unwrap();
        let (ended, reports) = mpsc::channel();
        let waiter = thread::spawn(move || {
            let _ = ended.send(child.wait(|_| false));
        });
        let report = reports
            .recv_timeout(HANG)
            .expect("process waiter deadline")
            .unwrap();
        let _ = waiter.join();
        assert!(
            !self.failed.load(Ordering::Acquire),
            "supervision watchdog fired"
        );
        assert!(report.output_error.is_none(), "{:?}", report.output_error);
        report
    }
    fn cleanup(self) {
        assert_eq!(
            fs::read(self.folder.join("test-owned")).unwrap(),
            b"utai-supervise"
        );
        let _ = fs::remove_dir_all(&self.folder);
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        if self.process.is_running().unwrap_or(true)
            && let Err(error) = self.process.terminate(1)
        {
            cleanup_error(&error.to_string());
        }
        match self.process.wait_until(Instant::now() + HANG) {
            Ok(true) => {}
            Ok(false) => cleanup_error("supervised process cleanup deadline"),
            Err(error) => cleanup_error(&error.to_string()),
        }
        self.finished.take();
        if let Some(watchdog) = self.watchdog.take() {
            let _ = watchdog.join();
        }
        if self.failed.load(Ordering::Acquire) && !thread::panicking() {
            panic!("supervision watchdog fired");
        }
    }
}
fn test_child() -> PathBuf {
    test_program("test-child.exe")
}
fn test_program(name: &str) -> PathBuf {
    // Cargo may place hashed test executables below build/<package>/<hash>/out.
    // Recognize both Cargo layouts, and inspect only the profile folder.
    let this = std::env::current_exe().unwrap();
    let folder = this.parent().unwrap();
    let profile = if folder.file_name().is_some_and(|name| name == "out") {
        let build = folder.ancestors().nth(3).expect("Cargo artifact layout");
        assert_eq!(build.file_name().unwrap(), "build", "Cargo artifact layout");
        build.parent().unwrap()
    } else {
        assert_eq!(folder.file_name().unwrap(), "deps", "Cargo artifact layout");
        folder.parent().unwrap()
    };
    let path = profile.join(name);
    assert!(
        path.is_file(),
        "{name} is missing; run cargo build -p utai-test-child"
    );
    path
}
#[test]
fn suspended_creation_in_the_job_with_a_handle_list_and_resume_run_the_parser() {
    let mut run = Run::start(&[]);
    let report = run.wait();
    assert_eq!(report.exit_code, 2);
    assert!(
        report
            .last_log_lines
            .iter()
            .any(|line| utai_log::without_time(line) == "err a mode is required")
    );
    run.cleanup();
}
#[test]
fn first_check_captures_both_streams_and_ends_before_the_grace() {
    let mut run = Run::start(&["idle"]);
    let members = run.job.members().expect("QueryInformationJobObject");
    assert!(members.iter().any(|member| member.pid == run.process.pid()
        && member.process_start_time == run.process.process_start_time()
        && member.in_our_job));
    let path = run.folder.join("child.01234567.stdio.0.log");
    let deadline = Instant::now() + HANG;
    loop {
        let output = untimed(&fs::read_to_string(&path).unwrap());
        if output.contains("out console-window none\n") && output.contains("err idle ready\n") {
            break;
        }
        assert!(Instant::now() < deadline, "both output streams deadline");
        thread::sleep(Duration::from_millis(10));
    }
    run.process
        .terminate(7)
        .expect("TerminateProcess held child");
    // The session is asked once the output is over or the grace for it is.
    let mut is_early = false;
    let child = run.child.take().unwrap();
    let report = child.wait(|grace| {
        is_early = Instant::now() < grace;
        false
    });
    let report = report.unwrap();
    assert!(is_early, "end report used the drain grace");
    assert!(report.output_error.is_none(), "{:?}", report.output_error);
    assert_eq!(report.exit_code, 7);
    for line in ["out console-window none", "err idle ready"] {
        let mut kept = report.last_log_lines.iter();
        assert!(kept.any(|kept| utai_log::without_time(kept) == line));
    }
    run.cleanup();
}
#[test]
fn closing_the_job_ends_its_members() {
    let mut run = Run::start(&["idle"]);
    // The member's job is closed here; the run keeps an empty one in its place.
    drop(std::mem::replace(
        &mut run.job,
        Job::new().expect("CreateJobObjectW and SetInformationJobObject"),
    ));
    assert!(
        run.process
            .wait_until(Instant::now() + HANG)
            .expect("WaitForSingleObject member"),
        "member outlived its closed job"
    );
    run.wait();
    run.cleanup();
}

#[test]
fn a_job_inside_another_one_ends_alone_and_what_its_processes_held_is_free_once_they_have_ended() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut run = Run::start(&["idle"]);
    let held = run.folder.join("held");
    let folder = run.folder.join("inner");
    // Not once only, because the order in which Windows takes a process apart is what counts.
    for _ in 0..10 {
        let deadline = Instant::now() + HANG;
        let inner = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        assert!(inner.is_empty().unwrap());
        fs::create_dir_all(&folder).unwrap();
        let spec = Spawn {
            exe: test_program("test-third-party.exe"),
            args: ["tree", "1", "hold", held.to_str().unwrap()]
                .map(Into::into)
                .into(),
            current_dir: folder.clone(),
            environment: Environment::default(),
            log_dir: folder.clone(),
            events_on_stdout: false,
            role: "test".into(),
            instance: "inner".into(),
            run: "0123456789abcdef0123456789abcdef".into(),
        };
        let (child, suspended) = run
            .job
            .create(&spec, Some(&inner))
            .expect("CreateProcessW with two jobs");
        suspended.run().expect("ResumeThread");
        while !child
            .last_log_lines()
            .iter()
            .any(|line| line.contains("holds"))
        {
            assert!(Instant::now() < deadline, "nothing holds the file");
            thread::sleep(Duration::from_millis(5));
        }
        let known = child.process.pid();
        let below = inner.open_others(|pid| pid == known).unwrap();
        // The other one can be its console host.
        let name = |process: &Process| process.image_name().unwrap();
        let ours: Vec<_> = below
            .iter()
            .filter(|process| name(process) == "test-third-party.exe")
            .collect();
        assert_eq!(ours.len(), 1);
        assert_eq!(ours[0].exit_code(), Ok(None));
        let outer = run.job.open_others(|_| false).unwrap();
        for pid in [run.process.pid(), known, ours[0].pid()] {
            assert!(outer.iter().any(|process| process.pid() == pid), "{pid}");
        }
        let open = || {
            let mut options = fs::OpenOptions::new();
            options.write(true).share_mode(0).open(&held)
        };
        assert_eq!(open().unwrap_err().raw_os_error(), Some(32));
        inner.terminate(7).unwrap();
        assert!(ours[0].wait_until(deadline).unwrap());
        // Not before: the job no longer counts a process that still closes its files.
        open().expect("the file is still held");
        assert_eq!(ours[0].exit_code(), Ok(Some(7)));
        assert!(ours[0].image_name().is_err());
        assert_eq!(child.wait_exit(), Ok(7));
        drop((below, outer));
        while !inner.is_empty().unwrap() {
            assert!(Instant::now() < deadline, "the inner job is not empty");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(run.process.is_running().unwrap());
    }
    run.process.terminate(1).unwrap();
    run.wait();
    run.cleanup();
}

#[test]
fn a_member_gets_the_missing_flag_of_its_error_mode_and_nothing_else() {
    // The process sets 0x1, waits for a change and says what it found, twice. Seen from outside this flag is the other way
    // round, so a constant value would change it.
    let mut run = Run::start_program("test-third-party.exe", &["clearMode", "0x1"]);
    let path = run.folder.join("child.01234567.stdio.0.log");
    let said = |expected: &[&str]| {
        let deadline = Instant::now() + HANG;
        loop {
            let output = untimed(&fs::read_to_string(&path).unwrap());
            let modes: Vec<_> = output
                .lines()
                .filter_map(|line| line.strip_prefix("out error-mode "))
                .collect();
            if modes.len() >= expected.len() {
                return assert_eq!(modes, expected);
            }
            assert!(Instant::now() < deadline, "error mode deadline: {modes:?}");
            thread::sleep(Duration::from_millis(10));
        }
    };
    // Headless console hosts can be in the job as well.
    let repaired = || {
        let pass = run
            .job
            .repair_error_modes()
            .expect("QueryInformationJobObject");
        assert!(pass.failed.is_empty(), "{:?}", pass.failed);
        let mut pass = pass.repaired.into_iter();
        pass.find(|one| one.pid == run.process.pid())
            .map(|one| one.image_name)
    };
    let name = Some("test child caf\u{e9}.exe".to_owned());
    said(&["0x0001"]);
    assert_eq!(repaired(), Some(name.clone()));
    said(&["0x0001", "0x0003", "0x0001"]);
    assert_eq!(repaired(), Some(name));
    said(&["0x0001", "0x0003", "0x0001", "0x0003"]);
    // Nothing is missing any more.
    assert_eq!(repaired(), None);
    run.process.terminate(1).unwrap();
    run.wait();
    run.cleanup();
}

#[test]
fn a_process_that_is_held_or_debugged_is_stopped() {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        Foundation::{HANDLE, NTSTATUS},
        System::{
            Diagnostics::Debug::{
                DebugActiveProcess, DebugActiveProcessStop, DebugSetProcessKillOnExit,
            },
            Threading::{OpenProcess, PROCESS_SUSPEND_RESUME},
        },
    };
    #[link(name = "ntdll", kind = "raw-dylib")]
    unsafe extern "system" {
        fn NtSuspendProcess(process: HANDLE) -> NTSTATUS;
        fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
    }
    let mut run = Run::start(&["idle"]);
    let pid = run.process.pid();
    let stopped = || run.process.stopped().expect("questions about the child");
    assert_eq!(stopped(), None);
    // SAFETY: The pid is that of the child, whose handle the run holds, and the result is owned.
    let child = unsafe {
        let raw = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
        assert!(!raw.is_null(), "OpenProcess");
        OwnedHandle::from_raw_handle(raw)
    };
    // SAFETY: The handle has the right for these calls.
    unsafe {
        assert_eq!(NtSuspendProcess(child.as_raw_handle()), 0);
        assert_eq!(stopped(), Some(Stopped::Suspended));
        assert_eq!(NtResumeProcess(child.as_raw_handle()), 0);
    }
    assert_eq!(stopped(), None);
    // SAFETY: This thread stays the debugger until it lets the child go, and the child would outlive it.
    unsafe {
        assert_ne!(DebugActiveProcess(pid), 0, "DebugActiveProcess");
        assert_ne!(DebugSetProcessKillOnExit(0), 0);
        assert_eq!(stopped(), Some(Stopped::Debugger));
        assert_ne!(DebugActiveProcessStop(pid), 0, "DebugActiveProcessStop");
    }
    assert_eq!(stopped(), None);
    run.process.terminate(1).unwrap();
    run.wait();
    run.cleanup();
}

#[test]
fn a_process_is_loading_until_its_own_code_runs() {
    // The program needs a library, and that file is held, so the loader waits for it as for a slow disk.
    let folder = std::env::temp_dir().join(format!("supervise loader {}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let [program, library] =
        ["test-missing-dll.exe", "utai_test_missing.dll"].map(|name| folder.join(name));
    fs::copy(test_program("test-missing-dll.exe"), &program).unwrap();
    // What is in it does not matter: the loader has to open it first.
    fs::copy(test_child(), &library).unwrap();
    let mut holder = Run::start(&["holdFile", library.to_str().unwrap()]);
    let until_it_says = |line: &str| {
        let deadline = Instant::now() + HANG;
        let said = |lines: Vec<String>| {
            lines
                .iter()
                .any(|kept| utai_log::without_time(kept) == line)
        };
        while !said(holder.child.as_ref().unwrap().last_log_lines()) {
            assert!(Instant::now() < deadline, "the holder does not say {line}");
            thread::sleep(Duration::from_millis(10));
        }
    };
    until_it_says("out holds");
    let spec = Spawn {
        exe: program,
        args: Vec::new(),
        current_dir: folder.clone(),
        environment: Environment::default(),
        log_dir: folder.clone(),
        events_on_stdout: false,
        role: "test".into(),
        instance: "waits".into(),
        run: "0123456789abcdef0123456789abcdef".into(),
    };
    let (child, suspended) = holder.job.create(&spec, None).unwrap();
    let process = child.process.clone();
    // It has not begun.
    assert_eq!(process.is_loading(), Ok(true));
    suspended.run().unwrap();
    until_it_says("out wanted");
    assert_eq!(process.is_loading(), Ok(true));
    assert_eq!(process.is_running(), Ok(true));
    // This one has said something.
    assert_eq!(holder.process.is_loading(), Ok(false));

    process.terminate(1).unwrap();
    holder.process.terminate(1).unwrap();
    let deadline = Instant::now() + HANG;
    assert!(process.wait_until(deadline).unwrap());
    process
        .is_loading()
        .expect_err("a process that has ended has no memory");
    holder.wait();
    holder.cleanup();
    drop(child);
    let _ = fs::remove_dir_all(&folder);
}

#[test]
fn a_member_is_opened_only_with_its_own_start_time_and_while_it_runs() {
    let mut run = Run::start(&["idle"]);
    let (pid, start) = (run.process.pid(), run.process.process_start_time());
    let opened = run.job.open_member(pid, &start).unwrap();
    assert_eq!((opened.pid(), opened.process_start_time()), (pid, start));
    let start = opened.process_start_time();
    let other = (start.parse::<u64>().unwrap() + 1).to_string();
    assert!(matches!(
        run.job.open_member(pid, &other),
        Err(TargetError::Mismatch)
    ));
    // Another job does not have it.
    let empty = Job::new().unwrap();
    assert!(matches!(
        empty.open_member(pid, &start),
        Err(TargetError::NotInJob)
    ));
    run.process.terminate(1).unwrap();
    run.wait();
    // The handle that is held keeps the pid, but the process has ended.
    assert!(matches!(
        run.job.open_member(pid, &start),
        Err(TargetError::Mismatch)
    ));
    run.cleanup();
}

#[test]
fn more_than_thirty_two_live_members_keep_every_creation_time() {
    let mut run = Run::start(&["idle"]);
    let mut children = Vec::new();
    for index in 1..40 {
        children.push(
            run.job
                .spawn(&Spawn {
                    exe: test_child(),
                    args: vec!["idle".into()],
                    current_dir: run.folder.clone(),
                    environment: Environment::default(),
                    log_dir: run.folder.clone(),
                    events_on_stdout: false,
                    role: "test".into(),
                    instance: format!("child-{index}"),
                    run: "0123456789abcdef0123456789abcdef".into(),
                })
                .expect("CreateProcessW in the job for forty members"),
        );
    }
    let snapshot = run
        .job
        .members_with_skips()
        .expect("QueryInformationJobObject for forty members");
    assert!(snapshot.skipped.is_empty(), "{:?}", snapshot.skipped);
    // Headless console hosts can also join the job. Check all forty held identities,
    // and require every returned identity to be unique and have a creation time.
    assert!(snapshot.members.len() >= 40);
    let unique: std::collections::BTreeSet<_> = snapshot.members.iter().map(|m| m.pid).collect();
    assert_eq!(unique.len(), snapshot.members.len());
    assert!(snapshot.members.iter().all(|m| {
        m.process_start_time
            .parse::<u64>()
            .is_ok_and(|time| time != 0)
    }));
    for process in std::iter::once(&run.process).chain(children.iter().map(|c| &c.process)) {
        let member = snapshot
            .members
            .iter()
            .find(|m| m.pid == process.pid())
            .expect("every live member listed");
        assert_eq!(member.process_start_time, process.process_start_time());
        assert!(member.private_bytes.is_some());
        assert!(member.errors.is_empty(), "{:?}", member.errors);
        if process.pid() != run.process.pid() {
            assert_eq!(member.image_name.as_deref(), Some("test-child.exe"));
        }
        process.terminate(0).expect("TerminateProcess held member");
    }
    let until = Instant::now() + HANG;
    for child in children {
        assert!(
            child
                .process
                .wait_until(until)
                .expect("WaitForSingleObject held member"),
            "forty member exit deadline"
        );
        assert_eq!(child.wait(|_| false).unwrap().exit_code, 0);
    }
    run.wait();
    run.cleanup();
}

#[test]
fn private_bytes_are_private_usage_rather_than_working_set() {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::*};
    fn read(handle: &OwnedHandle) -> (u64, u64) {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        // SAFETY: The held limited-query handle and correctly sized EX buffer remain live.
        assert_ne!(
            unsafe {
                K32GetProcessMemoryInfo(handle.as_raw_handle(), (&raw mut memory).cast(), memory.cb)
            },
            0,
            "K32GetProcessMemoryInfo: Win32 {}",
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
        );
        (memory.PrivateUsage as u64, memory.WorkingSetSize as u64)
    }
    let mut run = Run::start(&["idle"]);
    // SAFETY: Query only; ownership of the returned non-inheritable handle is taken below.
    let raw = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            run.process.pid(),
        )
    };
    assert!(
        !raw.is_null(),
        "OpenProcess: Win32 {}",
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    );
    // SAFETY: OpenProcess returned a newly owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let until = Instant::now() + HANG;
    loop {
        let before = read(&handle);
        let members = run
            .job
            .members()
            .expect("QueryInformationJobObject and member queries");
        let after = read(&handle);
        if before == after {
            let member = members.iter().find(|m| m.pid == run.process.pid()).unwrap();
            assert!(member.errors.is_empty(), "{:?}", member.errors);
            assert_eq!(member.private_bytes, Some(before.0));
            assert_ne!(member.private_bytes, Some(before.1));
            break;
        }
        assert!(
            Instant::now() < until,
            "stable PrivateUsage and WorkingSetSize deadline"
        );
        thread::sleep(Duration::from_millis(5));
    }
    run.process
        .terminate(0)
        .expect("TerminateProcess held idle child");
    run.wait();
    run.cleanup();
}
#[test]
fn zero_length_write_does_not_end_the_output_drain() {
    let mut run = Run::start(&["zeroWrite"]);
    let report = run.wait();
    assert_eq!(report.exit_code, 0);
    let text = fs::read_to_string(&report.stdio_log_path).unwrap();
    assert!(text.len() > 70000);
    // The line has the time at which it was read in front of it.
    let last = text.lines().last().unwrap();
    let time = last.get(..utai_log::TIMESTAMP_BYTES);
    assert!(time.is_some_and(utai_log::is_timestamp), "{last}");
    assert_eq!(utai_log::without_time(last), "out zeroWrite done");
    let kept = report.last_log_lines.last().unwrap();
    assert_eq!(utai_log::without_time(kept), "out zeroWrite done");
    run.cleanup();
}
