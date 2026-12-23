// SPDX-License-Identifier: GPL-3.0-or-later
//! The report window as another process sees it (docs/dev/report-window.md): the one of a guardian that could not start,
//! and that of the process `--report`. Every window is on a desktop that a test makes and never switches to, so no user
//! sees one, and none can take the keyboard of a user. A test without a desktop of its own starts only what shows none.
#![cfg(feature = "diag")]
mod support;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    ffi::{OsStr, c_void},
    fs,
    io::{self, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    process::{self, ChildStdin, Command, Stdio},
    ptr, thread,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, RunId, SendWait,
    pipe::{PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{
    constants::IPC_METHOD_NOT_FOUND,
    methods::*,
    types::{Empty, Shutdown},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode},
        JobObjects::*,
        StationsAndDesktops::*,
        Threading::*,
    },
    UI::WindowsAndMessaging::*,
};

/// How long a test waits for something that has to happen.
const LIMIT: Duration = Duration::from_secs(20);
/// The desktops of these tests begin like this.
const DESKTOP: &str = "utai-guardian-report-";
// What the window says about itself, for screen readers and for this test.
const CLASS: &str = "UtaiEditorReport";
const WORDS: i32 = 200;
const STOP: i32 = 101;
const TRY_AGAIN: i32 = 102;
const LOGS: i32 = 103;
const EXIT: i32 = 104;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.as_ref().encode_wide().chain([0]).collect()
}
fn checked(result: i32, call: &str) {
    assert_ne!(result, 0, "{call}: {}", io::Error::last_os_error());
}
fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// The name of the desktop on which this thread makes its windows and looks for others.
fn desktop() -> String {
    let mut name = [0u16; 128];
    // SAFETY: The buffer has the size that is given, and the handle is not this function's to close.
    checked(
        unsafe {
            GetUserObjectInformationW(
                GetThreadDesktop(GetCurrentThreadId()),
                UOI_NAME,
                name.as_mut_ptr().cast(),
                size_of_val(&name) as u32,
                ptr::null_mut(),
            )
        },
        "GetUserObjectInformationW",
    );
    String::from_utf16_lossy(name.split(|unit| *unit == 0).next().unwrap())
}

/// Runs the test with this name once more in a process of its own, whose desktop nobody sees, with everything that it
/// starts. In that process it returns false, and the test goes on.
fn runs_elsewhere(test: &str) -> bool {
    // An argument that skips no test tells that process what it is.
    if std::env::args().any(|argument| argument == DESKTOP) {
        assert!(desktop().starts_with(DESKTOP), "a user could see this test");
        return false;
    }
    let name = format!("{DESKTOP}{}-{test}", process::id());
    // SAFETY: The names and structures are live. The handles are closed at the end, the job first, which ends every
    // process on the desktop.
    unsafe {
        let made = CreateDesktopW(
            wide(&name).as_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            GENERIC_ALL,
            ptr::null(),
        );
        checked(i32::from(!made.is_null()), "CreateDesktopW");
        let job = OwnedHandle::from_raw_handle(CreateJobObjectW(ptr::null(), ptr::null()));
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        checked(
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            ),
            "SetInformationJobObject",
        );
        let args = [
            "--exact",
            test,
            "--skip",
            DESKTOP,
            "--nocapture",
            "--test-threads=1",
        ];
        let me = std::env::current_exe().unwrap();
        let started = Started::new(&me, &args, &name, None, Some(&job));
        let code = started.code(Duration::from_secs(90));
        drop(job);
        CloseDesktop(made);
        assert_eq!(code, 0, "{test} failed on its desktop; its output is above");
    }
    true
}

