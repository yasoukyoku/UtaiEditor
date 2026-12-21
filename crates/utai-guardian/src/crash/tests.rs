// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use serde_json::Value;
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt, path::PathBuf};
use utai_log::Logger;
use utai_supervise::{Child, Spawn, environment::Environment};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

/// Held by each test that writes a real dump. DbgHelp does one thing at a time in a process.
pub static DBGHELP: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A folder of its own for a test, with a log of the guardian in it. The path of a socket in it has to stay short.
pub struct Folder {
    pub path: PathBuf,
    pub run: RunId,
    shared: Arc<Shared>,
}

impl Folder {
    pub fn new() -> Self {
        let run = RunId::generate().unwrap();
        let path = std::env::temp_dir().join(format!("gc-{}", &run.as_str()[..8]));
        fs::create_dir(&path).unwrap();
        let log = Logger::new(&path, "guardian", "guardian", run.as_str()).unwrap();
        let shared = Arc::new(Shared::new(log, false));
        Self { path, run, shared }
    }

    pub fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    /// Writes into the log.
    pub fn say(&self) -> impl Fn(Level, &str, &str, Value, Option<&str>) + use<> {
        let shared = self.shared();
        move |level, evt, msg, fields, code| shared.log(level, evt, msg, fields, code)
    }

