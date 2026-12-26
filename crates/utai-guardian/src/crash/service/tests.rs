// SPDX-License-Identifier: GPL-3.0-or-later
//! The service without a server: each test calls what minidumper calls, in an order of its own.
use super::*;
use crate::crash::{
    Outside, WriteDump,
    tests::{Folder, idle_child, whole_dump},
    turns::{Reason, Stop, Turns, held_by_one_left_behind},
};
use std::{io::Write, sync::mpsc, thread, time::SystemTime};
use utai_crash_format::{
    PANIC_DUMP_CODE, PANIC_DUMPS_MAX, TICKS_PER_MS, announcement_message, filetime,
};
use utai_supervise::Child;
use windows_sys::Win32::Foundation::ERROR_CANCELLED;

const LONG: Duration = Duration::from_secs(60);
const SHORT: Duration = Duration::from_millis(200);
/// The limit ends a second process this long after the first one. What a test does between the two fits into it, also on a
/// busy machine.
const FOR_EACH_OF_TWO: Duration = Duration::from_secs(5);

struct Bench {
    handler: Handler,
    job: Arc<Job>,
    // Dropped after the job, whose processes use it.
    folder: Folder,
}

impl Bench {
    /// `limit`: for one dump. For its turn it has long, because a thread of the test may have to give way first.
    fn new(limit: Duration) -> Self {
        let mut bench = Self::with_the_turn_limit(limit);
        bench.service().turn_limit = LONG;
        bench
    }

    /// To change a limit between two dumps.
    fn service(&mut self) -> &mut Service {
        Arc::get_mut(&mut self.handler.0).unwrap()
    }

    /// With the limit for the turn that the program has.
    fn with_the_turn_limit(limit: Duration) -> Self {
        let folder = Folder::new();
        let job = Arc::new(Job::new().unwrap());
        let voice = Arc::new(Voice::new(folder.shared()));
        let crashes = Arc::new(Crashes::new(folder.path.join("crash"), true));
        let service = Service::new(folder.shared(), voice, Arc::downgrade(&job), crashes, limit);
        Self {
            handler: Handler(Arc::new(service)),
            job,
            folder,
        }
    }

    /// A child that the guardian knows.
    fn child(&self, instance: &str) -> (Child, Arc<Record>) {
        let child = idle_child(&self.job, &self.folder, instance);
        let entry = json!({"role": "test", "instance": instance, "exe": "test"});
        let entry = serde_json::from_value(entry).unwrap();
        let record = Arc::new(Record::new(entry, child.process.clone(), None));
        let shared = self.folder.shared();
        shared.records.lock().unwrap().push(record.clone());
        (child, record)
    }

    fn announce(&self, announcement: &Announcement) {
        self.announce_with(announcement, "");
    }

    fn announce_with(&self, announcement: &Announcement, text: &str) {
        let message = announcement_message(announcement, text);
        let without_header = message[8..].to_vec();
        self.handler
            .on_message(ANNOUNCEMENT_MESSAGE_KIND, without_header);
    }

    /// The request comes, and Windows writes a dump of this process.
    fn dump(&self, pid: u32) {
        let (mut file, path) = self.handler.create_minidump_file().unwrap();
        file.write_all(&whole_dump(pid)).unwrap();
        self.written(file, path);
    }

    fn written(&self, file: File, path: PathBuf) {
        self.handler.on_minidump_created(Ok(MinidumpBinary {
            file,
            path,
            contents: None,
        }));
    }

    /// The request comes, and the disk is full.
    fn fail(&self) {
        drop(self.handler.create_minidump_file().unwrap());
        let full = io::Error::from_raw_os_error(0x8007_0070_u32.cast_signed());
        self.handler.on_minidump_created(Err(full.into()));
    }

    fn events(&self, event: &str) -> Vec<Value> {
        let lines = self.folder.lines().into_iter();
        lines
            .filter(|line| line["evt"] == event)
            .map(|line| line["f"].clone())
            .collect()
    }

    fn files(&self) -> usize {
        fs::read_dir(self.folder.path.join("crash"))
            .unwrap()
            .count()
    }

    /// The records, the oldest first.
    fn records(&self) -> Vec<Value> {
        let entries = fs::read_dir(self.folder.path.join("crash")).unwrap();
        let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
        paths.retain(|path| path.extension().is_some_and(|suffix| suffix == "json"));
        paths.sort();
        let read = |path| serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        paths.iter().map(read).collect()
    }
}

