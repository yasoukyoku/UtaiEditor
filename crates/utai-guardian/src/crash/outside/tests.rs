// SPDX-License-Identifier: GPL-3.0-or-later
//! The dump of a process that hangs, without the loop: each test looks as often as it likes and tells how much time passed.
use super::*;
use crate::crash::{
    service::TURN_LIMIT,
    tests::{Folder, dbghelp, idle_child, real_dump, whole_dump},
};
use serde_json::Value;
use std::{
    io::{PipeReader, Read, Write},
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr,
    sync::{Mutex, PoisonError, atomic::AtomicU32},
};
use utai_supervise::{Child, Job, Stopped};
use windows_sys::Win32::{
    Foundation::{ERROR_BUSY, ERROR_IO_PENDING, GENERIC_READ, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    Storage::FileSystem::{
        FILE_FLAG_OVERLAPPED, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, ReOpenFile,
    },
    System::{
        IO::{DeviceIoControl, OVERLAPPED},
        Threading::{CreateEventW, WaitForSingleObject},
    },
};

const LONG: Duration = Duration::from_secs(60);
const LIMIT: Duration = Duration::from_secs(5);
/// One look of the loop.
const LOOK: Duration = Duration::from_millis(500);
const NONE: [&str; 0] = [];
/// How long a real dump of the idle child may take for its first byte. It takes well under a second.
const FIRST_BYTE: Duration = Duration::from_secs(20);
/// How long a dump that wrote nothing has to end once it is asked to stop, before the test says it went on.
const STOPS: Duration = Duration::from_secs(10);

struct Bench {
    outside: Outside,
    crashes: Arc<Crashes>,
    record: Record,
    child: Child,
    _job: Job,
    // Dropped after the job, whose processes use it.
    folder: Folder,
}

impl Bench {
    fn new(
        write: impl Fn(&Process, &File, DumpKind, &dyn Fn() -> bool) -> Result<DumpSource, DumpError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let folder = Folder::new();
        let job = Job::new().unwrap();
        let child = idle_child(&job, &folder, "idle");
        until_it_runs(&child);
        let entry = json!({"role": "test", "instance": "idle", "exe": "idle.exe"});
        let record = Record::new(
            serde_json::from_value(entry).unwrap(),
            child.process.clone(),
            None,
        );
        let crashes = Arc::new(Crashes::new(folder.path.join("crash"), true));
        Self {
            outside: Outside::new(crashes.clone(), Arc::new(write), LIMIT),
            crashes,
            record,
            child,
            _job: job,
            folder,
        }
    }

    fn start(&self) -> HangDump {
        self.outside.start(&self.record, || {})
    }

    /// Looks without time passing until the dump is over.
    fn over(&self, dump: &mut HangDump) -> Hang {
        self.after(dump, Duration::ZERO)
    }

    /// Looks until the dump is over, and says each time that so much time passed.
    fn after(&self, dump: &mut HangDump, elapsed: Duration) -> Hang {
        let deadline = Instant::now() + LONG;
        loop {
            let say = self.folder.say();
            if let Some(hang) = self.outside.look(dump, &self.record, elapsed, &say) {
                return hang;
            }
            assert!(Instant::now() < deadline, "the dump goes on");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Looks as the loop does until the limit is over, and then without time passing until the dump is over. So a dump
    /// that ends when it is stopped is never given up.
    fn after_its_limit(&self, dump: &mut HangDump) -> Hang {
        let say = self.folder.say();
        for _ in 0..LIMIT.as_millis() / LOOK.as_millis() {
            let hang = self.outside.look(dump, &self.record, LOOK, &say);
            assert!(hang.is_none(), "{:?}", hang.map(|hang| hang.outcome));
        }
        self.over(dump)
    }

    fn files(&self) -> Vec<String> {
        let entries = fs::read_dir(self.crashes.files.folder())
            .into_iter()
            .flatten();
        let names = entries.map(|entry| entry.unwrap().file_name());
        names.map(|name| name.into_string().unwrap()).collect()
    }

    fn lines(&self, event: &str) -> Vec<Value> {
        let lines = self.folder.own_lines().into_iter();
        lines
            .filter(|line| line["evt"] == event)
            .map(|line| line["f"].clone())
            .collect()
    }
}

/// Waits until the child runs its test. A live dump of a child that Windows has not finished loading fails at once and
/// writes nothing: with ERROR_PARTIAL_COPY before its first thread runs, with ERROR_BAD_LENGTH while its loader works. A
/// dump of a snapshot of it succeeds. Under load a dump right after the start came that early. The tests here are about
/// the dump of a process that runs, not about that moment.
fn until_it_runs(child: &Child) {
    let deadline = Instant::now() + LONG;
    // libtest says so on stdout, and the log of the child marks each line with its stream.
    let runs = |lines: &[String]| lines.iter().any(|line| line.contains("running 1 test"));
    loop {
        let lines = child.last_log_lines();
        if runs(&lines) {
            return;
        }
        let late = Instant::now() >= deadline;
        assert!(!late, "the idle child does not run its test: {lines:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn interrupted(hang: &Hang) -> (u32, &str) {
    match &hang.outcome {
        Outcome::Interrupted(failure) => (failure.os_error, &failure.detail),
        outcome => panic!("{outcome:?}"),
    }
}

/// Waits until the thread of a dump is gone.
fn until_idle(outside: &Outside) {
    let deadline = Instant::now() + LONG;
    while outside.is_working() {
        assert!(Instant::now() < deadline, "the thread runs on");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_dump_shows_the_process_and_gets_its_name_with_the_time_of_the_hang() {
    let turn = dbghelp();
    let bench = Bench::new(move |process, file, kind, is_stopped| {
        real_dump(&turn, process, file, kind, is_stopped)
    });
    let mut dump = bench.start();
    let hang = bench.over(&mut dump);
    let Outcome::Written { file, bytes } = &hang.outcome else {
        panic!("{:?}", hang.outcome);
    };
    let pid = bench.child.process.pid();
    let path = bench.crashes.files.folder().join(file);
    let facts = read_dump(&mut File::open(path).unwrap()).unwrap();
    assert_eq!((facts.pid, facts.bytes), (Some(pid), *bytes));
    assert!(!facts.threads.is_empty());
    // Nor does a cancel come any more that nobody would know of.
    let allowed = *dump.cancels.0.allowed.read().unwrap();
    assert!(matches!(allowed, Allowed::Never));
    assert_eq!(bench.files(), [file.as_str()]);
    let name = utai_crash_format::parse_stem(file.strip_suffix(".dmp").unwrap()).unwrap();
    // A name has the time to the millisecond.
    let time = hang.time - hang.time % 10_000;
    assert_eq!((name.instance.as_str(), name.filetime), ("idle", time));
    // It has to stay as long as the process runs.
    assert_eq!(bench.crashes.files.held().values().next(), Some(&pid));
    let mut written = bench.lines("crash.dumpWritten").remove(0);
    let mut measured = Vec::new();
    for field in ["ms", "privateBytes", "commitHeadroom"] {
        let value = written.as_object_mut().unwrap().remove(field);
        measured.push(value.and_then(|value| value.as_u64()).unwrap());
    }
    // The kind of the dump and why, by what it was chosen by.
    let choice = DumpChoice::new(Some(measured[1]), Some(measured[2]));
    let mut expected = bench.record.fields();
    expected["trigger"] = "hangWatchdog".into();
    expected["file"] = file.as_str().into();
    expected["dumpBytes"] = (*bytes).into();
    expected["dumpKind"] = choice.kind.name().into();
    expected["dumpReason"] = choice.reason.name().into();
    assert_eq!(written, expected);
    until_idle(&bench.outside);
}

#[test]
fn a_dump_says_which_kind_it_is_and_why_and_the_writer_gets_that_kind() {
    let kinds = Arc::new(Mutex::new(Vec::new()));
    let bench = Bench::new({
        let kinds = kinds.clone();
        move |process, mut file, kind, _| {
            kinds.lock().unwrap().push(kind);
            file.write_all(&whole_dump(process.pid())).unwrap();
            Ok(match kind {
                DumpKind::Snapshot => DumpSource::Snapshot,
                DumpKind::Live => DumpSource::Live,
            })
        }
    });
    let mut dump = bench.start();
    let hang = bench.over(&mut dump);
    assert!(matches!(hang.outcome, Outcome::Written { .. }));
    let written = bench.lines("crash.dumpWritten").remove(0);
    let [bytes, headroom] = ["privateBytes", "commitHeadroom"].map(|field| written[field].as_u64());
    let choice = DumpChoice::new(bytes, headroom);
    assert_eq!(*kinds.lock().unwrap(), [choice.kind]);
    assert_eq!(
        (&written["dumpKind"], &written["dumpReason"]),
        (&json!(choice.kind.name()), &json!(choice.reason.name()))
    );
    assert_eq!(written.get("snapshotFailed"), None);
    until_idle(&bench.outside);
}

/// Nobody reads the other end after its first byte, as from a disk that does not answer. The reader comes when the writer
/// has begun, and keeps the pipe open.
fn stuck() -> (Receiver<PipeReader>, File) {
    let (mut reader, writer) = std::io::pipe().unwrap();
    let (tell, told) = mpsc::channel();
    thread::spawn(move || {
        if reader.read_exact(&mut [0]).is_ok() {
            let _ = tell.send(reader);
        }
    });
    (told, File::from(OwnedHandle::from(writer)))
}

#[test]
fn a_dump_that_waits_for_its_file_is_stopped_at_its_limit_and_the_process_runs_on() {
    // Of a snapshot the process runs on while the dump waits.
    waits_for_its_file(DumpKind::Snapshot, false);
}

#[test]
fn a_live_dump_that_waits_for_its_file_is_marked_as_holding_until_its_limit() {
    // A dump of the process itself can hold every thread of it while it waits; mostly it did, but not in each run under
    // load. The hold is marked as that of the dump.
    waits_for_its_file(DumpKind::Live, true);
}

/// How often DbgHelp asked whether a dump goes on, and when it asked the last time.
#[derive(Default)]
struct Asked(Mutex<(u32, Option<Instant>)>);

impl Asked {
    fn note(&self) {
        let mut asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *asked = (asked.0 + 1, Some(Instant::now()));
    }
}

/// Waits for the first byte of a dump in the pipe of `stuck`. A dump that ends before it fails the test at once with what
/// became of it; one that is still at work after `FIRST_BYTE` fails it with what the test sees of it.
fn first_byte(
    bench: &Bench,
    dump: &mut HangDump,
    begun: &Receiver<PipeReader>,
    kind: DumpKind,
    asked: &Asked,
) -> PipeReader {
    let started = Instant::now();
    let say = bench.folder.say();
    loop {
        match begun.recv_timeout(Duration::from_millis(10)) {
            Ok(reader) => return reader,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("the reader of the pipe is gone"),
        }
        // No time passes, so this only hears whether the dump has ended.
        let (outside, record) = (&bench.outside, &bench.record);
        if let Some(hang) = outside.look(dump, record, Duration::ZERO, &say) {
            let after = started.elapsed();
            let what = format!("the {kind:?} dump ended without a byte after {after:?}");
            panic!("{what}: {:?}", hang.outcome);
        }
        if started.elapsed() >= FIRST_BYTE {
            panic!("{}", nothing_written(bench, dump, kind, asked));
        }
    }
}

/// What the test sees of a dump that is still at work and wrote nothing in time, and what became of it when its limit
/// asked it to stop. So a dump that never begins fails the test in well under a minute and says where it was.
fn nothing_written(bench: &Bench, dump: &mut HangDump, kind: DumpKind, asked: &Asked) -> String {
    let (times, last) = *asked.0.lock().unwrap_or_else(PoisonError::into_inner);
    let mut what = format!(
        "the {kind:?} dump wrote nothing in {FIRST_BYTE:?}; in MiniDumpWriteDump: {}; asked {times} times whether to go \
         on, the last time {:?} ago; the child: {:?}",
        dump.holding().holds(),
        last.map(|at| at.elapsed()),
        bench.child.process.stopped(),
    );
    let say = bench.folder.say();
    for _ in 0..LIMIT.as_millis() / LOOK.as_millis() {
        if let Some(hang) = bench.outside.look(dump, &bench.record, LOOK, &say) {
            return what + &format!("; it ended: {:?}", hang.outcome);
        }
    }
    let asked_to_stop = Instant::now();
    what += "; asked to stop at its limit, it";
    while asked_to_stop.elapsed() < STOPS {
        let (outside, record) = (&bench.outside, &bench.record);
        if let Some(hang) = outside.look(dump, record, Duration::ZERO, &say) {
            let after = asked_to_stop.elapsed();
            return what + &format!(" ended after {after:?}: {:?}", hang.outcome);
        }
        thread::sleep(Duration::from_millis(10));
    }
    what + &format!(" went on for {STOPS:?}")
}

/// A dump of this kind into a file that takes nothing. `may_hold`: whether the dump may hold the threads of the process
/// while it waits.
fn waits_for_its_file(kind: DumpKind, may_hold: bool) {
    let turn = dbghelp();
    let (begun, pipe) = stuck();
    let pipe = Mutex::new(pipe);
    let asked = Arc::new(Asked::default());
    // Not the kind that the memory of this machine gives.
    let bench = Bench::new({
        let asked = asked.clone();
        move |process, _, _, is_stopped| {
            let ask = || {
                asked.note();
                is_stopped()
            };
            real_dump(&turn, process, &pipe.lock().unwrap(), kind, &ask)
        }
    });
    let mut dump = bench.start();
    // Time that the loop did not run itself does not count.
    for _ in 0..3 {
        let say = bench.folder.say();
        let hang = bench.outside.look(&mut dump, &bench.record, LONG, &say);
        assert!(hang.is_none(), "{:?}", hang.map(|hang| hang.outcome));
    }
    // The dump has begun: it fills the pipe and then waits. Its limit counts only the looks below.
    let reader = first_byte(&bench, &mut dump, &begun, kind, &asked);
    thread::sleep(Duration::from_millis(100));
    let stopped = bench.child.process.stopped().unwrap();
    let held = may_hold && stopped == Some(Stopped::Suspended);
    assert!(stopped.is_none() || held, "{kind:?} {stopped:?}");
    assert!(dump.holding().holds());
    let hang = bench.after_its_limit(&mut dump);
    // The cancel ended it, so it was not given up.
    assert_eq!(
        interrupted(&hang),
        (ERROR_TIMEOUT, "the dump took more than 5000 ms")
    );
    assert!(dump.waited_for_its_file());
    assert!(!dump.never_began());
    assert!(!dump.holding().holds());
    assert_eq!(bench.child.process.stopped().unwrap(), None);
    assert!(bench.child.process.is_running().unwrap());
    assert_eq!(bench.files(), NONE);
    let failed = bench.lines("crash.dumpFailed").remove(0);
    assert_eq!(failed["trigger"], "hangWatchdog");
    let error = &failed["error"];
    assert_eq!(error["code"], "CRASH_DUMP_FAILED");
    assert_eq!(error["params"]["os_error"], ERROR_TIMEOUT);
    // Its thread has ended while nobody reads the pipe.
    until_idle(&bench.outside);
    drop(reader);
}

#[test]
fn a_dump_stopped_at_its_limit_removes_its_part_also_when_the_removal_waits() {
    // After its limit the loop cancels what the thread of the dump waits for, at each look. Under load the removal of the
    // part waited now and then, a cancel ended it, and the part stayed. Here an oplock on the part makes the removal wait.
    let (called, calls) = mpsc::channel();
    let (broke, breaks) = mpsc::channel();
    let broke = Mutex::new(broke);
    let compute = computes(called, |_| Err(cancelled()));
    let bench = Bench::new(move |process, file, kind, is_stopped| {
        // Before the limit, while nothing cancels what the thread does.
        hold_oplock(file, broke.lock().unwrap().clone());
        compute(process, file, kind, is_stopped)
    });
    let mut dump = bench.start();
    calls.recv_timeout(LONG).unwrap();
    let hang = bench.after_its_limit(&mut dump);
    assert_eq!(
        interrupted(&hang),
        (ERROR_TIMEOUT, "the dump took more than 5000 ms")
    );
    // The removal came while the oplock was held, and waited for it.
    breaks.try_recv().unwrap();
    assert_eq!(bench.files(), NONE);
    until_idle(&bench.outside);
}

/// A thread that writes into a pipe that takes nothing, again as soon as a write ends, until it is told to stop. It counts its
/// writes that were cancelled, and it says when it has stopped and no cancel is under way any more.
struct Writer {
    cancels: Cancels,
    thread: Arc<JoinHandle<()>>,
    ended: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    stopped: Receiver<()>,
    _reader: PipeReader,
}

impl Writer {
    /// It is in its first write already.
    fn new(allowed: Allowed) -> Self {
        let (mut reader, mut pipe) = std::io::pipe().unwrap();
        let (tell, stopped) = mpsc::channel();
        let (cancels, ended, stop) = (Cancels::default(), Arc::default(), Arc::default());
        cancels.allow(allowed);
        let thread = thread::spawn({
            let (cancels, ended, stop) = (cancels.clone(), Arc::clone(&ended), Arc::clone(&stop));
            move || {
                while !AtomicBool::load(&stop, Ordering::Relaxed) {
                    pipe.write_all(&[0; 1 << 20]).unwrap_err();
                    AtomicU32::fetch_add(&ended, 1, Ordering::Relaxed);
                }
                cancels.allow(Allowed::Never);
                let _ = tell.send(());
            }
        });
        reader.read_exact(&mut [0]).unwrap();
        Self {
            cancels,
            thread: Arc::new(thread),
            ended,
            stop,
            stopped,
            _reader: reader,
        }
    }

    /// Cancels every few milliseconds until so many writes have ended.
    fn until(&self, ended: u32, is_late: bool) {
        while self.ended.load(Ordering::Relaxed) < ended {
            self.cancels.cancel(&self.thread, is_late);
            thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Without its reader the last write ends.
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Runs it on a thread of its own, because a cancel that does not return can hold up whoever asks for it.
fn bounded(test: fn()) {
    let running = thread::spawn(test);
    let deadline = Instant::now() + LONG;
    while !running.is_finished() {
        assert!(Instant::now() < deadline, "a cancel holds up the test");
        thread::sleep(Duration::from_millis(5));
    }
    running.join().unwrap();
}

#[test]
fn a_cancel_that_does_not_return_holds_up_neither_the_loop_nor_the_end_of_the_dump() {
    bounded(|| {
        let writer = Writer::new(Allowed::Always);
        // Mostly the first cancel meets a thread that is in its next write already.
        writer.until(50, true);
        writer.stop.store(true, Ordering::Relaxed);
        // It may have begun one more write.
        while writer.stopped.try_recv().is_err() {
            writer.cancels.cancel(&writer.thread, true);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(writer.cancels.0.ended_one_late.load(Ordering::Acquire));
    });
}

#[test]
fn a_change_of_what_is_allowed_waits_for_a_cancel_that_does_not_return() {
    bounded(|| {
        let writer = Writer::new(Allowed::Always);
        // As the thread of the dump would find it.
        let has_to_wait = || writer.cancels.0.allowed.try_write().is_err();
        loop {
            writer.cancels.cancel(&writer.thread, false);
            thread::sleep(Duration::from_millis(20));
            // One that is still away after this is none that was only slow.
            if has_to_wait() {
                thread::sleep(Duration::from_millis(200));
                if has_to_wait() {
                    break;
                }
            }
        }
    });
}

#[test]
fn after_the_turn_only_the_limit_cancels_and_at_the_end_nothing_does() {
    bounded(|| {
        for (allowed, is_late, ends) in [
            (Allowed::Always, false, true),
            (Allowed::Always, true, true),
            (Allowed::AtTheLimit, false, false),
            (Allowed::AtTheLimit, true, true),
            (Allowed::Never, true, false),
        ] {
            let writer = Writer::new(allowed);
            if ends {
                writer.until(2, is_late);
            } else {
                for _ in 0..20 {
                    writer.cancels.cancel(&writer.thread, is_late);
                    thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(writer.ended.load(Ordering::Relaxed), 0);
            }
            let ended_one_late = writer.cancels.0.ended_one_late.load(Ordering::Acquire);
            // The other way round nothing is certain: the cancels may still be under way.
            assert!(!ended_one_late || ends && is_late);
        }
    });
}

/// How long the oplock of `hold_oplock` stays once it broke. The removal waits that long, and the loop looks meanwhile.
const HELD: Duration = Duration::from_millis(200);
/// FSCTL_REQUEST_OPLOCK of winioctl.h, and what its request says.
const FSCTL_REQUEST_OPLOCK: u32 = 0x0009_0240;
const OPLOCK_LEVEL_CACHE_READ: u32 = 1;
const OPLOCK_LEVEL_CACHE_HANDLE: u32 = 2;
const REQUEST_OPLOCK_INPUT_FLAG_REQUEST: u32 = 1;

/// Takes a read-handle oplock on the file. A removal of the file breaks it and waits until it is given back, as a removal can
/// wait for a scanner of new files. It is given back `HELD` after it broke, which `broke` hears.
fn hold_oplock(file: &File, broke: mpsc::Sender<()>) {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let (original, flags) = (file.as_raw_handle(), FILE_FLAG_OVERLAPPED);
    // SAFETY: The handle is that of the open file.
    let raw = unsafe { ReOpenFile(original, GENERIC_READ, share, flags) };
    assert_ne!(raw, INVALID_HANDLE_VALUE, "{}", io::Error::last_os_error());
    // SAFETY: A new handle that nothing else owns.
    let oplock = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: Without attributes and name, reset by hand, not set.
    let raw = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    assert!(!raw.is_null(), "{}", io::Error::last_os_error());
    // SAFETY: The same.
    let broken = unsafe { OwnedHandle::from_raw_handle(raw) };
    // The request is pending until the oplock breaks or its handle is closed, so its buffers stay until the program ends.
    let overlapped = Box::leak(Box::new(OVERLAPPED {
        hEvent: broken.as_raw_handle(),
        ..OVERLAPPED::default()
    }));
    // REQUEST_OPLOCK_OUTPUT_BUFFER, 24 bytes, which nobody reads.
    let answer: &mut [u32; 6] = Box::leak(Box::default());
    // REQUEST_OPLOCK_INPUT_BUFFER: version 1 and the length of 12 bytes in the first word, the level, the flags.
    let request: [u32; 3] = [
        1 | (12 << 16),
        OPLOCK_LEVEL_CACHE_READ | OPLOCK_LEVEL_CACHE_HANDLE,
        REQUEST_OPLOCK_INPUT_FLAG_REQUEST,
    ];
    // SAFETY: Each buffer has its size, and the overlapped one and the answer outlive the request.
    let done = unsafe {
        DeviceIoControl(
            oplock.as_raw_handle(),
            FSCTL_REQUEST_OPLOCK,
            request.as_ptr().cast(),
            12,
            answer.as_mut_ptr().cast(),
            24,
            ptr::null_mut(),
            overlapped,
        )
    };
    let error = io::Error::last_os_error();
    // Granted: the request waits for the break.
    let granted = done == 0 && error.raw_os_error() == Some(ERROR_IO_PENDING.cast_signed());
    assert!(granted, "no oplock: {error}");
    thread::spawn(move || {
        let wait = LONG.as_millis() as u32;
        // SAFETY: The event is open.
        if unsafe { WaitForSingleObject(broken.as_raw_handle(), wait) } == WAIT_OBJECT_0 {
            let _ = broke.send(());
            thread::sleep(HELD);
        }
        drop(oplock);
    });
}

#[test]
fn a_process_that_asks_ends_a_dump_that_waits_for_its_file_before_its_limit() {
    let (begun, pipe) = stuck();
    let pipe = Mutex::new(pipe);
    // More than the pipe holds in one write, so the write waits from its first byte on until it is cancelled. A real dump
    // can still be computing when the request comes, and then it stops by itself.
    let bench = Bench::new(move |_, _, _, _| {
        let waited = (&*pipe.lock().unwrap()).write_all(&vec![0; 1 << 20]);
        let error = waited.expect_err("nobody reads the pipe");
        Err(utai_supervise::Error {
            call: "WriteFile",
            os_error: error.raw_os_error().map_or(0, i32::cast_unsigned),
            cleanup: vec![],
        }
        .into())
    });
    let mut dump = bench.start();
    let reader = begun.recv_timeout(LONG).unwrap();
    let (told, tells) = mpsc::channel();
    let turns = bench.crashes.turns.clone();
    thread::spawn(move || told.send(turns.urgent(TURN_LIMIT)));
    // No time of the limit passes, so only the request ends it.
    let (mut hang, mut turn) = (None, None);
    let (outside, record) = (&bench.outside, &bench.record);
    let deadline = Instant::now() + LONG;
    while hang.is_none() || turn.is_none() {
        let say = bench.folder.say();
        if hang.is_none() {
            hang = outside.look(&mut dump, record, Duration::ZERO, &say);
        }
        turn = turn.or_else(|| tells.try_recv().ok());
        let waited_in_vain = turn.as_ref().is_some_and(Result::is_err);
        assert!(!waited_in_vain, "the process waited in vain");
        assert!(Instant::now() < deadline, "the dump goes on");
        thread::sleep(Duration::from_millis(10));
    }
    let detail = "a process asked for its own dump, which goes first";
    assert_eq!(interrupted(&hang.unwrap()), (ERROR_CANCELLED, detail));
    assert!(!dump.waited_for_its_file() && !dump.never_began());
    assert!(dump.gave_way());
    until_idle(&bench.outside);
    drop(reader);
}

#[test]
fn a_dump_that_no_cancel_could_end_waited_for_its_file() {
    let (bench, mut dump, release) = without_end();
    // As the thread of a cancel has it that does not return.
    let _under_way = dump.thread.clone();
    let hang = bench.after(&mut dump, LOOK);
    let detail = "the dump took more than 5000 ms; it did not stop when it was asked to";
    assert_eq!(interrupted(&hang), (ERROR_TIMEOUT, detail));
    assert!(dump.waited_for_its_file() && !dump.never_began());
    drop(release);
    until_idle(&bench.outside);
}

/// A dump that has begun and does not end until the sender is dropped.
fn without_end() -> (Bench, HangDump, mpsc::Sender<()>) {
    let (release, released) = mpsc::channel::<()>();
    let (begins, begun) = mpsc::channel();
    let (released, begins) = (Mutex::new(released), Mutex::new(begins));
    let bench = Bench::new(move |_, _, _, _| {
        begins.lock().unwrap().send(()).unwrap();
        let _ = released.lock().unwrap().recv_timeout(LONG);
        Ok(DumpSource::Snapshot)
    });
    let dump = bench.start();
    begun.recv_timeout(LONG).unwrap();
    (bench, dump, release)
}

#[test]
fn a_dump_that_never_comes_back_is_left_to_itself_and_leaves_nothing() {
    let (bench, mut dump, release) = without_end();
    assert!(bench.outside.is_dumping());
    let say = bench.folder.say();
    let mut looks = 0;
    let hang = loop {
        // The looks of the loop are far enough apart for a cancel that finds nothing.
        while Arc::strong_count(dump.thread.as_ref().unwrap()) > 1 {
            thread::sleep(Duration::from_millis(1));
        }
        if let Some(hang) = bench.outside.look(&mut dump, &bench.record, LOOK, &say) {
            break hang;
        }
        looks += 1;
        assert!(looks < 100);
    };
    // At the limit, and a second after it.
    assert_eq!(looks, 11);
    let detail = "the dump took more than 5000 ms; it did not stop when it was asked to";
    assert_eq!(interrupted(&hang), (ERROR_TIMEOUT, detail));
    assert!(!dump.waited_for_its_file() && !dump.never_began());
    drop(dump);
    // The thread runs on with the turn, but the pass over the error modes no longer waits for it.
    assert!(bench.outside.is_working() && !bench.outside.is_dumping());
    assert_eq!(bench.files().len(), 1);
    // Every other dump fails at once, that of a process that asks as well, instead of waiting for nothing.
    let turns = &bench.crashes.turns;
    assert_eq!(turns.urgent(TURN_LIMIT).err(), Some(NoTurn::LeftBehind));
    let mut next = bench.start();
    let Outcome::Failed(failure) = bench.over(&mut next).outcome else {
        panic!("the next dump did not fail");
    };
    assert_eq!(failure, held_by_one_left_behind());
    assert_eq!(failure.os_error, ERROR_BUSY);
    drop(release);
    until_idle(&bench.outside);
    // What it wrote is no dump.
    assert_eq!(bench.files(), NONE);
    assert_eq!(bench.lines("crash.dumpFailed").len(), 2);
    // Its thread has come back after all.
    assert!(turns.urgent(Duration::ZERO).is_ok());
}

#[test]
fn a_dump_that_waits_behind_another_one_until_its_limit_says_so_and_never_began() {
    let bench = Bench::new(|_, _, _, _| panic!("it had its turn"));
    // The server writes a dump all the time.
    let turn = bench.crashes.turns.urgent(Duration::ZERO).unwrap();
    let mut dump = bench.start();
    // Before, its thread makes its file, and the cancel at the limit would end that instead.
    let deadline = Instant::now() + LONG;
    while bench.crashes.turns.waits() == 0 {
        assert!(Instant::now() < deadline, "it does not wait for its turn");
        thread::sleep(Duration::from_millis(10));
    }
    let hang = bench.after_its_limit(&mut dump);
    let detail = "the dump waited more than 5000 ms for its turn";
    assert_eq!(interrupted(&hang), (ERROR_TIMEOUT, detail));
    assert!(dump.never_began() && !dump.waited_for_its_file());
    assert_eq!(bench.files(), NONE);
    drop(turn);
    until_idle(&bench.outside);
}

#[test]
fn a_dump_ends_with_its_process_or_by_a_failure_of_its_own() {
    let bench = Bench::new(|process, _, _, _| {
        process.terminate(5)?;
        process.wait_until(Instant::now() + LONG)?;
        Err(utai_supervise::Error {
            call: "MiniDumpWriteDump",
            os_error: 0x8007_012B,
            cleanup: vec![],
        }
        .into())
    });
    let hang = bench.over(&mut bench.start());
    let detail = "the process ended meanwhile, os error 0x8007012B";
    assert_eq!(interrupted(&hang), (299, detail));

    let bench = Bench::new(|_, _, _, _| Ok(DumpSource::Snapshot));
    let hang = bench.over(&mut bench.start());
    let Outcome::Failed(failure) = &hang.outcome else {
        panic!("{:?}", hang.outcome);
    };
    assert_eq!(failure.call, "read_dump");
    assert_eq!(bench.files(), NONE);

    let bench = Bench::new(|_, _, _, _| panic!("the test panicked"));
    let hang = bench.over(&mut bench.start());
    let Outcome::Failed(failure) = &hang.outcome else {
        panic!("{:?}", hang.outcome);
    };
    assert_eq!(failure.to_string(), "hang dump failed: its thread panicked");
    // What it had begun is gone as well.
    until_idle(&bench.outside);
    assert_eq!(bench.files(), NONE);
}

/// The error of a snapshot that Windows refused.
fn no_snapshot() -> utai_supervise::Error {
    utai_supervise::Error {
        call: "PssCaptureSnapshot dump",
        os_error: 5,
        cleanup: vec![],
    }
}

#[test]
fn a_dump_of_the_process_itself_says_why_there_was_no_snapshot() {
    let bench = Bench::new(|process, mut file, _, _| {
        file.write_all(&whole_dump(process.pid())).unwrap();
        Ok(DumpSource::Process(no_snapshot()))
    });
    let hang = bench.over(&mut bench.start());
    assert!(matches!(hang.outcome, Outcome::Written { .. }));
    let written = bench.lines("crash.dumpWritten").remove(0);
    let why = "PssCaptureSnapshot dump: Win32 5";
    assert_eq!(written["snapshotFailed"], why);
    until_idle(&bench.outside);
}

#[test]
fn a_dump_of_the_process_itself_that_fails_or_is_stopped_says_why_there_was_no_snapshot() {
    let why = "PssCaptureSnapshot dump: Win32 5";
    // It fails by itself.
    let bench = Bench::new(|_, _, _, _| {
        Err(DumpError {
            error: utai_supervise::Error {
                call: "MiniDumpWriteDump",
                os_error: 0x8007_0070,
                cleanup: vec![],
            },
            without_snapshot: Some(no_snapshot()),
        })
    });
    let hang = bench.over(&mut bench.start());
    let Outcome::Failed(failure) = &hang.outcome else {
        panic!("{:?}", hang.outcome);
    };
    // The record has the detail.
    let detail = format!("os error 0x80070070; there was no snapshot: {why}");
    assert_eq!(failure.detail, detail);
    let failed = bench.lines("crash.dumpFailed").remove(0);
    assert_eq!(failed["snapshotFailed"], why);
    until_idle(&bench.outside);

    // Its limit stops it.
    let (called, calls) = mpsc::channel();
    let bench = Bench::new(computes(called, |_| {
        Err(DumpError {
            without_snapshot: Some(no_snapshot()),
            ..cancelled()
        })
    }));
    let mut dump = bench.start();
    calls.recv_timeout(LONG).unwrap();
    let hang = bench.after_its_limit(&mut dump);
    let detail = format!("the dump took more than 5000 ms; there was no snapshot: {why}");
    assert_eq!(interrupted(&hang), (ERROR_TIMEOUT, detail.as_str()));
    let failed = bench.lines("crash.dumpFailed").remove(0);
    assert_eq!(failed["snapshotFailed"], why);
    until_idle(&bench.outside);
}

/// What `MiniDumpWriteDump` gives when it was asked to stop: ERROR_CANCELLED as an HRESULT.
fn cancelled() -> DumpError {
    let error = utai_supervise::Error {
        call: "MiniDumpWriteDump",
        os_error: 0x8007_04C7,
        cleanup: vec![],
    };
    error.into()
}

/// A writer that tells `called` when it is called and then computes until it is stopped. `stopped` is what it gives then.
fn computes(
    called: mpsc::Sender<()>,
    stopped: fn(&File) -> Result<DumpSource, DumpError>,
) -> impl Fn(&Process, &File, DumpKind, &dyn Fn() -> bool) -> Result<DumpSource, DumpError> {
    let called = Mutex::new(called);
    move |_: &Process, file: &File, _: DumpKind, is_stopped: &dyn Fn() -> bool| {
        called.lock().unwrap().send(()).unwrap();
        let deadline = Instant::now() + LONG;
        while !is_stopped() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        stopped(file)
    }
}

#[test]
fn a_process_that_asks_for_a_dump_goes_first() {
    let (called, calls) = mpsc::channel();
    let bench = Bench::new(computes(called, |_| Err(cancelled())));
    // A dump of the server is being written.
    let turns = &bench.crashes.turns;
    let turn = turns.urgent(LONG).unwrap();
    let mut dump = bench.start();
    assert!(calls.recv_timeout(LOOK).is_err());
    drop(turn);
    calls.recv_timeout(LONG).unwrap();
    // Another process asks.
    let turn = turns.urgent(LONG).unwrap();
    let hang = bench.over(&mut dump);
    let detail = "a process asked for its own dump, which goes first";
    assert_eq!(interrupted(&hang), (ERROR_CANCELLED, detail));
    assert!(dump.gave_way());
    drop(turn);
}

#[test]
fn a_request_stops_only_what_needs_the_turn() {
    // The request comes when the dump is written, and what follows it fails by itself.
    let (called, calls) = mpsc::channel();
    let bench = Bench::new(computes(called, |mut file| {
        file.write_all(b"MDMP").unwrap();
        Ok(DumpSource::Snapshot)
    }));
    let turns = &bench.crashes.turns;
    let mut dump = bench.start();
    calls.recv_timeout(LONG).unwrap();
    let turn = turns.urgent(LONG).unwrap();
    // The turn was given back, so the request cancels nothing any more.
    let allowed = *dump.cancels.0.allowed.read().unwrap();
    assert!(!matches!(allowed, Allowed::Always));
    let hang = bench.over(&mut dump);
    let Outcome::Failed(failure) = &hang.outcome else {
        panic!("{:?}", hang.outcome);
    };
    assert_eq!(failure.call, "read_dump");
    assert!(!dump.gave_way());
    drop(turn);
    until_idle(&bench.outside);
}
