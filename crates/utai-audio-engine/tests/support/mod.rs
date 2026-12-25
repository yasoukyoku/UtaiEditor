// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(dead_code)]
use std::{
    collections::VecDeque,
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
use utai_ipc::{
    Connection, ConnectionEvent, ConnectionOptions, Envelope, Event, Id, RpcError, RunId, SendWait,
    envelope,
    pipe::{self, PipeListener, PipeName, PipeSuffix},
};
use utai_protocol::{constants::*, methods::*, types::*};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

/// For everything that has to happen, however busy the machine is. Only a test that hangs gets there.
pub const HANG: Duration = Duration::from_secs(60);

pub type HeldChild = Arc<Mutex<Child>>;
pub struct Guard(pub HeldChild);
impl Guard {
    pub fn wait(&self) -> ExitStatus {
        self.wait_until(Instant::now() + HANG)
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
    pub fn runs(&self) -> bool {
        self.0.lock().unwrap().try_wait().unwrap().is_none()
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
        Self::with_limit(Duration::from_secs(90))
    }
    pub fn with_limit(limit: Duration) -> Self {
        let registry: Arc<Mutex<Vec<HeldChild>>> = Arc::default();
        let fired = Arc::new(AtomicBool::new(false));
        let (done, receive) = mpsc::channel();
        let watching = registry.clone();
        let failed = fired.clone();
        let thread = thread::spawn(move || {
            if receive.recv_timeout(limit) == Err(mpsc::RecvTimeoutError::Timeout) {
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
        let folder = std::env::temp_dir().join(format!("audio-test-{run}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("test.marker"), b"audio test").unwrap();
        Self(folder, watchdog.fired.clone())
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        if !thread::panicking()
            && !self.1.load(Ordering::Acquire)
            && fs::read(self.0.join("test.marker")).ok().as_deref() == Some(b"audio test")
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
pub fn audio_command(run: &RunId, folder: &Path, diag: bool) -> Command {
    let mut command = clean_command(env!("CARGO_BIN_EXE_audio"));
    command
        .env("UTAI_RUN_ID", run.as_str())
        .env("UTAI_ROLE", "audio")
        .env("UTAI_INSTANCE", "audio-test")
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
        .env("UTAI_LOG_DIR", folder.join("logs"));
    if diag {
        command.env("UTAI_DIAG", "1");
    }
    command
}
/// Where an audio process that `audio_command` starts has its first log file.
pub fn log_path(run: &RunId, folder: &Path) -> PathBuf {
    let name = format!("audio-test.{}.0.jsonl", &run.as_str()[..8]);
    folder.join("logs").join(name)
}
/// Complete lines of the first log file; a live writer may leave a partial last line.
pub fn log_lines(run: &RunId, folder: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(log_path(run, folder))
        .unwrap()
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

pub struct Client {
    pub connection: Arc<Connection>,
    pub events: mpsc::Receiver<ConnectionEvent>,
    pub saved: VecDeque<Envelope>,
}
impl Client {
    pub fn connect(run: &RunId, role: &str, pid: Option<u32>) -> Result<Self, utai_ipc::SendError> {
        Self::connect_with_limit(run, role, pid, MAX_MESSAGE_BYTES as u32)
    }
    pub fn connect_with_limit(
        run: &RunId,
        role: &str,
        pid: Option<u32>,
        limit: u32,
    ) -> Result<Self, utai_ipc::SendError> {
        let stream = pipe::connect(
            &PipeName::new(run, PipeSuffix::Audio),
            role,
            Some("audio"),
            Some(Instant::now() + HANG),
        )
        .unwrap();
        let mut hello = utai_audio_engine::platform::hello("client").unwrap();
        hello.role = Role(role.into());
        hello.max_message_bytes = limit;
        if let Some(pid) = pid {
            hello.pid = pid;
        }
        let connection = Arc::new(
            Connection::client(
                stream,
                hello,
                [],
                Some("audio"),
                Some(run.clone()),
                ConnectionOptions::default(),
            )
            .unwrap(),
        );
        if let Err(error) = connection.wait_ready(Some(Instant::now() + HANG)) {
            connection.close(Duration::from_secs(1));
            return Err(error);
        }
        let (send, events) = mpsc::channel();
        let receiving = connection.clone();
        thread::spawn(move || {
            while let Some(event) = receiving.next_event(None) {
                let ended = matches!(event, ConnectionEvent::Ended(_));
                if send.send(event).is_err() || ended {
                    break;
                }
            }
        });
        Ok(Self {
            connection,
            events,
            saved: VecDeque::new(),
        })
    }
    pub fn send<M: Method>(&self, params: &M::Params) -> Id {
        let sender = self.connection.sender();
        let id = sender.allocate_request_id().unwrap();
        sender
            .send_request::<M>(id.clone(), params, SendWait::NoWait)
            .unwrap();
        id
    }
    pub fn answer(&mut self, id: &Id) -> Envelope {
        self.find(|m|matches!(m,Envelope::Response{id:reply,..}|Envelope::Error{id:Some(reply),..} if reply==id))
    }
    pub fn call<M: Method>(&mut self, params: &M::Params) -> Result<M::Result, RpcError> {
        let id = self.send::<M>(params);
        let answer = self.answer(&id);
        match answer {
            Envelope::Error { error, .. } => Err(error),
            _ => Ok(envelope::typed_result::<M>(&answer, "core").unwrap()),
        }
    }
    pub fn notice<M: Method>(&mut self) -> M::Params {
        self.notice_until::<M>(Instant::now() + HANG)
    }
    pub fn notice_until<M: Method>(&mut self, until: Instant) -> M::Params {
        envelope::typed_params::<M>(
            &self.find_until(
                until,
                |m| matches!(m,Envelope::Notification{method,..} if method==M::NAME),
            ),
            "core",
        )
        .unwrap()
    }
    pub fn find(&mut self, predicate: impl Fn(&Envelope) -> bool) -> Envelope {
        self.find_until(Instant::now() + HANG, predicate)
    }
    pub fn find_until(
        &mut self,
        until: Instant,
        predicate: impl Fn(&Envelope) -> bool,
    ) -> Envelope {
        loop {
            assert!(Instant::now() < until, "client overall deadline");
            if let Some(index) = self.saved.iter().position(&predicate) {
                return self.saved.remove(index).unwrap();
            }
            match self
                .events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(ConnectionEvent::Event(Event::Message(message))) => {
                    if predicate(&message) {
                        return message;
                    }
                    self.saved.push_back(message);
                }
                Ok(ConnectionEvent::Ready(_)) => {}
                other => panic!("client event deadline or unexpected event: {other:?}"),
            }
        }
    }
    /// Whatever audio has still sent. It has ended, so the connection ends too.
    pub fn rest(&mut self) -> Vec<Envelope> {
        let mut rest = Vec::from(std::mem::take(&mut self.saved));
        for event in self.events.iter() {
            if let ConnectionEvent::Event(Event::Message(message)) = event {
                rest.push(message);
            }
        }
        rest
    }
    pub fn assert_no_notice(&mut self, name: &str) {
        let matches =
            |e: &Envelope| matches!(e,Envelope::Notification{method,..} if method == name);
        assert!(
            !self.saved.iter().any(matches),
            "unexpected saved notice: {name}"
        );
        let until = Instant::now() + Duration::from_millis(100);
        loop {
            match self
                .events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(ConnectionEvent::Event(Event::Message(message))) => {
                    assert!(!matches(&message), "unexpected notice: {name}");
                    self.saved.push_back(message);
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(error) => panic!("notice check connection ended: {error}"),
            }
        }
    }
    pub fn terminal(&mut self, task: &str) -> Task {
        let until = Instant::now() + HANG;
        loop {
            let updated = self.notice_until::<TaskUpdatedMethod>(until);
            if updated.task.task_id == task && updated.task.state != TaskState::Running {
                return updated.task;
            }
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        self.connection.close(Duration::ZERO);
    }
}

/// Waits until an export worker has written the last bytes of its temporary file, the sizes in the
/// header. It then only flushes the file and takes its commit point.
pub fn await_finished_export_file(path: &str, length: u64) {
    use std::io::Read;
    wait_until(|| {
        let mut riff = [0; 8];
        fs::File::open(path).is_ok_and(|mut file| {
            file.read_exact(&mut riff).is_ok()
                && u64::from(u32::from_le_bytes(riff[4..].try_into().unwrap())) == length - 8
        })
    });
    assert_eq!(fs::metadata(path).unwrap().len(), length);
}
/// Opens a file as another program does that shares only what `share` says: FILE_SHARE_READ is 1 and
/// FILE_SHARE_WRITE 2.
pub fn hold(path: &str, share: u32) -> std::io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(share)
        .open(path)
}

pub fn wait_until(mut predicate: impl FnMut() -> bool) {
    let until = Instant::now() + HANG;
    while !predicate() {
        assert!(Instant::now() < until, "condition deadline");
        thread::sleep(Duration::from_millis(10));
    }
}

pub struct Fixture {
    allow_device: bool,
    pub run: RunId,
    pub audio: Guard,
    pub guardian: Arc<Connection>,
    pub guardian_events: mpsc::Receiver<ConnectionEvent>,
    pub hello: Hello,
    pub folder: Folder,
    pub watchdog: Watchdog,
}
impl Fixture {
    pub fn new(diag: bool, output: &str, tap: bool) -> Self {
        Self::build(diag, output, tap, false, 90, "tap.wav", |_| {}).greeted()
    }
    pub fn missing_tap_folder() -> Self {
        Self::build(true, "null", true, false, 90, "missing/tap.wav", |_| {}).greeted()
    }
    pub fn with_device(diag: bool, output: &str, tap: bool, watchdog_seconds: u64) -> Self {
        Self::build(diag, output, tap, true, watchdog_seconds, "tap.wav", |_| {}).greeted()
    }
    /// With a null output. `change` gets the command that starts audio.
    pub fn with_command(change: impl FnOnce(&mut Command)) -> Self {
        Self::build(false, "null", false, false, 90, "tap.wav", change).greeted()
    }
    /// With a null output. The guardian has not said its first word yet.
    pub fn silent() -> Self {
        Self::build(false, "null", false, false, 90, "tap.wav", |_| {})
    }
    /// As every guardian: its first request is the count of the Stops, and here there was none.
    fn greeted(self) -> Self {
        assert!(!self.stop_all(0));
        self
    }
    /// The guardian says how many Stops of the report window there were. Returns whether that was news.
    pub fn stop_all(&self, stops: u32) -> bool {
        let sender = self.guardian.sender();
        let id = sender.allocate_request_id().unwrap();
        let request = StopAll { stops };
        sender
            .send_request::<TransportStopAllMethod>(id.clone(), &request, SendWait::NoWait)
            .unwrap();
        let until = Instant::now() + HANG;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.guardian_events.recv_timeout(left) {
                Ok(ConnectionEvent::Event(Event::Message(answer @ Envelope::Response { .. }))) => {
                    let answer =
                        envelope::typed_result::<TransportStopAllMethod>(&answer, "guardian");
                    return answer.unwrap().stopped;
                }
                Ok(ConnectionEvent::Ready(_) | ConnectionEvent::Event(_)) => {}
                other => panic!("the answer to transport.stopAll: {other:?}"),
            }
        }
    }
    fn build(
        diag: bool,
        output: &str,
        tap: bool,
        allow_device: bool,
        watchdog_seconds: u64,
        tap_name: &str,
        change: impl FnOnce(&mut Command),
    ) -> Self {
        let watchdog = Watchdog::with_limit(Duration::from_secs(watchdog_seconds));
        let run = RunId::generate().unwrap();
        let folder = Folder::new(&run, &watchdog);
        let mut listener = PipeListener::new(
            PipeName::new(&run, PipeSuffix::Guardian),
            "guardian",
            Some("audio"),
        )
        .unwrap();
        let mut command = audio_command(&run, &folder.0, diag);
        command.args(["--output", output]);
        if tap {
            command.arg("--tap").arg(folder.0.join(tap_name));
        }
        change(&mut command);
        let audio = watchdog.spawn(&mut command);
        let stream = listener
            .accept(Some(Instant::now() + HANG))
            .unwrap()
            .expect("audio guardian connect deadline");
        let mut hello = utai_audio_engine::platform::hello("guardian").unwrap();
        hello.role = Role("guardian".into());
        let captured = Arc::new(Mutex::new(None));
        let checked = captured.clone();
        let guardian = Arc::new(
            Connection::server(
                stream,
                hello,
                [],
                Some("audio"),
                run.clone(),
                move |hello, _| {
                    *checked.lock().unwrap() = Some(hello.clone());
                    Ok(())
                },
                ConnectionOptions::default(),
            )
            .unwrap(),
        );
        guardian.wait_ready(Some(Instant::now() + HANG)).unwrap();
        let hello = captured.lock().unwrap().clone().unwrap();
        let (send, guardian_events) = mpsc::channel();
        let receiving = guardian.clone();
        thread::spawn(move || {
            while let Some(event) = receiving.next_event(None) {
                let ended = matches!(event, ConnectionEvent::Ended(_));
                if send.send(event).is_err() || ended {
                    break;
                }
            }
        });
        Self {
            allow_device,
            run,
            audio,
            guardian,
            guardian_events,
            hello,
            folder,
            watchdog,
        }
    }
    pub fn client(&self) -> Client {
        Client::connect(&self.run, "core", None).unwrap()
    }
    pub fn reconnect(&self) -> Client {
        let until = Instant::now() + HANG;
        loop {
            match Client::connect(&self.run, "core", None) {
                Ok(c) => return c,
                Err(utai_ipc::SendError::Error(e))
                    if e.code == "AUDIO_PEER_REFUSED" && Instant::now() < until =>
                {
                    thread::sleep(Duration::from_millis(10))
                }
                other => panic!("reconnection: {:?}", other.err()),
            }
        }
    }
    pub fn shutdown(&self) {
        self.shutdown_with(3000, HANG, 0);
    }
    /// Sends `session.shutdown` with this deadline; `session.done` and this exit code must both come
    /// within `bound` of the send.
    pub fn shutdown_with(&self, deadline_ms: u32, bound: Duration, code: i32) {
        let until = Instant::now() + bound;
        self.send_shutdown(deadline_ms);
        self.await_exit(until, code);
    }
    pub fn send_shutdown(&self, deadline_ms: u32) {
        self.guardian
            .sender()
            .send_notification::<SessionShutdownMethod>(
                &Shutdown {
                    reason: "test".into(),
                    deadline_ms,
                },
                SendWait::NoWait,
            )
            .unwrap();
    }
    /// Sends `session.shutdown` with this deadline and waits for `session.done`, which comes before the exit.
    pub fn until_done(&self, deadline_ms: u32, until: Instant) {
        self.send_shutdown(deadline_ms);
        self.await_done(until);
    }
    /// Waits for `session.done` and then for the exit.
    pub fn await_exit(&self, until: Instant, code: i32) {
        self.await_done(until);
        assert_eq!(self.audio.wait_until(until).code(), Some(code));
    }
    fn await_done(&self, until: Instant) {
        loop {
            match self
                .guardian_events
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(ConnectionEvent::Event(Event::Message(Envelope::Notification {
                    method,
                    ..
                }))) if method == SESSION_DONE => break,
                Ok(ConnectionEvent::Ready(_)) | Ok(ConnectionEvent::Event(_)) => {}
                other => panic!("session.done deadline: {other:?}"),
            }
        }
    }
    /// See the function of this name.
    pub fn log_lines(&self) -> Vec<serde_json::Value> {
        log_lines(&self.run, &self.folder.0)
    }
    pub fn source(
        &self,
        name: &str,
        format: utai_audio_wav::SampleFormat,
        channels: u16,
        rate: u32,
        frames: usize,
    ) -> (String, Vec<f32>) {
        use utai_audio_wav::{Encoder, Spec, WavWriter};
        let path = self.folder.0.join(name);
        let samples = generated(frames * usize::from(channels), format);
        let mut writer = WavWriter::create(
            &path,
            Spec {
                sample_rate: rate,
                channels,
                format,
            },
            frames as u64,
        )
        .unwrap();
        writer.write_frames(&samples).unwrap();
        writer.finish().unwrap();
        (path.to_string_lossy().into_owned(), samples)
    }
    /// Names revision 1, which the projects of this file have.
    pub fn export(&self, task: &str, frames: i64, format: SampleFormat, bits: u16) -> ExportRun {
        ExportRun {
            task_id: task.into(),
            revision: 1,
            output_path: self
                .folder
                .0
                .join(format!("{task}.wav"))
                .to_string_lossy()
                .into_owned(),
            temp_path: self
                .folder
                .0
                .join(format!("{task}.partial"))
                .to_string_lossy()
                .into_owned(),
            format: ExportFormat::Wav,
            bit_depth: bits,
            sample_format: format,
            range_frames: FrameRange {
                start_frame: 0,
                end_frame: frames,
            },
            include_metronome: false,
            started_at: "2026-01-01T00:00:00.000+00:00".into(),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        cleanup_result(self.audio.kill());
        self.guardian.close(Duration::ZERO);
        if !thread::panicking() && !self.allow_device {
            assert!(
                !self
                    .log_lines()
                    .iter()
                    .any(|v| v["evt"] == "stream.open" && v["f"]["kind"] == "wasapi"),
                "an ordinary process test opened a WASAPI stream"
            );
        }
    }
}
pub fn generated(count: usize, format: utai_audio_wav::SampleFormat) -> Vec<f32> {
    let mut state = 1_u64;
    let mut samples = Vec::with_capacity(count);
    for index in 0..count {
        state = state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^= z >> 31;
        samples.push(match format {
            utai_audio_wav::SampleFormat::Int16 => {
                f32::from(
                    [i16::MIN, i16::MIN + 1, -1, 0, 1, i16::MAX]
                        .get(index)
                        .copied()
                        .unwrap_or(z as i16),
                ) / 32768.0
            }
            utai_audio_wav::SampleFormat::Int24 => {
                let n = [-8388608, -8388607, -1, 0, 1, 8388607]
                    .get(index)
                    .copied()
                    .unwrap_or((z as i32) >> 8);
                n as f32 / 8388608.0
            }
            _ => [-1.0, 1.0, 1.5, -2.0, f32::from_bits(1)]
                .get(index)
                .copied()
                .unwrap_or(((z >> 40) as i32 - 8388608) as f32 / 8388608.0),
        });
    }
    samples
}
pub fn project(path: &str, frames: i64) -> LoadProject {
    serde_json::from_value(serde_json::json!({"revision":1,"sampleRateHz":48000,"tempoMap":[],"meterMap":[],"metronome":{"enabled":false,"includeInExport":false},"graph":{"tracks":[{"trackId":"track","gainDb":0,"pan":0,"mute":false,"clips":[{"clipId":"clip","sourcePath":path,"sourceStartFrame":0,"timelineStartFrame":0,"lengthFrames":frames,"gainDb":0,"fadeInFrames":0,"fadeOutFrames":0}]}],"buses":[],"sends":[],"inserts":[]}})).unwrap()
}
pub fn mix_project(f: &Fixture) -> LoadProject {
    let (a, _) = f.source(
        "stereo-a.wav",
        utai_audio_wav::SampleFormat::Float32,
        2,
        48000,
        96000,
    );
    let (b, _) = f.source(
        "stereo-b.wav",
        utai_audio_wav::SampleFormat::Int24,
        2,
        48000,
        96000,
    );
    let (c, _) = f.source(
        "mono.wav",
        utai_audio_wav::SampleFormat::Int16,
        1,
        48000,
        96000,
    );
    let mut p = project(&a, 96000);
    p.graph.tracks[0].gain_db = -6.0;
    p.graph.tracks[0].pan = -0.5;
    p.graph.tracks[0].clips[0].fade_in_frames = 512;
    p.graph.tracks[0].clips[0].fade_out_frames = 700;
    let mut second = p.graph.tracks[0].clips[0].clone();
    second.clip_id = "overlap".into();
    second.source_path = b;
    second.timeline_start_frame = 1000;
    second.length_frames = 95000;
    second.gain_db = -3.0;
    p.graph.tracks[0].clips.push(second);
    let mut track = p.graph.tracks[0].clone();
    track.track_id = "mono-track".into();
    track.pan = 0.5;
    track.clips.truncate(1);
    track.clips[0].source_path = c;
    track.clips[0].clip_id = "mono-clip".into();
    p.graph.tracks.push(track);
    p
}
pub fn command(
    seq: u64,
    op: TransportOp,
    frame: Option<i64>,
    range: Option<Loop>,
) -> TransportCommand {
    TransportCommand {
        seq,
        op,
        frame,
        r#loop: range,
        stops: None,
    }
}
pub fn finished(client: &mut Client, task: &str) -> ExportFinished {
    let until = Instant::now() + HANG;
    loop {
        let f = client.notice_until::<ExportFinishedMethod>(until);
        if f.task_id == task {
            return f;
        }
    }
}
pub fn run_export(client: &mut Client, run: &ExportRun) -> ExportFinished {
    assert!(client.call::<ExportRunMethod>(run).unwrap().accepted);
    finished(client, &run.task_id)
}
pub fn assert_bits(a: &[f32], b: &[f32]) {
    assert_eq!(
        a.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        b.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
}