fn announcement(child: &Child, trigger: Trigger) -> Announcement {
    Announcement {
        trigger,
        pid: child.process.pid(),
        thread_id: 1,
        process_start_time: child.process.process_start_time().parse().unwrap(),
        request_time: filetime(SystemTime::now()),
        exception_code: PANIC_DUMP_CODE,
    }
}

fn panic(child: &Child) -> Announcement {
    announcement(child, Trigger::PanicHook)
}

fn crash(child: &Child) -> Announcement {
    announcement(child, Trigger::CrashHandler)
}

/// What became of the only request of this child.
fn outcome(record: &Record) -> Outcome {
    let mut taken = record.requests.take(Instant::now());
    assert_eq!(taken.len(), 1);
    taken.remove(0).outcome
}

fn failure(record: &Record) -> Failure {
    match outcome(record) {
        Outcome::Failed(failure) => failure,
        outcome => panic!("{outcome:?}"),
    }
}

fn until_ended(child: &Child) {
    assert!(child.process.wait_until(Instant::now() + LONG).unwrap());
}

#[test]
fn processes_whose_dumps_fail_at_once_do_not_answer_for_the_next_one() {
    let mut bench = Bench::new(LONG);
    let ((a, of_a), (b, of_b), (c, of_c)) = (bench.child("a"), bench.child("b"), bench.child("c"));
    bench.announce(&panic(&a));
    bench.announce(&panic(&b));
    bench.fail();
    bench.fail();
    // The dump of the next one takes too long.
    bench.service().limit = SHORT;
    bench.announce(&panic(&c));
    let file = bench.handler.create_minidump_file().unwrap();
    until_ended(&c);
    drop(file);
    let cut = io::Error::from_raw_os_error(0x8007_012B_u32.cast_signed());
    bench.handler.on_minidump_created(Err(cut.into()));

    assert!(a.process.is_running().unwrap() && b.process.is_running().unwrap());
    let ended = bench.events("crash.dumpTimeout");
    let instances: Vec<_> = ended.iter().map(|fields| &fields["instance"]).collect();
    assert_eq!(instances, ["c"]);
    let failed = bench.events("crash.dumpFailed");
    let numbers: Vec<_> = failed
        .iter()
        .map(|fields| fields["error"]["params"]["os_error"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [112, 112, 1460]);
    // Nobody can say which of the first two dumps was whose.
    for fields in &failed[..2] {
        assert_eq!(fields["error"]["params"]["role"], "unknown");
        let waiting = fields["waiting"].as_array().unwrap();
        let instances: Vec<_> = waiting.iter().map(|asker| &asker["instance"]).collect();
        assert_eq!(instances, ["a", "b"]);
    }
    assert_eq!(failed[2]["instance"], "c");
    let numbers = [&of_a, &of_b, &of_c].map(|record| failure(record).os_error);
    assert_eq!(numbers, [112, 112, 1460]);
    assert_eq!(bench.files(), 0);
}

#[test]
fn a_dump_that_failed_was_that_of_the_process_that_gets_none_afterwards() {
    let bench = Bench::new(LONG);
    let ((a, of_a), (b, of_b)) = (bench.child("a"), bench.child("b"));
    bench.announce(&panic(&a));
    bench.announce(&panic(&b));
    bench.fail();
    bench.dump(b.process.pid());
    assert!(matches!(outcome(&of_b), Outcome::Written { .. }));
    // Its end does not wait for a dump any more.
    let begun = Instant::now();
    let taken = of_a.requests.take(begun + LONG);
    assert!(begun.elapsed() < LONG);
    assert!(matches!(taken[0].outcome, Outcome::Failed(_)));
}

#[test]
fn a_dump_whose_process_the_limit_ended_is_none_whatever_windows_says() {
    let bench = Bench::new(FOR_EACH_OF_TWO);
    let ((a, of_a), (b, of_b)) = (bench.child("a"), bench.child("b"));
    bench.announce(&panic(&a));
    bench.announce(&crash(&b));
    let (mut file, path) = bench.handler.create_minidump_file().unwrap();
    // It has crashed, so it goes before the one that would live on.
    until_ended(&b);
    assert!(a.process.is_running().unwrap());
    file.write_all(&whole_dump(b.process.pid())).unwrap();
    bench.written(file, path);
    assert_eq!(failure(&of_b).os_error, ERROR_TIMEOUT);
    assert_eq!(bench.events("crash.dumpFailed")[0]["instance"], "b");
    assert_eq!(bench.files(), 0);
    // The other one waits on.
    bench.dump(a.process.pid());
    assert!(matches!(outcome(&of_a), Outcome::Written { .. }));
}

#[test]
fn a_dump_that_goes_on_after_the_limit_ended_another_process_is_kept() {
    let bench = Bench::new(FOR_EACH_OF_TWO);
    let ((a, of_a), (b, of_b)) = (bench.child("a"), bench.child("b"));
    bench.announce(&panic(&a));
    bench.announce(&panic(&b));
    let (mut file, path) = bench.handler.create_minidump_file().unwrap();
    until_ended(&a);
    file.write_all(&whole_dump(b.process.pid())).unwrap();
    bench.written(file, path);
    assert_eq!(bench.events("crash.dumpTimeout")[0]["instance"], "a");
    assert!(matches!(outcome(&of_b), Outcome::Written { .. }));
    assert_eq!(outcome(&of_a), Outcome::Accepted);
}

#[test]
fn a_request_that_never_comes_leaves_a_suspicion_and_costs_nobody_a_dump() {
    let bench = Bench::new(LONG);
    let (c, of_c) = bench.child("c");
    // Nobody can read this, and no request follows.
    bench.handler.on_message(9, vec![1, 2, 3]);
    bench.announce(&crash(&c));
    bench.fail();
    let waiting = json!([{"role": "test", "instance": "c", "pid": c.process.pid()}]);
    assert_eq!(bench.events("crash.dumpFailed")[0]["waiting"], waiting);
    let failure = failure(&of_c);
    assert_eq!((failure.call, failure.os_error), ("MiniDumpWriteDump", 112));
    assert!(failure.detail.ends_with(", for one of 2 requests"));
    // It may have been the dump of the other one, so this process still gets its own.
    bench.announce(&crash(&c));
    bench.dump(c.process.pid());
    assert!(matches!(outcome(&of_c), Outcome::Written { .. }));
}

#[test]
fn an_announcement_is_not_expected_to_have_its_request_for_ever() {
    let mut state = State::default();
    for _ in 0..3 {
        state.expect(None);
    }
    state.failed = 1;
    let now = Instant::now();
    state.over(now);
    assert_eq!((state.expected.len(), state.failed), (3, 1));
    state.expected[2].since = now + REQUEST_WITHIN;
    state.over(now + REQUEST_WITHIN);
    assert_eq!((state.expected.len(), state.failed), (1, 0));
    // As many failed as there were.
    state.failed = 1;
    state.over(now);
    assert_eq!((state.expected.len(), state.failed), (0, 0));
}

#[test]
fn only_a_dump_of_the_announced_process_and_thread_gets_a_name() {
    let bench = Bench::new(LONG);
    let (c, of_c) = bench.child("c");
    bench.announce(&crash(&c));
    let is_shown = |pid, thread_id| {
        let facts = DumpFacts {
            bytes: 0,
            pid,
            thread_id,
            exception_code: None,
            threads: vec![],
        };
        let state = bench.handler.0.lock();
        let waiting = state.waiting().next().unwrap();
        waiting.is_shown_by(&facts)
    };
    let pid = c.process.pid();
    assert!(is_shown(Some(pid), Some(1)) && is_shown(Some(pid), None));
    assert!(!is_shown(Some(pid), Some(2)));
    assert!(!is_shown(Some(pid + 4), Some(1)) && !is_shown(None, Some(1)));
    // A dump of another process is refused, and the one that waits still gets its own.
    bench.dump(pid + 4);
    let refused = json!({"pid": pid + 4, "reason": "notAnnounced", "repeats": 1});
    assert_eq!(bench.events("crash.requestRefused"), [refused]);
    assert_eq!(bench.files(), 0);
    bench.dump(pid);
    assert!(matches!(outcome(&of_c), Outcome::Written { .. }));
}

#[test]
fn the_next_server_expects_nothing_of_the_one_before() {
    let bench = Bench::new(LONG);
    let (c, of_c) = bench.child("c");
    let asked = crash(&c);
    bench.announce(&asked);
    let file = bench.handler.create_minidump_file().unwrap();
    drop(file);
    assert_eq!(bench.files(), 1);
    bench.handler.0.reset();
    assert_eq!(bench.files(), 0);
    assert!(bench.handler.create_minidump_file().is_err());
    // The client sends the same bytes again.
    bench.announce(&asked);
    bench.dump(c.process.pid());
    assert!(matches!(outcome(&of_c), Outcome::Written { .. }));
}

#[test]
fn a_child_that_ended_before_the_server_read_its_announcement_is_told_so() {
    let bench = Bench::new(LONG);
    let (c, of_c) = bench.child("c");
    let asked = crash(&c);
    c.process.terminate(5).unwrap();
    until_ended(&c);
    bench.announce(&asked);
    let refused = json!({"pid": c.process.pid(), "reason": "processEnded", "repeats": 1});
    assert_eq!(bench.events("crash.requestRefused"), [refused]);
    assert_eq!(outcome(&of_c), Outcome::Refused(Refusal::ProcessEnded));
    // Its request comes as well and gets no line of its own.
    assert!(bench.handler.create_minidump_file().is_err());
    assert_eq!(bench.events("crash.requestRefused").len(), 1);
}

#[test]
fn a_process_that_the_guardian_did_not_start_has_the_same_limit_and_a_record_of_each_request() {
    let bench = Bench::new(LONG);
    let grandchild = idle_child(&bench.job, &bench.folder, "grandchild");
    let asked = panic(&grandchild);
    // Far more than one of ours sends.
    for number in 0..100 {
        bench.announce(&Announcement {
            request_time: asked.request_time + number * TICKS_PER_MS,
            ..asked
        });
    }
    let accepted = bench.events("crash.dumpRequested");
    assert_eq!(accepted.len(), PANIC_DUMPS_MAX as usize);
    assert_eq!(accepted[0]["role"], "unknown");
    let refused = &bench.events("crash.requestRefused")[0];
    assert_eq!(refused["reason"], "panicLimit");
    let records = bench.records();
    assert_eq!(records.len(), 16);
    for record in &records {
        assert_eq!(record["role"], "unknown");
        assert_eq!(record["noDumpReason"], "refused");
        assert_eq!(record["noDumpDetail"], "panicLimit");
    }
    bench.dump(grandchild.process.pid());
    let file = &bench.events("crash.dumpWritten")[0]["file"];
    assert!(file.as_str().unwrap().starts_with("unknown-"));
    let records = bench.records();
    assert_eq!(records.len(), 17);
    assert!(records.iter().any(|record| record["dumpFile"] == *file));
}

#[test]
fn the_text_of_windows_in_a_panic_reaches_neither_the_log_nor_the_record() {
    let bench = Bench::new(LONG);
    let grandchild = idle_child(&bench.job, &bench.folder, "grandchild");
    // As `expect` says an error of Windows: with its text, in the language of the user. A process that is not ours
    // sends it as it is.
    let text = format!("failed: {:?}", io::Error::from_raw_os_error(5));
    assert!(text.contains("message: \""), "{text}");
    bench.announce_with(&panic(&grandchild), &text);
    bench.dump(grandchild.process.pid());
    let cleaned = "failed: Os { code: 5, kind: PermissionDenied }";
    assert_eq!(bench.events("crash.dumpRequested")[0]["message"], cleaned);
    let records = bench.records();
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["panicMessage"], cleaned);
}