/// A process on a desktop that is named. It ends with this value at the latest.
struct Started {
    process: OwnedHandle,
    pid: u32,
}
impl Started {
    /// Without `streams` of this process, `environment` is given, and the process gets no standard streams, as from
    /// Explorer.
    fn new(
        program: &Path,
        args: &[&str],
        desktop: &str,
        environment: Option<&[(&str, &str)]>,
        job: Option<&OwnedHandle>,
    ) -> Self {
        let line = [program.to_str().unwrap()]
            .into_iter()
            .chain(args.iter().copied());
        let line: Vec<_> = line.map(|part| format!("\"{part}\"")).collect();
        let mut line = wide(line.join(" "));
        let mut desktop = wide(desktop);
        let block: Option<Vec<u16>> = environment.map(|values| {
            let system = std::env::var("SystemRoot").unwrap();
            let temp = std::env::var("TEMP").unwrap();
            let fixed = [
                ("SystemRoot", system.as_str()),
                ("TEMP", &temp),
                ("TMP", &temp),
            ];
            let all = fixed.iter().chain(values);
            all.flat_map(|(name, value)| wide(format!("{name}={value}")))
                .chain([0])
                .collect()
        });
        let mut startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop.as_mut_ptr(),
            ..STARTUPINFOW::default()
        };
        let mut info = PROCESS_INFORMATION::default();
        // SAFETY: Every pointer is to a value that outlives the call, the line can be written to, and the block ends
        // with two zeros. The handles of the new process are this function's.
        unsafe {
            if block.is_none() {
                startup.dwFlags = STARTF_USESTDHANDLES;
                startup.hStdOutput = io::stdout().as_raw_handle();
                startup.hStdError = io::stderr().as_raw_handle();
            }
            checked(
                CreateProcessW(
                    ptr::null(),
                    line.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    i32::from(block.is_none()),
                    CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
                    block.map_or(ptr::null(), |block| block.leak().as_ptr().cast::<c_void>()),
                    ptr::null(),
                    &startup,
                    &mut info,
                ),
                "CreateProcessW",
            );
            let process = OwnedHandle::from_raw_handle(info.hProcess);
            let thread = OwnedHandle::from_raw_handle(info.hThread);
            let started = Self {
                process,
                pid: info.dwProcessId,
            };
            if let Some(job) = job {
                checked(
                    AssignProcessToJobObject(job.as_raw_handle(), info.hProcess),
                    "AssignProcessToJobObject",
                );
            }
            assert_ne!(ResumeThread(thread.as_raw_handle()), u32::MAX);
            started
        }
    }
    /// Waits for its end and returns its exit code.
    fn code(&self, limit: Duration) -> u32 {
        let mut code = 0;
        // SAFETY: The handle is held and has every right.
        unsafe {
            let waited =
                WaitForSingleObject(self.process.as_raw_handle(), limit.as_millis() as u32);
            assert_eq!(waited, WAIT_OBJECT_0, "the process does not end");
            checked(
                GetExitCodeProcess(self.process.as_raw_handle(), &mut code),
                "GetExitCodeProcess",
            );
        }
        code
    }
}
impl Drop for Started {
    fn drop(&mut self) {
        // SAFETY: The handle is held. The call fails if the process has ended.
        unsafe { TerminateProcess(self.process.as_raw_handle(), 1) };
    }
}

/// The report window of another process on this desktop.
struct Report(HWND);
impl Report {
    /// Waits until the process has made its window, which can still be hidden.
    fn of(pid: u32) -> Self {
        let class = wide(CLASS);
        Self(until("the process has no report window", || {
            let mut window = ptr::null_mut();
            loop {
                let mut owner = 0;
                // SAFETY: The name and the output are live. The calls only look.
                unsafe {
                    window = FindWindowExW(ptr::null_mut(), window, class.as_ptr(), ptr::null());
                    GetWindowThreadProcessId(window, &mut owner);
                }
                if window.is_null() || owner == pid {
                    return (!window.is_null()).then_some(window);
                }
            }
        }))
    }
    fn is_visible(&self) -> bool {
        // SAFETY: The call only asks.
        unsafe { IsWindowVisible(self.0) != 0 }
    }
    /// The same window once it is on the screen.
    fn shown(self) -> Self {
        until("the report window stays hidden", || {
            self.is_visible().then_some(())
        });
        self
    }
    fn control(&self, id: i32) -> HWND {
        // SAFETY: The call only asks.
        let control = unsafe { GetDlgItem(self.0, id) };
        assert!(!control.is_null(), "there is no control {id}");
        control
    }
    fn words(&self) -> String {
        let mut text = [0u16; 2000];
        // SAFETY: Windows copies the text between the processes, at most as much as is given.
        let length = unsafe {
            SendMessageW(
                self.control(WORDS),
                WM_GETTEXT,
                text.len(),
                text.as_mut_ptr() as isize,
            )
        };
        String::from_utf16(&text[..length as usize]).unwrap()
    }
    fn buttons(&self) -> Vec<i32> {
        [STOP, TRY_AGAIN, LOGS, EXIT]
            .into_iter()
            // SAFETY: The call only asks.
            .filter(|id| unsafe { IsWindowVisible(self.control(*id)) } != 0)
            .collect()
    }
    fn press(&self, id: i32) {
        let (w, l) = (id as usize, self.control(id) as isize);
        // SAFETY: The message is that of a button, whose number and handle it has.
        checked(
            unsafe { PostMessageW(self.0, WM_COMMAND, w, l) },
            "PostMessageW",
        );
    }
    fn close(&self) {
        // SAFETY: The message has no pointers.
        checked(
            unsafe { PostMessageW(self.0, WM_CLOSE, 0, 0) },
            "PostMessageW",
        );
    }
}

