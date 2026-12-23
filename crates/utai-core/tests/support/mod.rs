// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(dead_code)]
mod peers;
pub use peers::*;
use std::{
    fs,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{Connection, ConnectionEvent, RunId};
use utai_protocol::{constants::*, methods::*, types::*};
use utai_stand_in_audio::{Handle, Options};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

pub type HeldChild = Arc<Mutex<Child>>;
pub struct Guard(pub HeldChild);
impl Guard {
    pub fn wait(&self, seconds: u64) -> ExitStatus {
        self.wait_until(Instant::now() + Duration::from_secs(seconds))
    }
    pub fn wait_until(&self, until: Instant) -> ExitStatus {
        loop {
            if let Some(status) = self.0.lock().unwrap().try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < until, "process exit deadline");
            thread::sleep(Duration::from_millis(10));
        }
    }
    pub fn kill(&self) -> Result<(), String> {
        end_child(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
    pub fn pid(&self) -> u32 {
        self.0.lock().unwrap().id()
    }
    pub fn creation_time(&self) -> String {
        creation_time(self.0.lock().unwrap().as_raw_handle())
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        cleanup_result(self.kill());
    }
}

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
    let deadline = Instant::now() + Duration::from_secs(5);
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

pub fn creation_time(handle: HANDLE) -> String {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: The caller retains the process handle and each output is live.
    assert_ne!(
        unsafe { GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) },
        0,
        "GetProcessTimes failed: {}",
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    );
    (u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime)).to_string()
}

pub struct Watchdog {
    registry: Arc<Mutex<Vec<HeldChild>>>,
    fired: Arc<AtomicBool>,
    done: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Watchdog {
    pub fn new() -> Self {
        let registry: Arc<Mutex<Vec<HeldChild>>> = Arc::default();
        let fired = Arc::new(AtomicBool::new(false));
        let (done, receive) = mpsc::channel();
        let watching = registry.clone();
        let failed = fired.clone();
        let thread = thread::spawn(move || {
            if receive.recv_timeout(Duration::from_secs(60)) == Err(mpsc::RecvTimeoutError::Timeout)
            {
                failed.store(true, Ordering::Release);
                for child in watching.lock().unwrap().iter() {
                    if let Err(error) =
                        end_child(&mut child.lock().unwrap_or_else(|e| e.into_inner()))
                    {
                        eprintln!("{error}");
                    }
                }
            }
        });
        Self {
            registry,
            fired,
            done: Some(done),
            thread: Some(thread),
        }
    }
    pub fn spawn(&self, command: &mut Command) -> Guard {
        let child = Arc::new(Mutex::new(
            command.spawn().expect("CreateProcessW test child"),
        ));
        self.registry.lock().unwrap().push(child.clone());
        Guard(child)
    }
}
impl Drop for Watchdog {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if self.fired.load(Ordering::Acquire) {
            if thread::panicking() {
                eprintln!("watchdog fired");
            } else {
                panic!("watchdog fired");
            }
        }
    }
}