#[test]
fn a_failure_that_may_be_that_of_another_process_has_a_record_when_it_is_certain() {
    let bench = Bench::new(LONG);
    let [one, two] = ["one", "two"].map(|name| idle_child(&bench.job, &bench.folder, name));
    bench.announce(&panic(&one));
    bench.announce(&panic(&two));
    bench.fail();
    assert_eq!(bench.files(), 0);
    bench.dump(two.process.pid());
    let of = |child: &Child| {
        let records = bench.records().into_iter();
        let mut records = records.filter(|record| record["pid"] == child.process.pid());
        let record = records.next().unwrap();
        assert!(records.next().is_none());
        record
    };
    assert_eq!(of(&one)["noDumpReason"], "writeFailed");
    assert!(of(&two).get("dumpFile").is_some());
    // Nobody waits for their ends, so nothing of them has to stay when the folder is full.
    assert!(bench.handler.0.crashes.files.held().is_empty());
}

#[test]
fn a_dump_fails_because_its_process_ended_only_if_the_limit_did_not_end_it() {
    let mut bench = Bench::new(LONG);
    let ((a, of_a), (b, of_b), (c, of_c)) = (bench.child("a"), bench.child("b"), bench.child("c"));
    // Windows writes a dump, and somebody ends the process meanwhile.
    bench.announce(&crash(&a));
    let file = bench.handler.create_minidump_file().unwrap();
    a.process.terminate(5).unwrap();
    until_ended(&a);
    drop(file);
    let gone = || io::Error::from_raw_os_error(0x8007_0005_u32.cast_signed());
    bench.handler.on_minidump_created(Err(gone().into()));
    assert!(matches!(outcome(&of_a), Outcome::Interrupted(_)));

    bench.service().limit = SHORT;
    bench.announce(&crash(&b));
    let file = bench.handler.create_minidump_file().unwrap();
    until_ended(&b);
    drop(file);
    bench.handler.on_minidump_created(Err(gone().into()));
    assert!(matches!(outcome(&of_b), Outcome::Failed(_)));
    bench.service().limit = LONG;

    // It has its answer and ends, and that says nothing about its dump.
    bench.handler.on_message(9, vec![]);
    bench.handler.on_message(9, vec![]);
    bench.announce(&crash(&c));
    bench.fail();
    c.process.terminate(5).unwrap();
    until_ended(&c);
    bench.fail();
    assert!(matches!(outcome(&of_c), Outcome::Failed(_)));
}

