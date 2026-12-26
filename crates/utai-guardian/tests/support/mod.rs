// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(dead_code)] // Every test program uses a part of it.
use serde_json::{Value, json};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
#[cfg(feature = "diag")]
use std::os::windows::process::CommandExt;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    Connection, ConnectionOptions, RunId,
    pipe::{self, PipeName, PipeSuffix},
};
#[cfg(feature = "diag")]
use utai_ipc::{ConnectionEvent, Envelope, Event, SendWait, envelope};
#[cfg(feature = "diag")]
use utai_protocol::methods::Method;
use utai_protocol::{constants::*, types::*};
use windows_sys::Win32::{Foundation::*, System::Threading::*};
pub static HEAVY: Mutex<()> = Mutex::new(());
/// For everything that has to happen, however busy the machine is. Only a test that hangs gets there.
pub const HANG: Duration = Duration::from_secs(60);
/// The same for a whole test, which can wait several times. Then its processes are ended.
pub const TEST_HANG: Duration = HANG.saturating_mul(4);
type HeldChild = Arc<Mutex<Child>>;
fn end_child(child: &mut Child) -> Result<(), String> {
    if child
        .try_wait()
        .map_err(|e| format!("GetExitCodeProcess cleanup: {e}"))?
        .is_none()
    {
        child
            .kill()
            .map_err(|e| format!("TerminateProcess cleanup: {e}"))?;
    }
    let deadline = Instant::now() + HANG;
    while child
        .try_wait()
        .map_err(|e| format!("GetExitCodeProcess after cleanup: {e}"))?
        .is_none()
    {
        if Instant::now() >= deadline {
            return Err("process cleanup deadline".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
fn cleanup_result(result: Result<(), String>) {
    if let Err(error) = result {
        if thread::panicking() {
            eprintln!("{error}");
        } else {
            panic!("{error}");
        }
    }
}
pub struct Guard(pub HeldChild);
impl Guard {
    pub fn alive(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_wait()
            .unwrap()
            .is_none()
    }
    pub fn kill(&self) {
        let mut child = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        cleanup_result(end_child(&mut child));
    }
    pub fn pid(&self) -> u32 {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).id()
    }
    #[cfg(feature = "diag")]
    pub fn start(&self) -> String {
        creation_time(
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_raw_handle(),
        )
    }
    pub fn wait(&self, test: &Test, duration: Duration) -> std::process::ExitStatus {
        let deadline = Instant::now() + duration;
        loop {
            test.check();
            if let Some(status) = self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .try_wait()
                .unwrap()
            {
                return status;
            }
            assert!(Instant::now() < deadline, "process exit deadline");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.kill();
    }
}
pub struct Test {
    registry: Arc<Mutex<Vec<HeldChild>>>,
    failed: Arc<AtomicBool>,
    done: Option<mpsc::Sender<()>>,
    watchdog: Option<thread::JoinHandle<()>>,
}
impl Test {
    pub fn new() -> Self {
        let registry: Arc<Mutex<Vec<HeldChild>>> = Arc::new(Mutex::new(vec![]));
        let failed = Arc::new(AtomicBool::new(false));
        let (done, rx) = mpsc::channel();
        let registry_copy = registry.clone();
        let failed_copy = failed.clone();
        let watchdog = thread::spawn(move || {
            if rx.recv_timeout(TEST_HANG) == Err(mpsc::RecvTimeoutError::Timeout) {
                failed_copy.store(true, Ordering::Release);
                for child in registry_copy
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                {
                    let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Err(error) = end_child(&mut child) {
                        eprintln!("{error}");
                    }
                }
            }
        });
        Self {
            registry,
            failed,
            done: Some(done),
            watchdog: Some(watchdog),
        }
    }
    pub fn check(&self) {
        assert!(
            !self.failed.load(Ordering::Acquire),
            "test watchdog ended this test's processes"
        );
    }
    pub fn spawn(&self, command: &mut Command) -> Guard {
        let child = Arc::new(Mutex::new(
            command.spawn().expect("CreateProcessW test process"),
        ));
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(child.clone());
        Guard(child)
    }
    #[cfg(feature = "diag")]
    pub fn external(&self, args: &[&str], flags: u32) -> std::io::Result<Guard> {
        let child = Command::new(test_child())
            .args(args)
            .creation_flags(flags | CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let child = Arc::new(Mutex::new(child));
        self.registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(child.clone());
        Ok(Guard(child))
    }
}
impl Drop for Test {
    fn drop(&mut self) {
        for child in self
            .registry
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            let mut child = child.lock().unwrap_or_else(PoisonError::into_inner);
            cleanup_result(end_child(&mut child));
        }
        self.done.take();
        if let Some(watchdog) = self.watchdog.take() {
            let _ = watchdog.join();
        }
        if self.failed.load(Ordering::Acquire) && !thread::panicking() {
            panic!("test watchdog ended this test's processes");
        }
    }
}
/// Holds all threads of a process of the test until it is dropped.
pub struct Suspended(OwnedHandle);
#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtSuspendProcess(process: HANDLE) -> NTSTATUS;
    fn NtResumeProcess(process: HANDLE) -> NTSTATUS;
}
impl Suspended {
    pub fn new(pid: u32) -> Self {
        // SAFETY: The pid is that of a running child of the test, and the handle is owned below.
        let raw = unsafe { OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid) };
        assert!(!raw.is_null(), "OpenProcess");
        // SAFETY: A successful open gives a new handle.
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: The handle has the right for this call.
        assert_eq!(unsafe { NtSuspendProcess(process.as_raw_handle()) }, 0);
        Self(process)
    }
}
impl Drop for Suspended {
    fn drop(&mut self) {
        // SAFETY: As above. The process may have ended.
        unsafe { NtResumeProcess(self.0.as_raw_handle()) };
    }
}
pub fn test_child() -> PathBuf {
    test_program("test-child.exe")
}
/// A program of the package utai-test-child.
pub fn test_program(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_UtaiEditor"))
        .parent()
        .unwrap()
        .join(name);
    assert!(
        path.is_file(),
        "{name} is missing; run cargo build -p utai-test-child"
    );
    path
}
pub fn entry(instance: &str, args: &[&str], connects: bool) -> Value {
    json!({"role":"test","instance":instance,"exe":test_child(),"args":args,"connects":connects})
}
/// Captured text without the time at which the guardian read each line.
pub fn untimed(text: &str) -> String {
    text.split_inclusive('\n')
        .map(utai_log::without_time)
        .collect()
}
/// The lines of `lastLogLines` or `logTail` without their times.
pub fn untimed_lines(lines: &Value) -> Vec<String> {
    let lines = lines.as_array().unwrap().iter();
    lines
        .map(|line| utai_log::without_time(line.as_str().unwrap()).into())
        .collect()
}
/// A connected child that does what [`App::command`] tells it.
pub fn commanded(instance: &str) -> Value {
    let commands = format!("{instance}.commands");
    entry(instance, &["connect", "--commands", &commands], true)
}
/// A program that is not ours.
pub fn third_party(instance: &str, args: &[&str]) -> Value {
    let mut entry = entry(instance, args, false);
    entry["exe"] = json!(test_program("test-third-party.exe"));
    entry
}
/// Makes a folder for an app. `name` makes its name of a random number, and is asked again if that name is taken.
pub fn new_root(name: impl Fn(&RunId) -> String) -> PathBuf {
    loop {
        let root = std::env::temp_dir().join(name(&RunId::generate().unwrap()));
        match fs::create_dir(&root) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            made => {
                made.unwrap();
                fs::write(root.join("test-owned"), b"utai-guardian").unwrap();
                return root;
            }
        }
    }
}
pub struct App {
    pub root: PathBuf,
    pub run: RunId,
    pub process: Guard,
}
impl App {
    pub fn start(test: &Test, children: Vec<Value>, diag: bool) -> Self {
        Self::with_env(test, children, diag, &[])
    }
    pub fn with_env(test: &Test, children: Vec<Value>, diag: bool, env: &[(&str, &str)]) -> Self {
        // Short, because the path of the socket in it may have only SOCKET_PATH_MAX_BYTES, also where the folder for
        // temporary files is a deep one.
        let root = new_root(|run| format!("u{}", &run.as_str()[..4]));
        Self::start_in(root, RunId::generate().unwrap(), test, children, diag, env)
    }
    /// Starts the guardian in a folder of [`new_root`], where the test can have put something before.
    pub fn start_in(
        root: PathBuf,
        run: RunId,
        test: &Test,
        children: Vec<Value>,
        diag: bool,
        env: &[(&str, &str)],
    ) -> Self {
        fs::write(
            root.join("plan.json"),
            serde_json::to_vec(&json!({"children":children})).unwrap(),
        )
        .unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_UtaiEditor"));
        // A clean test environment avoids recording any account or machine data
        // when the printEnv mode enumerates all of its inherited variables.
        command.env_clear();
        if let Some(system) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system);
        }
        command
            .args(["--plan"])
            .arg(root.join("plan.json"))
            .arg("--app-root")
            .arg(&root)
            .args(["--run-id", run.as_str()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if diag {
            command.env("UTAI_DIAG", "1");
        }
        for (name, value) in env {
            command.env(name, value);
        }
        let process = test.spawn(&mut command);
        Self { root, run, process }
    }
    pub fn logs(&self) -> Vec<Value> {
        let mut result = Vec::new();
        for path in numbered(&self.root.join("logs"), "guardian.", "jsonl") {
            let text = fs::read_to_string(path).unwrap();
            for line in text
                .split_inclusive('\n')
                .filter(|line| line.ends_with('\n'))
            {
                result.push(serde_json::from_str(line).unwrap());
            }
        }
        result
    }
    pub fn until(&self, test: &Test, predicate: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        self.until_within(test, HANG, predicate)
    }
    pub fn until_within(
        &self,
        test: &Test,
        time: Duration,
        predicate: impl Fn(&[Value]) -> bool,
    ) -> Vec<Value> {
        let deadline = Instant::now() + time;
        loop {
            test.check();
            let lines = self.logs();
            if predicate(&lines) {
                return lines;
            }
            assert!(
                self.process.alive(),
                "guardian exited before expected event"
            );
            assert!(Instant::now() < deadline, "guardian log deadline");
            thread::sleep(Duration::from_millis(10));
        }
    }
    pub fn started(&self, test: &Test, count: usize) -> Vec<Value> {
        self.until(test, |lines| {
            lines.iter().filter(|v| v["evt"] == "proc.started").count() >= count
        })
        .into_iter()
        .filter(|v| v["evt"] == "proc.started")
        .map(|v| v["f"].clone())
        .collect()
    }
    pub fn output_files(&self, instance: &str) -> Vec<PathBuf> {
        numbered(&self.root.join("logs"), &format!("{instance}."), "log")
    }
    /// The captured text of a child as the guardian wrote it, each line with the time at which it was read.
    pub fn timed_output(&self, instance: &str) -> String {
        self.output_files(instance)
            .into_iter()
            .map(|p| fs::read_to_string(p).unwrap())
            .collect()
    }
    /// The captured text of a child without the times, such as `out text`.
    pub fn output(&self, instance: &str) -> String {
        untimed(&self.timed_output(instance))
    }
    /// Gives a child of [`commanded`] one command and returns when the child has taken it. docs/dev/guardian.md lists them.
    pub fn command(&self, test: &Test, instance: &str, command: &str) {
        let line = format!("out command {command}");
        let taken = |output: &str| output.lines().filter(|l| *l == line).count();
        let before = taken(&self.output(instance));
        let mut commands = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join(format!("{instance}.commands")))
            .unwrap();
        commands
            .write_all(format!("{command}\n").as_bytes())
            .unwrap();
        self.output_until(test, instance, |output| taken(output) > before);
    }
    pub fn output_until(
        &self,
        test: &Test,
        instance: &str,
        predicate: impl Fn(&str) -> bool,
    ) -> String {
        let deadline = Instant::now() + HANG;
        loop {
            test.check();
            let text = self.output(instance);
            if predicate(&text) {
                return text;
            }
            assert!(Instant::now() < deadline, "child output deadline");
            thread::sleep(Duration::from_millis(10));
        }
    }
    pub fn stop(&self) {
        self.process.kill();
    }
    pub fn cleanup(self) {
        self.stop();
        assert_eq!(
            fs::read(self.root.join("test-owned")).unwrap(),
            b"utai-guardian"
        );
        remove_folder(&self.root);
    }
    pub fn client(&self, test: &Test, role: &str, pid: u32) -> Connection {
        let stream = self.stream(test);
        Connection::client(
            stream,
            hello(role, pid),
            [],
            Some("guardian"),
            Some(self.run.clone()),
            ConnectionOptions::default(),
        )
        .unwrap()
    }
    pub fn stream(&self, test: &Test) -> pipe::PipeStream {
        let name = PipeName::new(&self.run, PipeSuffix::Guardian);
        let deadline = Instant::now() + HANG;
        loop {
            test.check();
            match pipe::connect(&name, "test", Some("guardian"), Some(deadline)) {
                Ok(stream) => return stream,
                Err(e)
                    if e.params.get("os_error").and_then(Value::as_u64) == Some(2)
                        && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("guardian pipe: {e:?}"),
            }
        }
    }
}
/// Removes a folder whose programs ended. Job termination is asynchronous, so it retries briefly while children release
/// files. No test fails for a folder that stays.
pub fn remove_folder(folder: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if fs::remove_dir_all(folder).is_ok() || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
}
fn numbered(folder: &Path, prefix: &str, extension: &str) -> Vec<PathBuf> {
    let mut paths: Vec<_> = match fs::read_dir(folder) {
        Ok(entries) => entries
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name().unwrap().to_string_lossy().starts_with(prefix)
                    && p.extension().is_some_and(|e| e == extension)
            })
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => panic!("log directory: {e}"),
    };
    paths.sort_by_key(|p| {
        p.file_stem()
            .unwrap()
            .to_string_lossy()
            .rsplit('.')
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    });
    paths
}
pub fn hello(role: &str, pid: u32) -> Hello {
    // SAFETY: The pseudo-handle is valid for this process and is not owned.
    let start = creation_time(unsafe { GetCurrentProcess() });
    Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role(role.into()),
        instance: "outside".into(),
        pid,
        process_start_time: start,
        build_id: "test".into(),
        capabilities: vec![],
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: 10_000_000,
    }
}
pub fn creation_time(handle: HANDLE) -> String {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: Caller holds a valid query handle, and all output structures are live.
    assert_ne!(
        unsafe { GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) },
        0,
        "GetProcessTimes: {}",
        std::io::Error::last_os_error()
    );
    (u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime)).to_string()
}
#[cfg(feature = "diag")]
pub fn ready(connection: &Connection) {
    connection.wait_ready(Some(Instant::now() + HANG)).unwrap();
}
#[cfg(feature = "diag")]
pub fn request<M: Method>(
    connection: &Connection,
    params: &M::Params,
) -> Result<M::Result, utai_ipc::RpcError> {
    request_or_end::<M>(connection, params)
        .unwrap_or_else(|reason| panic!("request ended: {reason:?}"))
}
/// The answer to a request, or the reason why the link ended before it came.
#[cfg(feature = "diag")]
pub fn request_or_end<M: Method>(
    connection: &Connection,
    params: &M::Params,
) -> Result<Result<M::Result, utai_ipc::RpcError>, utai_ipc::EndReason> {
    let deadline = Instant::now() + HANG;
    let sender = connection.sender();
    let id = sender.allocate_request_id().unwrap();
    sender
        .send_request::<M>(id.clone(), params, SendWait::Until(deadline))
        .unwrap();
    loop {
        match connection.next_event(Some(deadline)) {
            Some(ConnectionEvent::Event(Event::Message(
                ref message @ Envelope::Response {
                    id: ref response, ..
                },
            ))) if response == &id => {
                return Ok(Ok(envelope::typed_result::<M>(message, "guardian").unwrap()));
            }
            Some(ConnectionEvent::Event(Event::Message(Envelope::Error {
                id: Some(response),
                error,
            }))) if response == id => return Ok(Err(error)),
            Some(ConnectionEvent::Ended(reason)) => return Err(reason),
            None => panic!("request deadline"),
            _ => {}
        }
    }
}
/// Ends a child of the guardian with this exit code, as a crash with the code does, and waits for its end. `child` are the
/// fields of its `proc.started`. The guardian holds the child, so its pid belongs to nobody else.
pub fn end(child: &Value, code: u32) {
    let pid = child["pid"].as_u64().unwrap().try_into().unwrap();
    // SAFETY: A successful call gives one handle, which this function owns from then on.
    let process = unsafe {
        let raw = OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        assert!(!raw.is_null());
        OwnedHandle::from_raw_handle(raw)
    };
    assert_eq!(
        creation_time(process.as_raw_handle()),
        child["processStartTime"].as_str().unwrap()
    );
    // SAFETY: The handle has the rights for both calls and is held.
    unsafe {
        assert_ne!(TerminateProcess(process.as_raw_handle(), code), 0);
        // Until then Windows can still write a dump of it.
        let ended = WaitForSingleObject(process.as_raw_handle(), HANG.as_millis() as u32);
        assert_eq!(ended, WAIT_OBJECT_0);
    }
}
pub fn ended_fields(app: &App, instance: &str) -> Value {
    app.logs()
        .into_iter()
        .find(|v| v["evt"] == "proc.ended" && v["f"]["instance"] == instance)
        .unwrap()["f"]
        .clone()
}
#[cfg(feature = "diag")]
pub fn grandchild(app: &App, test: &Test, instance: &str) -> (u32, String) {
    let text = app.output_until(test, instance, |s| {
        s.lines().any(|l| l.starts_with("out grandchild "))
    });
    let line = text
        .lines()
        .find(|l| l.starts_with("out grandchild "))
        .unwrap();
    let fields: Vec<_> = line.split_whitespace().collect();
    (fields[2].parse().unwrap(), fields[3].into())
}
#[cfg(feature = "diag")]
pub fn alive(pid: u32, start: &str) -> bool {
    // SAFETY: Open once for identity and synchronization; never used to terminate.
    let raw = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if raw.is_null() {
        let error = std::io::Error::last_os_error().raw_os_error().unwrap();
        assert_eq!(error, 87, "OpenProcess alive check: Win32 {error}");
        return false;
    }
    // SAFETY: This successful OpenProcess transfers one owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    if creation_time(handle.as_raw_handle()) != start {
        return false;
    }
    // SAFETY: The same held handle grants synchronization and binds the identity.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
        WAIT_OBJECT_0 => false,
        WAIT_TIMEOUT => true,
        other => panic!("WaitForSingleObject alive check: {other}"),
    }
}