/// The events in the logs of one role below this app root, in their order.
fn events(root: &Path, role: &str) -> Vec<Value> {
    let Ok(folder) = fs::read_dir(root.join("logs")) else {
        return vec![];
    };
    let files = folder.map(|entry| entry.unwrap().path());
    let mut lines = vec![];
    for file in files.filter(|file| file.extension() == Some(OsStr::new("jsonl"))) {
        let text = fs::read_to_string(file).unwrap();
        lines.extend(
            text.lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap()),
        );
    }
    lines.retain(|line| line["role"] == role);
    lines
}
fn one<'a>(events: &'a [Value], event: &str) -> &'a Value {
    let mut of = events.iter().filter(|line| line["evt"] == event);
    let found = of
        .next()
        .unwrap_or_else(|| panic!("no {event} in {events:#?}"));
    assert!(of.next().is_none(), "more than one {event}");
    found
}

fn new_folder() -> PathBuf {
    new_root(|run| format!("r{}", &run.as_str()[..4]))
}
fn choose(root: &Path, language: &str) {
    fs::create_dir_all(root.join("config")).unwrap();
    let settings = json!({"format": 1, "values": {"ui.language": language}});
    fs::write(root.join(r"config\settings.json"), settings.to_string()).unwrap();
}
/// A text of the window, in the language with this tag.
fn text(id: &str, language: &str) -> &'static str {
    let rows = include_str!("../src/report/texts.tsv").lines().skip(1);
    let mut rows = rows.map(|row| row.split('\t').collect::<Vec<_>>());
    let tags = rows.next().unwrap();
    let column = tags.iter().position(|tag| *tag == language).unwrap();
    rows.find(|row| row[0] == id).unwrap()[column]
}
const DIAG: Option<&[(&str, &str)]> = Some(&[("UTAI_DIAG", "1")]);