/// The turn of a dump of a process that hangs, which gives it up so long after a process has asked.
fn hang_dump(turns: &Arc<Turns>, after: Duration) -> (Arc<Stop>, thread::JoinHandle<()>) {
    let stop = Arc::new(Stop::default());
    let turn = turns.patient(&stop).unwrap();
    let asked = stop.clone();
    let thread = thread::spawn(move || {
        let deadline = Instant::now() + LONG;
        while asked.reason().is_none() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(after);
        drop(turn);
    });
    (stop, thread)
}

#[test]
fn a_process_that_asks_goes_before_one_that_hangs_and_both_turns_end_with_their_dumps() {
    let bench = Bench::new(LONG);
    let (a, of_a) = bench.child("a");
    let turns = &bench.handler.0.crashes.turns;
    let (stop, thread) = hang_dump(turns, Duration::ZERO);
    bench.announce(&crash(&a));
    bench.dump(a.process.pid());
    assert!(matches!(outcome(&of_a), Outcome::Written { .. }));
    assert_eq!(stop.reason(), Some(Reason::Request));
    thread.join().unwrap();
    assert!(turns.urgent(Duration::ZERO).is_ok());

    // The server ends in the middle of a dump.
    bench.announce(&crash(&a));
    drop(bench.handler.create_minidump_file().unwrap());
    assert!(turns.urgent(Duration::ZERO).is_err());
    bench.handler.0.reset();
    assert!(turns.urgent(Duration::ZERO).is_ok());
}