    /// The lines of the log so far.
    pub fn lines(&self) -> Vec<Value> {
        fs::read_to_string(self.shared.log.current_path().unwrap())
            .unwrap()
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'))
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// Without what the crates say: they have one logger for the process, so it can come from the server of another test.
    pub fn own_lines(&self) -> Vec<Value> {
        let mut lines = self.lines();
        lines.retain(|line| line["evt"] != "crash.library");
        lines
    }

    fn events(&self) -> Vec<String> {
        self.own_lines()
            .iter()
            .map(|line| line["evt"].as_str().unwrap().to_owned())
            .collect()
    }

    fn until(&self, event: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !self.events().iter().any(|seen| seen == event) {
            assert!(Instant::now() < deadline, "no {event}: {:?}", self.lines());
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn try_channel(&self, job: &Arc<Job>) -> Option<Channel> {
        let live = clear_sockets(&self.path, &self.shared);
        let crashes = Arc::new(Crashes::new(self.path.join("crash"), live.is_empty()));
        Channel::start(&self.path, &live, &crashes, &self.run, &self.shared, job)
    }

    fn channel(&self, job: &Arc<Job>) -> Channel {
        self.try_channel(job).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // The log file is still open here, and Windows lets it go with its last handle. The processes of the test, which are
        // ending now, hold the folder itself for a moment more.
        let deadline = Instant::now() + Duration::from_secs(5);
        while fs::remove_dir_all(&self.path).is_err() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// This test program again, in the job, in a test that only waits.
pub fn idle_child(job: &Job, folder: &Folder, instance: &str) -> Child {
    job.spawn(&Spawn {
        exe: std::env::current_exe().unwrap(),
        args: ["--exact", "crash::tests::waits_as_a_child", "--ignored"]
            .map(Into::into)
            .into(),
        current_dir: folder.path.clone(),
        environment: Environment::default(),
        log_dir: folder.path.clone(),
        events_on_stdout: false,
        role: "test".into(),
        instance: instance.into(),
        run: folder.run.to_string(),
    })
    .unwrap()
}

/// The smallest dump that `read_dump` takes: only the stream with the pid.
pub fn whole_dump(pid: u32) -> Vec<u8> {
    let head = [u32::from_le_bytes(*b"MDMP"), 0xA793, 1, 32, 0, 0, 0, 0];
    let words = [&head[..], &[15, 24, 44], &[24, 1, pid, 0, 0, 0]].concat();
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}

#[test]
#[ignore = "the program that other tests start"]
fn waits_as_a_child() {
    thread::sleep(Duration::from_secs(60));
}

/// minidumper cannot read such a request, and its server ends.
fn break_server(connection: Connection) {
    let too_short = [0, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4];
    connection.request(&too_short, 20_000);
}

fn connect(channel: &Channel) -> Connection {
    Connection::connect(channel.socket().unwrap().as_ref()).unwrap()
}

#[test]
fn a_silent_client_does_not_hold_up_the_end_of_the_server() {
    let folder = Folder::new();
    let job = Arc::new(Job::new().unwrap());
    let channel = folder.channel(&job);
    let (path, voice) = (channel.path.clone(), channel.voice.clone());
    let _silent = connect(&channel);
    let _another = connect(&channel);
    // The server takes them in.
    thread::sleep(Duration::from_millis(100));
    let begun = Instant::now();
    drop(channel);
    assert!(begun.elapsed() < STOP_LIMIT, "{:?}", begun.elapsed());
    // A thread that had been left behind would say nothing more.
    voice.log(Level::Info, "test.late", "It spoke.", json!({}), None);
    assert_eq!(folder.events(), ["crash.channelReady"]);
    assert_eq!(Connection::probe(path.as_ref()), Probe::Refused);
    assert!(!fs::exists(&path).unwrap());
    // Nothing of the server holds the job open.
    assert_eq!(Arc::strong_count(&job), 1);
}

#[test]
fn a_server_that_ends_comes_back_at_the_same_place() {
    let folder = Folder::new();
    let job = Arc::new(Job::new().unwrap());
    let channel = folder.channel(&job);
    break_server(connect(&channel));
    folder.until("crash.channelRestarted");
    drop(connect(&channel));
    // The second end within a minute gets no line of its own, and the server comes back all the same.
    break_server(connect(&channel));
    let deadline = Instant::now() + Duration::from_secs(20);
    while Connection::probe(channel.path.as_ref()) != Probe::Live {
        assert!(Instant::now() < deadline, "the server is gone");
        thread::sleep(Duration::from_millis(10));
    }
    drop(channel);
    assert_eq!(
        folder.events(),
        [
            "crash.channelReady",
            "crash.channelStopped",
            "crash.channelRestarted"
        ]
    );
    let lines = folder.own_lines();
    assert_eq!(lines[1]["lvl"], "warn");
    assert_eq!(lines[1]["f"]["repeats"], 1);
    assert_eq!(lines[2]["f"]["attempts"], 1);
}

#[test]
fn the_first_new_server_comes_at_once_and_the_pause_grows_until_one_lasts() {
    let mut backoff = Backoff::default();
    let mut after = |seconds| backoff.after(Duration::from_secs(seconds)).as_millis();
    let pauses = [59, 0, 0, 0, 0, 0, 0, 0, 0, 60, 0].map(&mut after);
    let growing = [0, 50, 100, 200, 400, 800, 1600, 2000, 2000];
    assert_eq!(pauses[..9], growing);
    assert_eq!(pauses[9..], [0, 50]);
}

#[test]
fn a_child_gets_no_path_while_the_server_cannot_come_back() {
    let folder = Folder::new();
    let job = Arc::new(Job::new().unwrap());
    let channel = folder.channel(&job);
    let connection = connect(&channel);
    fs::remove_file(&channel.path).unwrap();
    fs::create_dir(&channel.path).unwrap();
    assert!(channel.uptime().served(Instant::now()));
    break_server(connection);
    let deadline = Instant::now() + Duration::from_secs(20);
    while channel.socket().is_some() {
        assert!(Instant::now() < deadline, "the path is still given out");
        thread::sleep(Duration::from_millis(10));
    }
    // A process that crashes now finds nobody, and one that crashes a while after the return does.
    let crash = Instant::now();
    assert!(!channel.uptime().served(crash));
    fs::remove_dir(&channel.path).unwrap();
    folder.until("crash.channelRestarted");
    assert!(channel.socket().is_some());
    assert!(!channel.uptime().served(crash));
    let later = Instant::now() + Duration::from_secs(60);
    assert!(channel.uptime().served(later));
    drop(connect(&channel));
    let restarted = folder.own_lines().pop().unwrap();
    assert!(restarted["f"]["attempts"].as_u64().unwrap() > 1);
}

#[test]
fn the_socket_has_a_short_path_that_winsock_takes() {
    let run = RunId::parse("0123456789abcdef0123456789abcdef").unwrap();
    let name = r"\c-01234567.sock";
    let drive = "D:";
    let plain = format!(r"{drive}\app\temp");
    // Without its prefix this would be another path.
    let share = r"\\?\UNC\server\temp".to_owned();
    for (folder, path) in [
        (plain.clone(), &plain),
        (format!(r"\\?\{plain}"), &plain),
        (share.clone(), &share),
    ] {
        assert_eq!(
            socket_path(Path::new(&folder), &run).unwrap(),
            format!("{path}{name}")
        );
    }
    let folder = |bytes: usize| format!(r"\\?\{drive}\{}", "a".repeat(bytes - name.len() - 3));
    let longest = socket_path(Path::new(&folder(SOCKET_PATH_MAX_BYTES)), &run).unwrap();
    assert_eq!(longest.len(), 107);
    let error = socket_path(Path::new(&folder(108)), &run).unwrap_err();
    assert_eq!(error.code, "CRASH_CHANNEL_PATH_TOO_LONG");
    assert_eq!(error.params["bytes"], 108);
    assert_eq!(error.params["limit"], 107);
}

#[test]
fn a_dead_socket_is_removed_and_a_live_one_stays() {
    let folder = Folder::new();
    let place = |name: &str| {
        folder
            .path
            .join(name)
            .into_os_string()
            .into_string()
            .unwrap()
    };
    let live = place("c-0000beef.sock");
    let dead = dead_socket(&folder, "c-0000dead.sock");
    let _server = Server::with_name(SocketName::path(&live)).unwrap();
    let others = ["c-0000DEAD.txt", "c-00dead.sock", "c-0000dead0.sock"].map(place);
    for other in &others {
        fs::write(other, b"not a socket of a guardian").unwrap();
    }
    assert_eq!(clear_sockets(&folder.path, &folder.shared), [live.as_str()]);
    assert!(!fs::exists(&dead).unwrap());
    assert!(others.iter().all(|other| Path::new(other).is_file()));
    assert_eq!(Connection::probe(live.as_ref()), Probe::Live);
    let lines = folder.own_lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["evt"], "crash.liveSocket");
    assert_eq!(lines[0]["f"]["file"], "c-0000beef.sock");
}

#[test]
fn a_socket_that_cannot_be_checked_or_removed_is_in_the_log() {
    let folder = Folder::new();
    let guarded = dead_socket(&folder, "c-0000900d.sock");
    let mut permissions = fs::symlink_metadata(&guarded).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&guarded, permissions).unwrap();
    let held = dead_socket(&folder, "c-0000dead.sock");
    // Without the right to delete for the others.
    let _held = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&held)
        .unwrap();
    let none = folder.path.join("none");
    // Another guardian may use the one that cannot be checked.
    let live = clear_sockets(&folder.path, &folder.shared);
    assert_eq!(live, [guarded.to_str().unwrap()]);
    assert!(clear_sockets(&none, &folder.shared).is_empty());
    let said: Vec<_> = folder
        .own_lines()
        .iter()
        .map(|line| (line["evt"].clone(), line["f"].clone()))
        .collect();
    let expected = [
        (guarded, "connect failed: os error 10013"),
        (held, "DeleteFileW failed: os error 32"),
        (none, "FindFirstFileW failed: os error 3"),
    ];
    let expected = expected.map(|(path, detail)| {
        let fields = json!({"path": path, "detail": detail});
        (json!("crash.socketStays"), fields)
    });
    assert_eq!(said, expected);
}

/// What a guardian leaves that did not end in order.
fn dead_socket(folder: &Folder, name: &str) -> PathBuf {
    let (bound, dead) = (folder.path.join("bound.sock"), folder.path.join(name));
    let _server = Server::with_name(SocketName::path(bound.to_str().unwrap())).unwrap();
    // A server deletes the file at its own path only, so under another name it stays when the server ends.
    fs::rename(&bound, &dead).unwrap();
    dead
}

#[test]
fn a_guardian_with_the_same_run_id_keeps_its_socket() {
    let folder = Folder::new();
    let job = Arc::new(Job::new().unwrap());
    let first = folder.channel(&job);
    assert!(folder.try_channel(&job).is_none());
    drop(connect(&first));
    let lines = folder.own_lines();
    let failed = lines.last().unwrap();
    assert_eq!(failed["evt"], "crash.channelFailed");
    assert_eq!(failed["lvl"], "error");
    assert_eq!(failed["code"], "CRASH_CHANNEL_FAILED");
    assert_eq!(failed["f"]["error"]["params"]["os_error"], 10048);
}