#[test]
fn a_guardian_that_cannot_start_says_so_and_ends_with_1() {
    if runs_elsewhere("a_guardian_that_cannot_start_says_so_and_ends_with_1") {
        return;
    }
    let here = desktop();
    let root = new_folder();
    let program = root.join("UtaiEditor.exe");
    fs::copy(env!("CARGO_BIN_EXE_UtaiEditor"), &program).unwrap();
    let [plan, logs, data] = ["plan.json", "logs", "data"].map(|name| root.join(name));
    let run = RunId::generate().unwrap();
    let args = [
        "--plan",
        plan.to_str().unwrap(),
        "--app-root",
        root.to_str().unwrap(),
        "--run-id",
        run.as_str(),
    ];
    let says = |ids: [&str; 2], language| ids.map(|id| text(id, language)).join("\n");
    // Starts it, reads the window and ends it with the button or the close box.
    let told = |args: &[&str], buttons: &[i32], ends: fn(&Report)| {
        let started = Started::new(&program, args, &here, DIAG, None);
        let report = Report::of(started.pid).shown();
        let words = report.words();
        assert_eq!(report.buttons(), buttons, "{words}");
        ends(&report);
        assert_eq!(started.code(LIMIT), 1);
        words
    };
    let exit: fn(&Report) = |report| report.press(EXIT);
    // Its log says the same as the window, once.
    let logged = |code: &str| {
        let lines = events(&root, "guardian");
        assert_eq!(one(&lines, "guardian.failed")["code"], code);
        let shown = &one(&lines, "report.shown")["f"];
        assert_eq!(
            *shown,
            json!({"state": "not-started", "language": "en", "announced": true})
        );
        fs::remove_dir_all(&logs).unwrap();
    };

    // Somebody has started it by hand. There is no log folder to open.
    choose(&root, "ja");
    let general = ["report-not-started", "report-not-started.detail"];
    assert_eq!(told(&[], &[EXIT], exit), says(general, "ja"));
    assert!(events(&root, "guardian").is_empty());

    // The plan is not there, and then it is damaged. The close box is an exit as well.
    choose(&root, "en");
    let incomplete = says(["report-not-started", "report-refused.detail"], "en");
    assert_eq!(told(&args, &[LOGS, EXIT], exit), incomplete);
    logged("STORAGE_CANNOT_READ");
    fs::write(&plan, "{").unwrap();
    assert_eq!(told(&args, &[LOGS, EXIT], Report::close), incomplete);
    logged("STORAGE_CORRUPT");

    // Another program holds the plan, so the parts of UtaiEditor are all there.
    let mut open = fs::OpenOptions::new();
    let held = open.read(true).share_mode(0).open(&plan).unwrap();
    let words = told(&args, &[LOGS, EXIT], exit);
    assert!(words.starts_with("UtaiEditor could not start\n"));
    assert!(words.contains(plan.to_str().unwrap()), "{words}");
    assert!(words.ends_with(text("error-storage-cannot-read.action", "en")));
    logged("STORAGE_CANNOT_READ");
    drop(held);

    // The name of its pipe is taken. No text of the window is about that, and it still says what helps.
    fs::write(&plan, r#"{"children":[]}"#).unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let taken = PipeListener::new(name, "test", None).unwrap();
    assert_eq!(told(&args, &[LOGS, EXIT], exit), says(general, "en"));
    logged("IPC_CONNECTION_FAILED");
    drop(taken);

    // A file is where the folder for the data has to be.
    fs::remove_dir_all(&data).unwrap();
    fs::write(&data, "").unwrap();
    let words = told(&args, &[LOGS, EXIT], exit);
    let folder = data.join("temp");
    assert!(words.contains(folder.to_str().unwrap()), "{words}");
    fs::remove_dir_all(&logs).unwrap();

    // The log folder cannot be made, so there is nothing to open.
    fs::write(&logs, "").unwrap();
    let words = told(&args, &[EXIT], exit);
    assert!(words.contains(logs.to_str().unwrap()), "{words}");
    remove_folder(&root);
}

/// Whoever gives the arguments is told what is wrong with them. A program that reads the streams gets no window.
#[test]
fn wrong_arguments_are_told_to_the_program_that_gave_them() {
    let test = Test::new(60);
    let mut command = Command::new(env!("CARGO_BIN_EXE_UtaiEditor"));
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let started = test.spawn(&mut command);
    assert_eq!(started.wait(&test, LIMIT).code(), Some(1));
    let mut stderr = started.0.lock().unwrap().stderr.take().unwrap();
    let said = io::read_to_string(&mut stderr).unwrap();
    assert_eq!(said, "--plan is required\n");
}

/// A program that is not there to look would wait for ever.
#[test]
fn a_guardian_that_cannot_start_waits_for_nobody_who_is_not_there() {
    if runs_elsewhere("a_guardian_that_cannot_start_waits_for_nobody_who_is_not_there") {
        return;
    }
    let root = new_folder();
    let plan = root.join("plan.json");
    let args = [
        "--plan",
        plan.to_str().unwrap(),
        "--app-root",
        root.to_str().unwrap(),
    ];
    let program = Path::new(env!("CARGO_BIN_EXE_UtaiEditor"));
    let not_shown = |reason: &[&str]| {
        let lines = events(&root, "guardian");
        assert_eq!(
            one(&lines, "guardian.failed")["code"],
            "STORAGE_CANNOT_READ"
        );
        let why = one(&lines, "report.notShown")["f"]["reason"].clone();
        assert!(reason.contains(&why.as_str().unwrap()), "{why}");
        assert!(lines.iter().all(|line| line["evt"] != "report.shown"));
        fs::remove_dir_all(root.join("logs")).unwrap();
    };
    // Nobody sees this desktop. The window station has no screen where these tests run in a service.
    let started = Started::new(program, &args, &desktop(), Some(&[]), None);
    assert_eq!(started.code(LIMIT), 1);
    not_shown(&["desktop", "windowStation"]);
    // A program has started it, and reads its streams.
    let test = Test::new(60);
    let mut command = Command::new(program);
    command.args(args).env("UTAI_DIAG", "1");
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let started = test.spawn(&mut command);
    assert_eq!(started.wait(&test, LIMIT).code(), Some(1));
    not_shown(&["streams"]);
    remove_folder(&root);
}

/// The libraries of a window cannot start in a session without a desktop. Then that is an error like any other.
#[test]
fn without_a_desktop_the_window_is_an_error_in_the_log() {
    // A process that Windows cannot start may not ask the user what to do about it. The children inherit this.
    // SAFETY: Takes a number.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    let nowhere = "utai-no-such-desktop";
    let program = Path::new(env!("CARGO_BIN_EXE_UtaiEditor"));
    let failed = |root: &Path, role| {
        let lines = events(root, role);
        let failed = one(&lines, "report.failed");
        assert_eq!(failed["code"], "PROC_CALL_FAILED");
        let call = &failed["f"]["error"]["params"]["call"];
        assert_eq!(call, "LoadLibraryExW report window");
    };
    let root = new_folder();
    let plan = root.join("plan.json");
    let args = [
        "--plan",
        plan.to_str().unwrap(),
        "--app-root",
        root.to_str().unwrap(),
    ];
    let started = Started::new(program, &args, nowhere, DIAG, None);
    assert_eq!(started.code(LIMIT), 1);
    failed(&root, "guardian");
    let environment = environment(&root, &RunId::generate().unwrap());
    let environment: Vec<_> = (environment.iter())
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let started = Started::new(program, &["--report"], nowhere, Some(&environment), None);
    assert_eq!(started.code(LIMIT), 1);
    failed(&root, "report");
    remove_folder(&root);
}

/// What the guardian tells a child, as far as the report process needs it.
fn environment(root: &Path, run: &RunId) -> Vec<(&'static str, String)> {
    let root = root.to_str().unwrap();
    vec![
        ("UTAI_ROLE", "report".into()),
        ("UTAI_INSTANCE", "report".into()),
        ("UTAI_RUN_ID", run.to_string()),
        ("UTAI_APP_ROOT", root.into()),
        ("UTAI_LOG_DIR", format!(r"{root}\logs")),
        ("UTAI_DIAG", "1".into()),
    ]
}

/// The process `--report` with a guardian that the test plays.
struct Reporting {
    root: PathBuf,
    process: Guard,
    facts: ChildStdin,
    guardian: Connection,
}
impl Reporting {
    fn start(test: &Test) -> Self {
        let root = new_folder();
        fs::create_dir(root.join("logs")).unwrap();
        choose(&root, "en");
        let run = RunId::generate().unwrap();
        let name = PipeName::new(&run, PipeSuffix::Guardian);
        let mut listener = PipeListener::new(name, "guardian", Some("report")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_UtaiEditor"));
        command.arg("--report").env_clear();
        command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
        command.envs(environment(&root, &run));
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let process = test.spawn(&mut command);
        let facts = process.0.lock().unwrap().stdin.take().unwrap();
        let stream = listener.accept(Some(Instant::now() + LIMIT)).unwrap();
        let guardian = Connection::server(
            stream.expect("the report process does not connect"),
            hello("guardian", process::id()),
            [],
            Some("report"),
            run,
            |hello, _| {
                assert_eq!(
                    (hello.role.0.as_str(), hello.instance.as_str()),
                    ("report", "report")
                );
                Ok(())
            },
            ConnectionOptions::default(),
        );
        let guardian = guardian.unwrap();
        ready(&guardian);
        Self {
            root,
            process,
            facts,
            guardian,
        }
    }
    /// Its window, which has to be on the desktop of this test before it may come up.
    fn window(&self) -> Report {
        Report::of(self.process.pid())
    }
    fn show(&mut self, facts: Value) {
        writeln!(self.facts, "{facts}").unwrap();
    }
    /// Waits for the next notification with this method.
    fn hears(&self, wanted: &str) -> Value {
        let deadline = Instant::now() + LIMIT;
        loop {
            match self.guardian.next_event(Some(deadline)) {
                Some(ConnectionEvent::Event(Event::Message(Envelope::Notification {
                    method,
                    params,
                }))) if method == wanted => return json!(params),
                Some(ConnectionEvent::Ended(reason)) => panic!("the link ended: {reason:?}"),
                None => panic!("no {wanted}"),
                _ => {}
            }
        }
    }
    fn ends_with(&self, test: &Test, code: i32) -> Vec<Value> {
        assert_eq!(self.process.wait(test, LIMIT).code(), Some(code));
        let lines = events(&self.root, "report");
        assert_eq!(
            one(&lines, "report.exiting")["f"],
            json!({"exitCode": code})
        );
        lines
    }
}

#[test]
fn the_report_process_lives_as_long_as_the_guardian_wants() {
    if runs_elsewhere("the_report_process_lives_as_long_as_the_guardian_wants") {
        return;
    }
    let test = Test::new(60);
    let mut reporting = Reporting::start(&test);
    let window = reporting.window();
    // Without a report nothing is on the screen, and it beats all the same.
    let beats = [0, 1].map(|_| reporting.hears(SESSION_HEARTBEAT)["seq"].as_u64().unwrap());
    assert_eq!(beats[1], beats[0] + 1);
    assert!(!window.is_visible());
    // It has nothing to answer, but says so.
    let refused = request::<JobProcessesMethod>(&reporting.guardian, &Empty {});
    assert_eq!(refused.unwrap_err().data.code, IPC_METHOD_NOT_FOUND);
    reporting.show(
        json!({"shell": {"is": "off", "starts": 4, "restarts": 3, "minutes": 5}, "wasOpen": true}),
    );
    let window = window.shown();
    assert!(window.words().contains("3 times within 5 minutes"));
    assert_eq!(window.buttons(), [STOP, TRY_AGAIN, LOGS, EXIT]);
    // A button is for the guardian to act on, so nothing ends here.
    window.press(EXIT);
    until("the press is not in the log", || {
        let lines = events(&reporting.root, "report");
        let pressed = lines.iter().find(|line| line["evt"] == "report.pressed")?;
        assert_eq!(pressed["f"], json!({"button": "exit"}));
        Some(())
    });
    reporting.hears(SESSION_HEARTBEAT);
    let shutdown = Shutdown {
        reason: "a test".into(),
        deadline_ms: 5000,
    };
    let until = SendWait::Until(Instant::now() + LIMIT);
    let sender = reporting.guardian.sender();
    sender
        .send_notification::<SessionShutdownMethod>(&shutdown, until)
        .unwrap();
    reporting.hears(SESSION_DONE);
    let lines = reporting.ends_with(&test, 0);
    let names: Vec<_> = lines
        .iter()
        .map(|line| line["evt"].as_str().unwrap())
        .collect();
    let order = [
        "report.started",
        "crash.capture",
        "report.shown",
        "report.pressed",
        "report.shutdown",
        "link.stats",
        "report.exiting",
    ];
    assert_eq!(names, order);
    remove_folder(&reporting.root);

    // Without its guardian it has no reason to be there.
    let reporting = Reporting::start(&test);
    // Then the handshake is over for both.
    reporting.hears(SESSION_HEARTBEAT);
    reporting.guardian.close(Duration::ZERO);
    one(&reporting.ends_with(&test, 1), "report.guardianEnded");
    remove_folder(&reporting.root);
}

/// A user who has started it by hand gets nothing, and it does not stay.
#[test]
fn the_report_process_does_not_run_without_a_guardian() {
    let test = Test::new(60);
    let mut command = Command::new(env!("CARGO_BIN_EXE_UtaiEditor"));
    command.arg("--report").env_clear();
    command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let started = test.spawn(&mut command);
    assert_eq!(started.wait(&test, LIMIT).code(), Some(1));
    let mut stderr = started.0.lock().unwrap().stderr.take().unwrap();
    let said = io::read_to_string(&mut stderr).unwrap();
    assert_eq!(said, "UTAI_ROLE is required\n");
}

/// A client of UI Automation, as a screen reader is one.
mod reader {
    use super::*;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use windows::{
        Win32::{
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            },
            UI::Accessibility::*,
        },
        core::{Ref, Result, implement},
    };

    #[implement(IUIAutomationEventHandler)]
    struct Hears(Sender<(String, i32)>);
    impl IUIAutomationEventHandler_Impl for Hears_Impl {
        fn HandleAutomationEvent(
            &self,
            sender: Ref<IUIAutomationElement>,
            _: UIA_EVENT_ID,
        ) -> Result<()> {
            let element = sender.ok()?;
            // SAFETY: The element is live during the call.
            let (name, setting) = unsafe {
                (
                    element.CurrentName()?.to_string(),
                    element.GetCurrentPropertyValue(UIA_LiveSettingPropertyId)?,
                )
            };
            // Nobody listens any more once the test has ended.
            let _ = self.0.send((name, i32::try_from(&setting)?));
            Ok(())
        }
    }

    pub struct Reader {
        automation: IUIAutomation,
        heard: Receiver<(String, i32)>,
    }
    impl Reader {
        pub fn of(window: &Report) -> Self {
            let (says, heard) = channel();
            let window = windows::Win32::Foundation::HWND(window.0);
            // SAFETY: The thread has COM from the first call on, and every object is used on it.
            let automation = unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
                let automation: IUIAutomation =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).unwrap();
                let element = automation.ElementFromHandle(window).unwrap();
                let handler: IUIAutomationEventHandler = Hears(says).into();
                automation
                    .AddAutomationEventHandler(
                        UIA_LiveRegionChangedEventId,
                        &element,
                        TreeScope_Subtree,
                        None,
                        &handler,
                    )
                    .unwrap();
                automation
            };
            Self { automation, heard }
        }
        /// The next text that is told, and how.
        pub fn hears(&self, facts: &Value) -> (String, i32) {
            let heard = self.heard.recv_timeout(LIMIT);
            heard.unwrap_or_else(|_| panic!("the text about {facts} was not told"))
        }
        /// Every name in the window and what kind of thing has it.
        pub fn sees(&self, window: &Report) -> Vec<(String, i32)> {
            let window = windows::Win32::Foundation::HWND(window.0);
            // SAFETY: As in `of`.
            unsafe {
                let all = self.automation.CreateTrueCondition().unwrap();
                let root = self.automation.ElementFromHandle(window).unwrap();
                let found = root.FindAll(TreeScope_Children, &all).unwrap();
                (0..found.Length().unwrap())
                    .map(|at| {
                        let element = found.GetElement(at).unwrap();
                        let name = element.CurrentName().unwrap().to_string();
                        (name, element.CurrentControlType().unwrap().0)
                    })
                    .collect()
            }
        }
    }
    impl Drop for Reader {
        fn drop(&mut self) {
            // SAFETY: As in `of`.
            let _ = unsafe { self.automation.RemoveAllEventHandlers() };
        }
    }
    pub const TEXT: i32 = UIA_TextControlTypeId.0;
    pub const BUTTON: i32 = UIA_ButtonControlTypeId.0;
}