#[test]
fn a_request_whose_turn_does_not_come_has_no_dump_and_the_next_one_has() {
    let bench = Bench::with_the_turn_limit(LONG);
    let (a, of_a) = bench.child("a");
    let turns = &bench.handler.0.crashes.turns;
    // This one does not give way.
    let stop = Arc::new(Stop::default());
    let turn = turns.patient(&stop).unwrap();
    bench.announce(&crash(&a));
    assert!(bench.handler.create_minidump_file().is_err());
    let late = failure(&of_a);
    assert_eq!(late.os_error, ERROR_TIMEOUT);
    let detail = "the dump of a process that hangs did not give way within 3000 ms";
    assert_eq!(late.detail, detail);
    let failed = bench.events("crash.dumpFailed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["instance"], "a");
    // Not even its file was made.
    assert!(!bench.folder.path.join("crash").exists());
    // Then it is given up and left to its thread, and the next request does not wait for nothing.
    turns.left_behind(&stop);
    bench.announce(&crash(&a));
    assert!(bench.handler.create_minidump_file().is_err());
    assert_eq!(failure(&of_a), held_by_one_left_behind());
    drop(turn);
    bench.announce(&crash(&a));
    bench.dump(a.process.pid());
    assert!(matches!(outcome(&of_a), Outcome::Written { .. }));
}

#[test]
fn the_wait_for_the_turn_is_part_of_the_limit_of_a_dump() {
    let bench = Bench::new(SHORT);
    let (a, _) = bench.child("a");
    // The dump of a process that hangs gives way only after the whole limit.
    let (_, thread) = hang_dump(&bench.handler.0.crashes.turns, 2 * SHORT);
    bench.announce(&crash(&a));
    let (file, _) = bench.handler.create_minidump_file().unwrap();
    until_ended(&a);
    thread.join().unwrap();
    drop(file);
    let cut = io::Error::from_raw_os_error(0x8007_012B_u32.cast_signed());
    bench.handler.on_minidump_created(Err(cut.into()));
    // Nothing of the limit was left. How soon the process has ended after that is up to the machine.
    let pid = a.process.pid();
    let ended = json!({"role": "test", "instance": "a", "pid": pid, "limitMs": 200, "leftMs": 0});
    assert_eq!(bench.events("crash.dumpTimeout"), [ended]);
}

#[test]
fn the_wait_for_the_turn_shortens_only_the_limit_of_the_first_process_that_is_ended() {
    let bench = Bench::new(2 * SHORT);
    let ((a, _), (b, _)) = (bench.child("a"), bench.child("b"));
    // The dump of a process that hangs gives way after half of the limit.
    let (_, thread) = hang_dump(&bench.handler.0.crashes.turns, SHORT);
    bench.announce(&crash(&a));
    bench.announce(&crash(&b));
    let (file, _) = bench.handler.create_minidump_file().unwrap();
    // The dump goes on after the end of the first one, so it is that of the other one, which has the whole limit.
    until_ended(&a);
    until_ended(&b);
    thread.join().unwrap();
    drop(file);
    let cut = io::Error::from_raw_os_error(0x8007_012B_u32.cast_signed());
    bench.handler.on_minidump_created(Err(cut.into()));
    let ended = bench.events("crash.dumpTimeout");
    let instances: Vec<_> = ended.iter().map(|fields| &fields["instance"]).collect();
    assert_eq!(instances, ["a", "b"]);
    assert!(ended[0]["leftMs"].as_u64().unwrap() <= 200, "{ended:?}");
    assert_eq!(ended[1]["leftMs"], 400);
}

#[test]
fn a_process_that_crashes_while_it_is_dumped_for_its_hang_has_the_dump_of_its_crash() {
    let bench = Bench::new(LONG);
    let (a, of_a) = bench.child("a");
    let (began, begins) = mpsc::channel();
    let began = Mutex::new(began);
    let crashes = bench.handler.0.crashes.clone();
    // A dump that computes, so only the question whether it is still wanted stops it.
    let write: WriteDump = Arc::new(move |_, _, _, is_stopped| {
        began.lock().unwrap().send(()).unwrap();
        let deadline = Instant::now() + LONG;
        while !is_stopped() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        Err(utai_supervise::Error {
            call: "MiniDumpWriteDump",
            os_error: 0x8007_04C7,
            cleanup: vec![],
        }
        .into())
    });
    let outside = Outside::new(crashes, write, LONG);
    let mut dump = outside.start(&of_a, || {});
    begins.recv_timeout(LONG).unwrap();
    bench.announce(&crash(&a));
    bench.dump(a.process.pid());
    assert!(matches!(outcome(&of_a), Outcome::Written { .. }));
    let deadline = Instant::now() + LONG;
    let hang = loop {
        let say = bench.folder.say();
        if let Some(hang) = outside.look(&mut dump, &of_a, Duration::ZERO, &say) {
            break hang;
        }
        assert!(Instant::now() < deadline, "the dump goes on");
        thread::sleep(Duration::from_millis(5));
    };
    let Outcome::Interrupted(failure) = hang.outcome else {
        panic!("{:?}", hang.outcome);
    };
    let detail = "a process asked for its own dump, which goes first";
    assert_eq!(
        (failure.os_error, failure.detail.as_str()),
        (ERROR_CANCELLED, detail)
    );
    let written = bench.events("crash.dumpWritten");
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["trigger"], "crashHandler");
    let failed = bench.events("crash.dumpFailed");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["trigger"], "hangWatchdog");
}