pub struct Folder(pub PathBuf, Arc<AtomicBool>);
impl Folder {
    pub fn new(run: &RunId, watchdog: &Watchdog) -> Self {
        // Short, because one test starts a real guardian here, and the path of the crash socket in an app root may have
        // only CRASH_SOCKET_MAX_BYTES.
        let folder = std::env::temp_dir().join(format!("uc-{}", &run.as_str()[..8]));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test.marker"), b"core test").unwrap();
        Self(folder, watchdog.fired.clone())
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        if !thread::panicking()
            && !self.1.load(Ordering::Acquire)
            && fs::read(self.0.join("test.marker")).ok().as_deref() == Some(b"core test")
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
pub fn clean_command(exe: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(exe);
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
        .stderr(Stdio::null());
    command
}
/// Its data root is `data` in this folder, which is made here, because core does not make it.
pub fn core_command(run: &RunId, folder: &Path, diag: bool) -> Command {
    let data = folder.join("data");
    fs::create_dir_all(&data).unwrap();
    let mut command = clean_command(env!("CARGO_BIN_EXE_utai-core"));
    command
        .env("UTAI_RUN_ID", run.as_str())
        .env("UTAI_ROLE", "core")
        .env("UTAI_INSTANCE", "core-test")
        .env(
            "UTAI_PIPE_GUARDIAN",
            format!("{PIPE_PREFIX}{run}-{PIPE_GUARDIAN_SUFFIX}"),
        )
        .env(
            "UTAI_PIPE_CORE",
            format!("{PIPE_PREFIX}{run}-{PIPE_CORE_SUFFIX}"),
        )
        .env(
            "UTAI_PIPE_AUDIO",
            format!("{PIPE_PREFIX}{run}-{PIPE_AUDIO_SUFFIX}"),
        )
        .env("UTAI_APP_ROOT", folder)
        .env("UTAI_DATA_ROOT", data)
        .env("UTAI_LOG_DIR", folder.join("logs"));
    if diag {
        command.env("UTAI_DIAG", "1");
    }
    command
}
/// Where a core that `core_command` starts has its log.
pub fn log_path(run: &RunId, folder: &Path) -> PathBuf {
    let name = format!("core-test.{}.0.jsonl", &run.as_str()[..8]);
    folder.join("logs").join(name)
}
/// All lines that a core wrote until its end.
pub fn log_lines(run: &RunId, folder: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(log_path(run, folder))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

pub struct Fixture {
    pub run: RunId,
    pub core: Guard,
    pub guardian: Arc<Connection>,
    pub guardian_events: mpsc::Receiver<ConnectionEvent>,
    pub core_hello: Hello,
    pub guardian_ready_at: Instant,
    pub audio: Option<Handle>,
    pub folder: Folder,
    pub watchdog: Watchdog,
}
impl Fixture {
    pub fn new(diag: bool, audio: Option<Options>) -> Self {
        Self::with_command(diag, audio, |_, _| {})
    }
    /// `change` gets the command that starts core, and the folder of the test.
    pub fn with_command(
        diag: bool,
        audio: Option<Options>,
        change: impl FnOnce(&mut Command, &Path),
    ) -> Self {
        let watchdog = Watchdog::new();
        let run = RunId::generate().unwrap();
        let folder = Folder::new(&run, &watchdog);
        let listener = Guardian::listen(&run);
        let audio = audio.map(|options| utai_stand_in_audio::start(run.clone(), options).unwrap());
        let mut command = core_command(&run, &folder.0, diag);
        change(&mut command, &folder.0);
        let core = watchdog.spawn(&mut command);
        let guardian = Guardian::accept(listener, &run);
        Self {
            run,
            core,
            guardian: guardian.connection,
            guardian_events: guardian.events,
            core_hello: guardian.core_hello,
            guardian_ready_at: Instant::now(),
            audio,
            folder,
            watchdog,
        }
    }
    /// Ends core and starts it again in the same run, as the guardian does.
    pub fn restart(&mut self) {
        self.core.kill().unwrap();
        self.guardian.close(Duration::ZERO);
        let listener = Guardian::listen(&self.run);
        let mut command = core_command(&self.run, &self.folder.0, false);
        self.core = self.watchdog.spawn(&mut command);
        let guardian = Guardian::accept(listener, &self.run);
        self.guardian = guardian.connection;
        self.guardian_events = guardian.events;
    }
    pub fn client(&self, role: &str) -> Client {
        Client::connect(&self.run, role, None)
            .unwrap_or_else(|e| panic!("client {role} refused: {e:?}"))
    }
    pub fn running(&self, client: &mut Client) -> EngineStatus {
        self.running_until(client, Instant::now() + Duration::from_secs(5))
    }
    pub fn running_until(&self, client: &mut Client, until: Instant) -> EngineStatus {
        loop {
            let status = client.notice_until::<EngineStatusMethod>(until);
            if status.state == EngineState::Running {
                return status;
            }
        }
    }
    pub fn project(&self, client: &mut Client) -> (String, String) {
        let applied = client
            .call::<DocApplyMethod>(&DocApply {
                client_seq: 1,
                command: command(
                    "project.setFormat",
                    None,
                    serde_json::json!({"sampleRateHz":48000,"bpm":120}),
                ),
            })
            .unwrap();
        assert_eq!(applied.revision, 1);
        let applied = client
            .call::<DocApplyMethod>(&DocApply {
                client_seq: 2,
                command: command(
                    "track.add",
                    None,
                    serde_json::json!({"name":"Audio 1","kind":"audio"}),
                ),
            })
            .unwrap();
        assert_eq!(applied.revision, 2);
        let snapshot = client.call::<DocGetSnapshotMethod>(&Empty {}).unwrap();
        assert_eq!(snapshot.tracks.len(), 1);
        assert_eq!(snapshot.tracks[0].name, "Audio 1");
        let track = snapshot.tracks[0].track_id.clone();
        let source = self
            .folder
            .0
            .join("source.wav")
            .to_string_lossy()
            .into_owned();
        let applied=client.call::<DocApplyMethod>(&DocApply{client_seq:3,command:command("clip.add",None,serde_json::json!({"trackId":track,"sourcePath":source,"sourceStartFrame":0,"timelineStartTick":480,"lengthFrames":48000}))}).unwrap();
        assert_eq!(applied.revision, 3);
        let mut clip = String::new();
        while clip.is_empty() {
            let changed = client.notice::<DocChangedMethod>(5);
            if let Some(changes) = changed.changes
                && changes[0].op == "clip.add"
            {
                clip = changes[0].target_id.clone().unwrap();
            }
        }
        (track, clip)
    }
    pub fn export(&self) -> ExportStart {
        ExportStart {
            output_path: self
                .folder
                .0
                .join("output.wav")
                .to_string_lossy()
                .into_owned(),
            format: ExportFormat::Wav,
            bit_depth: 24,
            sample_format: SampleFormat::Int,
            range_frames: None,
            include_metronome: false,
        }
    }
    pub fn shutdown(&self) {
        self.shutdown_with(0);
    }
    /// Shuts core down, which must say that it is done and end with this code.
    pub fn shutdown_with(&self, code: i32) {
        let until = Instant::now() + Duration::from_secs(4);
        send_shutdown(&self.guardian, 3000);
        assert!(
            is_done(&self.guardian_events, until),
            "session.done deadline"
        );
        assert_eq!(self.core.wait_until(until).code(), Some(code));
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        cleanup_result(self.core.kill());
        self.guardian.close(Duration::ZERO);
        if let Some(audio) = self.audio.as_mut() {
            audio.stop();
        }
    }
}