#[test]
fn a_screen_reader_hears_every_new_text() {
    if runs_elsewhere("a_screen_reader_hears_every_new_text") {
        return;
    }
    let test = Test::new(60);
    let mut reporting = Reporting::start(&test);
    let window = reporting.window();
    let reader = reader::Reader::of(&window);
    let mut told = BTreeSet::new();
    let refusal = json!({
        "code": "SHELL_RUNTIME_MISSING",
        "params": {"path": r"Voices & more\webview2"},
        "englishDetail": "",
    });
    let off = json!({"is": "off", "starts": 4, "restarts": 3, "minutes": 5});
    for facts in [
        json!({"shell": {"is": "waiting"}, "wasOpen": true, "audioRuns": true}),
        json!({"shell": {"is": "open", "silentMs": 10_000}, "wasOpen": true, "audioRuns": true}),
        json!({"shell": {"is": "starting", "forMs": 10_000}}),
        json!({"shell": off, "wasOpen": true}),
        json!({"shell": off, "startFailed": true}),
        json!({"shell": {"is": "refused"}, "error": refusal}),
        json!({"shell": {"is": "never", "logFolder": true, "incomplete": false}}),
        json!({"shell": {"is": "waiting"}, "ending": true, "shown": true}),
        // The state stays, and its text changes.
        json!({"shell": {"is": "waiting"}, "wasOpen": true, "audioRuns": true}),
        json!({"shell": {"is": "waiting"}, "wasOpen": true, "audioRuns": true, "stop": "failed"}),
    ] {
        reporting.show(facts.clone());
        let (text, setting) = reader.hears(&facts);
        assert_eq!(text, window.words().replace("&&", "&"), "{facts}");
        assert_eq!(setting, 2, "it is not told at once");
        told.insert(text);
    }
    // The first one came twice.
    assert_eq!(told.len(), 9);
    assert!(told.iter().any(|text| text.contains("Voices & more")));
    let seen = reader.sees(&window);
    assert!(seen.contains(&(window.words(), reader::TEXT)), "{seen:?}");
    assert!(
        seen.iter()
            .any(|(name, kind)| name == "Stop playback" && *kind == reader::BUTTON)
    );
    reporting.guardian.close(Duration::ZERO);
    reporting.ends_with(&test, 1);
    remove_folder(&reporting.root);
}
