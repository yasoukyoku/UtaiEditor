// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    sync::{Condvar, Mutex, PoisonError},
};
use utai_log::Logger;
use utai_supervise::{
    Child, DumpError, DumpKind, DumpSource, Process, Spawn, Suspended, environment::Environment,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

/// The one turn of DbgHelp in this test program. DbgHelp does one thing at a time in a process, and the turns of the dumps
/// reach only those of one guardian, while the tests of many run here at once. A test that lets a real dump be written
/// holds the turn for as long as one can be, and only [`real_dump`] writes one.
pub struct DbgHelp(());

/// The thread of the test that holds the turn, by its name.
static HOLDER: Mutex<Option<String>> = Mutex::new(None);
static FREED: Condvar = Condvar::new();
/// Far longer than a test holds the turn: one that waits longer fails and names the holder, instead of waiting for ever.
const TURN_WAIT: Duration = Duration::from_secs(180);

/// Takes the turn of DbgHelp.
pub fn dbghelp() -> DbgHelp {
    let name = thread::current().name().unwrap_or("a thread").to_owned();
    let deadline = Instant::now() + TURN_WAIT;
    let mut holder = HOLDER.lock().unwrap_or_else(PoisonError::into_inner);
    while let Some(other) = holder.as_deref() {
        let left = deadline.saturating_duration_since(Instant::now());
        let busy = format!("DbgHelp was not free for {TURN_WAIT:?}: {other} holds it");
        assert!(!left.is_zero(), "{busy}");
        let freed = FREED.wait_timeout(holder, left);
        holder = freed.unwrap_or_else(PoisonError::into_inner).0;
    }
    *holder = Some(name);
    DbgHelp(())
}

impl Drop for DbgHelp {
    fn drop(&mut self) {
        *HOLDER.lock().unwrap_or_else(PoisonError::into_inner) = None;
        FREED.notify_all();
    }
}

/// The real dump of utai-supervise, for a test that holds the turn of DbgHelp.
pub fn real_dump(
    _turn: &DbgHelp,
    process: &Process,
    file: &File,
    kind: DumpKind,
    is_stopped: &dyn Fn() -> bool,
) -> Result<DumpSource, DumpError> {
    process.write_dump(file, kind, is_stopped)
}

/// A folder of its own for a test, with a log of the guardian in it. The path of a socket in it has to stay short.
pub struct Folder {
    pub path: PathBuf,
    pub run: RunId,
    shared: Arc<Shared>,
    /// After the log, which Windows does not let anybody delete while it is open: fields go in their order.
    _removal: Removal,
}

impl Folder {
    pub fn new() -> Self {
        let run = RunId::generate().unwrap();
        let path = std::env::temp_dir().join(format!("gc-{}", &run.as_str()[..8]));
        fs::create_dir(&path).unwrap();
        let log = Logger::new(&path, "guardian", "guardian", run.as_str()).unwrap();
        let shared = Arc::new(Shared::new(log, false));
        let removal = Removal(path.clone());
        Self {
            path,
            run,
            shared,
            _removal: removal,
        }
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
        let deadline = Instant::now() + Duration::from_secs(60);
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

/// Removes the folder of a test.
struct Removal(PathBuf);

impl Drop for Removal {
    fn drop(&mut self) {
        // The processes of the test, which are ending now, and threads that still have the log hold the folder for a
        // moment more.
        let deadline = Instant::now() + Duration::from_secs(5);
        while fs::remove_dir_all(&self.0).is_err() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// This test program again, in the job, in a test that only waits. Its own code runs when this returns: a test that looks
/// at it by a clock of its own would else judge the loader of Windows, which is slow on a busy machine.
pub fn idle_child(job: &Job, folder: &Folder, instance: &str) -> Child {
    let (child, suspended) = suspended_child(job, folder, instance);
    suspended.run().unwrap();
    until_it_runs(&child);
    child
}

/// The same, before it runs.
pub fn suspended_child(job: &Job, folder: &Folder, instance: &str) -> (Child, Suspended) {
    let spec = Spawn {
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
    };
    job.create(&spec, None).unwrap()
}

/// Returns once the loader of Windows is done with the child.
pub fn until_it_runs(child: &Child) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.process.is_loading().unwrap() {
        assert!(Instant::now() < deadline, "the child is not loaded");
        thread::sleep(Duration::from_millis(5));
    }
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
    // Longer than each of them waits for anything. The job of the test ends it.
    thread::sleep(Duration::from_secs(600));
}

/// Each call of the writer of utai-supervise in a test goes through [`real_dump`], so it has the turn of DbgHelp: a test
/// that called that writer itself would share DbgHelp with the dump of another test. This reads the text of the sources
/// only. It does not see a call under another name, nor the other users of DbgHelp in this program, which take no turn:
/// minidumper's server, which writes a real dump only for a crash request, and no test here sends one; and the panic hook
/// of the standard library, which walks the stack of a panic only with `RUST_BACKTRACE`, which the CI does not set.
#[test]
fn only_a_test_with_the_turn_of_dbghelp_writes_a_real_dump() {
    fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|suffix| suffix == "rs") {
                found.push(path);
            }
        }
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    // Put together, so that these lines are no such call themselves.
    let method = [".write", "_dump("].concat();
    let function = ["Process::", "write_dump"].concat();
    let is_call = |line: &&str| {
        let line = line.trim_start();
        !line.starts_with("//") && (line.contains(&method) || line.contains(&function))
    };
    let mut calls = BTreeMap::new();
    for path in files {
        let text = fs::read_to_string(&path).unwrap();
        let count = text.lines().filter(is_call).count();
        if count > 0 {
            let name = path.strip_prefix(&src).unwrap().to_string_lossy();
            calls.insert(name.replace('\\', "/"), count);
        }
    }
    // The one in `real_dump`, and the writer of the guardian outside its tests.
    let only = ["crash/tests.rs", "runtime.rs"].map(|name| (name.to_owned(), 1));
    assert_eq!(calls, BTreeMap::from(only));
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
    drop(channel);
    // A thread that had been left behind would say nothing more.
    voice.log(Level::Info, "test.late", "It spoke.", json!({}), None);
    // Nor was one left behind, which would be a line.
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
    let deadline = Instant::now() + Duration::from_secs(60);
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
    let deadline = Instant::now() + Duration::from_secs(60);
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
