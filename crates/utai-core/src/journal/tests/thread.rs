// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::journal::{
    format::GROUP_BYTES,
    mark::{self, LAST},
    store::Store,
    thread::GROWTH,
};
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Seek, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};
use utai_log::Logger;
use utai_protocol::types::{DocSetAside, DocSetAsideReason};
use utai_storage::{Failure, PATIENCE, Waited};

const RUN: &str = "0123456789abcdef0123456789abcdef";
const OTHER_RUN: &str = "ffffffffffffffffffffffffffffffff";
/// As core does it by itself.
const OPEN: Job = Job::Open { again: false };
pub(crate) const DISK_FULL: i32 = 112;
const MAPPED: i32 = 1224;
/// Much longer than any step takes, also on a busy machine, and much shorter than the limit of a test run. It is there
/// for a hang and decides nothing else (docs/dev/ci.md).
pub(crate) const DEADLINE: Duration = Duration::from_secs(90);

/// A data root of its own for each test, with the log of the thread in it.
pub(crate) struct Root(pub PathBuf);
impl Root {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        loop {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("journal-test-{}-{number}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            match fs::create_dir(&folder) {
                Ok(()) => {
                    fs::create_dir(folder.join("logs")).unwrap();
                    return Root(folder);
                }
                // A red run leaves its folders, and Windows gives process ids out again.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error:?}", folder.display()),
            }
        }
    }
    pub fn journal(&self) -> PathBuf {
        self.0.join(r"recovery\document.utai-journal")
    }
    pub fn kept(&self) -> PathBuf {
        self.kept_as(1)
    }
    fn kept_as(&self, number: u32) -> PathBuf {
        let name = format!("utai-journal.kept-{number}");
        self.journal().with_extension(name)
    }
    /// The document in the file that was kept with this number.
    fn kept_document(&self, number: u32) -> Document {
        let kept = File::open(self.kept_as(number)).unwrap();
        read_journal(kept).unwrap().document
    }
    /// What the user is told of the first file that was set aside, or of a damaged one that could not be.
    pub fn aside(
        &self,
        reason: DocSetAsideReason,
        kept: bool,
        detail: &str,
    ) -> Option<DocSetAside> {
        Some(DocSetAside {
            reason,
            path: self.journal().to_string_lossy().into(),
            kept_as: kept.then(|| self.kept().to_string_lossy().into()),
            detail: detail.into(),
        })
    }
    pub fn read(&self) -> Vec<u8> {
        fs::read(self.journal()).unwrap()
    }
    /// Without the lock and the mark.
    fn names(&self) -> Vec<String> {
        let entries = fs::read_dir(self.0.join("recovery")).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != "replay.mark")
            .collect();
        names.sort();
        assert_eq!(names.pop().as_deref(), Some("lock"));
        names
    }
    pub fn mark(&self) -> PathBuf {
        self.0.join(r"recovery\replay.mark")
    }
    /// The number of the opening and the place that the mark of this run has.
    fn marked(&self, run: &str) -> Option<(u32, u64)> {
        let mark = fs::read_to_string(self.mark()).ok()?;
        let parts: Vec<_> = mark.trim_end().split(' ').collect();
        assert_eq!((parts.len(), parts[0]), (3, run));
        Some((parts[1].parse().unwrap(), parts[2].parse().unwrap()))
    }
    /// A mark as an opening leaves it that ended core.
    pub fn set_mark(&self, run: &str, starts: u32, place: u64) {
        fs::write(self.mark(), mark::line(run, starts, place)).unwrap();
    }
    pub fn header(&self) -> Value {
        let text = String::from_utf8(self.read()).unwrap();
        serde_json::from_str(&text.lines().next().unwrap()[9..]).unwrap()
    }
    /// The fields of each line of the log with this event.
    pub fn logged(&self, event: &str) -> Vec<Value> {
        let lines = self.lines_of(event).into_iter();
        lines.map(|mut line| line["f"].take()).collect()
    }
    /// Each line of the log with this event.
    pub fn lines_of(&self, event: &str) -> Vec<Value> {
        let mut lines = vec![];
        for file in fs::read_dir(self.0.join("logs")).unwrap() {
            let text = fs::read_to_string(file.unwrap().path()).unwrap();
            // The thread may be writing the last line right now.
            for line in text.split_inclusive('\n').filter(|l| l.ends_with('\n')) {
                let line: Value = serde_json::from_str(line).unwrap();
                if line["evt"] == event {
                    lines.push(line);
                }
            }
        }
        lines
    }
    fn start(&self, run: &str) -> Thread {
        self.start_with(run, Files::new(self.0.clone()))
    }
    fn start_with(&self, run: &str, store: impl Store) -> Thread {
        let log = Logger::new(&self.0.join("logs"), "core", "core", run).unwrap();
        let (send, answers) = mpsc::channel();
        let answer = move |answer| send.send(answer).is_ok();
        let jobs = start(store, run.into(), Arc::new(log), answer).unwrap();
        Thread { jobs, answers }
    }
    /// The document that a core of another run finds.
    pub fn document(&self) -> Document {
        // A core that has ended can still have a journal thread with the lock, for longer than another core waits for it.
        let until = Instant::now() + DEADLINE;
        drop(utai_storage::claim(&self.0, r"recovery\lock", until).unwrap());
        let thread = self.start(OTHER_RUN);
        let document = thread.open().unwrap();
        thread.end();
        Arc::unwrap_or_clone(document)
    }
    /// Holds the journal as a program does that does not let it be replaced.
    pub fn reader(&self) -> File {
        reader(&self.journal())
    }
    /// Holds the journal as a program does that writes it. Core cannot open it then.
    pub fn writer(&self) -> File {
        const SHARE_EVERYTHING: u32 = 0x7;
        let mut options = OpenOptions::new();
        options.write(true).share_mode(SHARE_EVERYTHING);
        options.open(self.journal()).unwrap()
    }
    /// Another program has the partial file of the next start anew open to delete it. The new journal then gets its name,
    /// but cannot be opened.
    fn deleter(&self) -> File {
        self.deleter_of(&self.journal())
    }
    fn deleter_of(&self, file: &Path) -> File {
        const DELETE: u32 = 0x0001_0000;
        const SHARE_EVERYTHING: u32 = 0x7;
        let name = file.file_name().unwrap().to_str().unwrap();
        let partial = file.with_file_name(format!("{name}.utai-partial"));
        fs::write(&partial, "").unwrap();
        let mut options = OpenOptions::new();
        options.access_mode(DELETE).share_mode(SHARE_EVERYTHING);
        options.open(partial).unwrap()
    }
    /// Nobody can write a new journal, as on a full disk: another program has the name that its partial file gets.
    fn no_new_journal(&self) -> File {
        let partial = self.0.join(r"recovery\document.utai-journal.utai-partial");
        let mut options = OpenOptions::new();
        options.write(true).create(true).share_mode(0);
        options.open(partial).unwrap()
    }
    fn read_only(&self, file: &str, on: bool) {
        let path = self.0.join("recovery").join(file);
        let mut rights = fs::metadata(&path).unwrap().permissions();
        rights.set_readonly(on);
        fs::set_permissions(path, rights).unwrap();
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn reader(path: &Path) -> File {
    const SHARE_READ_AND_WRITE: u32 = 0x1 | 0x2;
    let mut options = OpenOptions::new();
    options.read(true).share_mode(SHARE_READ_AND_WRITE);
    options.open(path).unwrap()
}

struct Thread {
    jobs: Sender<Job>,
    answers: Receiver<Answer>,
}
impl Thread {
    fn answer(&self) -> Answer {
        self.answers.recv_timeout(DEADLINE).expect("an answer")
    }
    fn ask(&self, job: Job) -> Answer {
        self.jobs.send(job).unwrap();
        self.answer()
    }
    fn opened(&self, job: Job) -> (Result<Arc<Document>, Fault>, Option<DocSetAside>) {
        let new = matches!(job, Job::New | Job::Before);
        let answer = self.ask(job);
        match answer.outcome {
            Outcome::Opened(opened) if !new => (opened, answer.set_aside),
            Outcome::New(begun) if new => (begun, answer.set_aside),
            other => panic!("{other:?}"),
        }
    }
    fn open(&self) -> Result<Arc<Document>, Fault> {
        self.opened(OPEN).0
    }
    fn change(&self, job: Job) -> Result<(), Refused> {
        match self.ask(job).outcome {
            Outcome::Recorded(recorded) => recorded,
            other => panic!("{other:?}"),
        }
    }
    fn recorded(&self, editor: &mut Editor, commands: &[DocCommand]) {
        self.change(editor.append(commands)).unwrap();
    }
    /// A change that has to be refused with this error of Windows. Core then goes back to the document before it.
    fn refused(&self, editor: &mut Editor, commands: &[DocCommand], os_errors: &[u32]) {
        let before = editor.0.clone();
        let refused = self.change(editor.append(commands)).unwrap_err();
        match refused.fault {
            Fault::CannotWrite { os_error, .. } => {
                assert!(os_errors.contains(&os_error), "{os_error}")
            }
            other => panic!("{other:?}"),
        }
        assert!(refused.instead.is_none());
        editor.0 = before;
    }
    /// What the job at the end of core gives.
    fn last(&self) -> Result<(), Fault> {
        match self.ask(Job::End).outcome {
            Outcome::Ended(ended) => ended,
            other => panic!("{other:?}"),
        }
    }
    /// Returns when the thread has given back all its files.
    fn end(self) {
        drop(self.jobs);
        let nothing = self.answers.recv_timeout(DEADLINE);
        assert_eq!(nothing.unwrap_err(), RecvTimeoutError::Disconnected);
    }
}

/// What another core does with the journal when the lock is given back the next time.
type Meanwhile = Box<dyn FnOnce(&Path) + Send>;
/// No cut works until the test or [`Script::meanwhile`] ends that.
pub(crate) const STUCK: u32 = u32::MAX;

/// What goes wrong with the files, and when.
#[derive(Default)]
pub(crate) struct Script {
    /// The next append writes so many bytes of the record and fails.
    pub append_fails_after: Option<usize>,
    /// So many cuts fail and leave the file as it is, and so many flushes without anything to write. A refused group is cut
    /// again and again, so a test that needs it in the file says [`STUCK`].
    pub cuts_fail: u32,
    flushes_fail: u32,
    /// So many files beside the journal cannot be written.
    pub keeps_fail: u32,
    /// From then on the cuts do not fail any more.
    pub meanwhile: Option<Meanwhile>,
    /// The next append says that it begins and waits until the test drops its end.
    pub append_waits: Option<Gate>,
    /// What happens right before the next starts anew, the first of them for the next one.
    before_starts: VecDeque<Box<dyn FnOnce() + Send>>,
    claims: u32,
}
pub(crate) struct Gate {
    begun: Sender<()>,
    go_on: Receiver<()>,
}
impl Gate {
    /// The gate, what tells that a call stands before it, and what opens it.
    pub fn new() -> (Self, Receiver<()>, Sender<()>) {
        let (begun, stands) = mpsc::channel();
        let (open, go_on) = mpsc::channel();
        (Self { begun, go_on }, stands, open)
    }
    pub fn pass(self) {
        self.begun.send(()).unwrap();
        let _ = self.go_on.recv_timeout(DEADLINE);
    }
}

/// The real files, with a disk that follows the script.
pub(crate) struct Disk(Files, Arc<Mutex<Script>>);
impl Disk {
    pub fn new(root: &Root) -> (Self, Arc<Mutex<Script>>) {
        let script = Arc::<Mutex<Script>>::default();
        (Self(Files::new(root.0.clone()), script.clone()), script)
    }
    fn script(&self) -> MutexGuard<'_, Script> {
        self.1.lock().unwrap()
    }
    fn fails(&self, os_error: i32) -> Failure {
        Failure {
            path: self.0.path().into(),
            os_error,
            waited: None,
            replaced: false,
        }
    }
}
impl Store for Disk {
    fn path(&self) -> &Path {
        self.0.path()
    }
    fn claim(&mut self, until: Instant) -> Result<(), Failure> {
        let meanwhile = {
            let mut script = self.script();
            script.claims += 1;
            if script.meanwhile.is_some() {
                script.cuts_fail = 0;
            }
            script.meanwhile.take()
        };
        if let Some(meanwhile) = meanwhile {
            let path = self.0.path().to_owned();
            self.0 = Files::new(path.ancestors().nth(2).unwrap().into());
            meanwhile(&path);
        }
        self.0.claim(until)
    }
    fn has_lock(&self) -> bool {
        self.0.has_lock()
    }
    fn open(&mut self, write: bool, until: Instant) -> Result<bool, Failure> {
        self.0.open(write, until)
    }
    fn close(&mut self) {
        self.0.close();
    }
    fn end(&self) -> Option<u64> {
        self.0.end()
    }
    fn content(&mut self) -> impl Read + Seek {
        self.0.content()
    }
    fn waited(&mut self) -> Option<Waited> {
        self.0.waited()
    }
    fn flush(&mut self) -> Result<(), Failure> {
        let fails = self.script().flushes_fail;
        if fails > 0 {
            self.script().flushes_fail -= 1;
            return Err(self.fails(DISK_FULL));
        }
        self.0.flush()
    }
    fn append(&mut self, bytes: &[u8], until: Instant) -> Result<Option<Waited>, Failure> {
        let gate = self.script().append_waits.take();
        if let Some(gate) = gate {
            gate.pass();
        }
        let part = self.script().append_fails_after.take();
        if let Some(part) = part {
            self.0.append(&bytes[..part.min(bytes.len())], until)?;
            return Err(self.fails(DISK_FULL));
        }
        self.0.append(bytes, until)
    }
    fn cut(&mut self, end: u64) -> Result<(), Failure> {
        let fails = self.script().cuts_fail;
        if fails > 0 {
            self.script().cuts_fail -= 1;
            return Err(self.fails(MAPPED));
        }
        self.0.cut(end)
    }
    fn keep(
        &mut self,
        name: &Path,
        bytes: &[u8],
        until: Instant,
    ) -> Result<Option<Waited>, Failure> {
        let fails = self.script().keeps_fail;
        if fails > 0 {
            self.script().keeps_fail -= 1;
            return Err(self.fails(DISK_FULL));
        }
        self.0.keep(name, bytes, until)
    }
    fn start(
        &mut self,
        bytes: &[u8],
        keep: Option<&Path>,
        until: Instant,
    ) -> Result<Option<Waited>, Failure> {
        let before = self.script().before_starts.pop_front();
        if let Some(before) = before {
            before();
        }
        self.0.start(bytes, keep, until)
    }
    fn mark(&self) -> Option<Vec<u8>> {
        self.0.mark()
    }
    fn begin_mark(&mut self) -> std::io::Result<File> {
        self.0.begin_mark()
    }
    fn remove_mark(&mut self, until: Instant) -> std::io::Result<()> {
        self.0.remove_mark(until)
    }
}

/// Waits for something that the thread does without an answer.
pub(crate) fn until(done: impl Fn() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !done() {
        assert!(Instant::now() < deadline, "it never happened");
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn os_error(fault: Fault) -> u32 {
    match fault {
        Fault::CannotRead { os_error, .. } => os_error,
        other => panic!("{other:?}"),
    }
}
/// A journal with a format, a track and two records behind the base, and what core has then.
fn with_records(root: &Root) -> Editor {
    let mut editor = Editor::default();
    let thread = root.start(RUN);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    thread.recorded(&mut editor, &[gain(-1.0)]);
    thread.end();
    editor
}
/// Changes that make the journal longer by the largest group and leave little in the document.
fn grow(thread: &Thread, editor: &mut Editor) {
    let id = "00000000-0000-4000-8000-000000000099";
    let path = GROUP_BYTES - 1000;
    let remove = command("clip.remove", Some(id), json!({}));
    thread.recorded(editor, &[add_clip(id, path), remove]);
}

#[test]
fn what_was_recorded_is_there_again_and_the_file_comes_with_the_first_change() {
    let root = Root::new();
    let mut editor = Editor::default();
    let thread = root.start(RUN);
    assert_eq!(*thread.open().unwrap(), Document::default());
    assert!(root.names().is_empty());
    thread.recorded(&mut editor, &[set_format()]);
    thread.recorded(&mut editor, &[add_track(), gain(-1.0)]);
    thread.recorded(&mut editor, &[gain(3.2798866426639313e-9)]);
    assert_eq!(root.names(), ["document.utai-journal"]);
    // While the first core has the lock, no other one gets the document.
    let second = root.start(RUN);
    match second.open() {
        Err(Fault::CannotRead { path, os_error }) => {
            assert!(path.ends_with("lock") && os_error == 32, "{path:?}");
        }
        other => panic!("{other:?}"),
    }
    let id = root.header()["document"].clone();
    thread.end();

    assert_eq!(*second.open().unwrap(), editor.0);
    second.recorded(&mut editor, &[gain(-2.0)]);
    second.end();
    assert_eq!(root.document(), editor.0);
    assert_eq!(root.header()["document"], id);
    assert_eq!(root.header()["test"], Value::Null);
}

#[test]
fn an_answer_comes_after_the_append_and_before_the_journal_is_started_anew() {
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let mut editor = Editor::default();
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);

    let (gate, stands, open) = Gate::new();
    script.lock().unwrap().append_waits = Some(gate);
    thread.jobs.send(editor.append(&[gain(-1.0)])).unwrap();
    stands.recv_timeout(DEADLINE).unwrap();
    assert!(
        thread.answers.try_recv().is_err(),
        "told before it was recorded"
    );
    drop(open);
    assert!(matches!(thread.answer().outcome, Outcome::Recorded(Ok(()))));

    let (gate, stands, open) = Gate::new();
    let before = Box::new(move || gate.pass());
    script.lock().unwrap().before_starts.push_back(before);
    while (root.read().len() as u64) < GROWTH {
        // The answer of the last one comes although the new journal has to wait.
        grow(&thread, &mut editor);
    }
    stands.recv_timeout(DEADLINE).unwrap();
    drop(open);
    thread.end();
    assert!(root.read().len() < GROUP_BYTES / 2);
    assert_eq!(root.document(), editor.0);
}

#[test]
fn the_journal_of_a_long_document_grows_by_its_base_before_it_is_started_anew() {
    let root = Root::new();
    let mut editor = Editor::default();
    editor.group(&[set_format(), add_track()]);
    for n in 0..6 {
        let id = format!("00000000-0000-4000-8000-00000000010{n}");
        editor.group(&[add_clip(&id, GROUP_BYTES)]);
    }
    let thread = root.start(RUN);
    thread.open().unwrap();
    let begin = Job::Begin(Arc::new(editor.0.clone()));
    thread.change(begin).unwrap();
    let base = root.read().len();
    assert!(base as u64 > GROWTH + 2 * GROUP_BYTES as u64);
    let mut longest = base;
    loop {
        grow(&thread, &mut editor);
        // Its answer comes after the start anew, if there was one.
        thread.recorded(&mut editor, &[gain(-1.0)]);
        let length = root.read().len();
        if length < longest {
            break;
        }
        assert!(length < 3 * base, "never started anew");
        longest = length;
    }
    assert!(longest + GROUP_BYTES + 1000 > 2 * base, "{longest} {base}");
    thread.end();
    assert_eq!(root.document(), editor.0);
}

#[test]
fn the_growth_of_a_journal_counts_from_its_base_for_the_next_core_too() {
    let root = Root::new();
    let mut editor = Editor::default();
    let thread = root.start(RUN);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    for _ in 0..3 {
        grow(&thread, &mut editor);
    }
    thread.end();
    assert!(root.read().len() as u64 > GROWTH / 2);
    let thread = root.start(RUN);
    thread.open().unwrap();
    for _ in 0..2 {
        grow(&thread, &mut editor);
    }
    thread.end();
    assert!(root.read().len() < GROUP_BYTES / 2);
    assert_eq!(root.document(), editor.0);
}

#[test]
fn a_group_that_cannot_be_recorded_is_refused_and_the_next_one_goes_on() {
    // A part of the record was written; nothing of it; all of it, but the flush failed.
    for written in [20, 0, usize::MAX] {
        for cuts_fail in [0, 1, STUCK] {
            let root = Root::new();
            let (disk, script) = Disk::new(&root);
            let mut editor = Editor::default();
            let thread = root.start_with(RUN, disk);
            thread.open().unwrap();
            thread.recorded(&mut editor, &[set_format(), add_track()]);
            let good = root.read();

            script.lock().unwrap().append_fails_after = Some(written);
            script.lock().unwrap().cuts_fail = cuts_fail;
            thread.refused(&mut editor, &[gain(-1.0), gain(-2.0)], &[DISK_FULL as u32]);
            if cuts_fail == 0 {
                assert_eq!(root.read(), good);
            }
            // The file is read again, but the rest cannot be cut off now either.
            if cuts_fail == STUCK && written > 0 {
                thread.refused(&mut editor, &[gain(-3.0)], &[MAPPED as u32]);
            }
            script.lock().unwrap().cuts_fail = 0;
            thread.recorded(&mut editor, &[gain(-4.0)]);
            thread.recorded(&mut editor, &[gain(-5.0)]);
            let claims = match (cuts_fail, written) {
                (0, _) => 1,
                (STUCK, 1..) => 3,
                _ => 2,
            };
            assert_eq!(script.lock().unwrap().claims, claims);
            thread.end();
            assert_eq!(root.document(), editor.0, "{written} {cuts_fail}");
        }
    }
}

pub(crate) fn header_end(journal: &[u8]) -> usize {
    journal.iter().position(|byte| *byte == b'\n').unwrap() + 1
}
/// Appends a change behind what the journal has.
pub(crate) fn another_core_goes_on(path: &Path) {
    let mut other = Editor(read_journal(File::open(path).unwrap()).unwrap().document);
    let group = other.group(&[gain(-7.0)]);
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    let line = group.line(Some(other.0.revision()));
    file.write_all(&line).unwrap();
}
/// A journal that has to be read again, and what another core does with it before that. The second document has the
/// change that was refused.
fn after_a_failed_append(
    meanwhile: impl FnOnce(&Path) + Send + 'static,
) -> (Root, Thread, Editor, Document) {
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let mut editor = Editor::default();
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    let before = editor.0.clone();
    {
        let mut script = script.lock().unwrap();
        script.append_fails_after = Some(usize::MAX);
        script.cuts_fail = STUCK;
        script.meanwhile = Some(Box::new(meanwhile));
    }
    let refused = thread.change(editor.append(&[gain(-1.0)])).unwrap_err();
    assert!(refused.instead.is_none());
    let failed = std::mem::replace(&mut editor.0, before);
    (root, thread, editor, failed)
}

#[test]
fn a_group_that_was_refused_is_cut_off_also_if_no_job_comes_any_more() {
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let mut editor = Editor::default();
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    let good = root.read();
    script.lock().unwrap().append_fails_after = Some(usize::MAX);
    script.lock().unwrap().cuts_fail = STUCK;
    thread.refused(&mut editor, &[gain(-1.0)], &[DISK_FULL as u32]);
    assert!(root.read().len() > good.len());
    script.lock().unwrap().cuts_fail = 1;
    until(|| root.read() == good);
    assert_eq!(script.lock().unwrap().cuts_fail, 0);
    // The file was never given back for that.
    assert_eq!(script.lock().unwrap().claims, 1);
    // Core ends without a word, as it does when a user closes UtaiEditor today.
    thread.end();
    assert_eq!(root.document(), editor.0);
}

#[test]
fn a_group_that_was_refused_is_cut_off_before_core_ends() {
    // All of it is in the file, or a part, which the next core cuts off.
    for (written, stays) in [(usize::MAX, 0), (20, 20)] {
        let root = Root::new();
        let (disk, script) = Disk::new(&root);
        let mut editor = Editor::default();
        let thread = root.start_with(RUN, disk);
        thread.open().unwrap();
        thread.recorded(&mut editor, &[set_format(), add_track()]);
        let good = root.read();
        script.lock().unwrap().append_fails_after = Some(written);
        script.lock().unwrap().cuts_fail = STUCK;
        thread.refused(&mut editor, &[gain(-1.0)], &[DISK_FULL as u32]);
        assert!(root.read().len() > good.len());
        {
            // If core gives the file back for a moment, another core does not find the group in it any more.
            let there = good.len() + stays;
            let mut script = script.lock().unwrap();
            script.cuts_fail = 0;
            script.meanwhile = Some(Box::new(move |path| {
                assert_eq!(fs::read(path).unwrap().len(), there);
            }));
        }
        assert_eq!(thread.last(), Ok(()));
        thread.end();
        assert_eq!(root.read().len(), good.len() + stays);
        assert!(root.read().starts_with(&good));
        assert_eq!(root.document(), editor.0);
    }

    // It cannot be cut off now either, and core says so.
    let (root, thread, _, failed) = after_a_failed_append(|_| {});
    root.read_only("document.utai-journal", true);
    let Err(Fault::CannotWrite { path, os_error: 5 }) = thread.last() else {
        panic!("it was cut off");
    };
    assert_eq!(path, root.journal());
    thread.end();
    assert_eq!(root.document(), failed);
    root.read_only("document.utai-journal", false);

    // Another core has gone on behind it, so it stays, as the rest of the file does.
    let (root, thread, _, failed) = after_a_failed_append(another_core_goes_on);
    let mut theirs = Editor(failed);
    theirs.group(&[gain(-7.0)]);
    assert_eq!(thread.last(), Ok(()));
    thread.end();
    assert_eq!(root.document(), theirs.0);

    // Without such a group the end does nothing.
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let mut editor = Editor::default();
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    assert_eq!(thread.last(), Ok(()));
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    let good = root.read();
    assert_eq!(thread.last(), Ok(()));
    assert_eq!(script.lock().unwrap().claims, 1);
    thread.end();
    assert_eq!(root.read(), good);
}

#[test]
fn a_file_that_has_something_else_wins_over_what_core_remembers() {
    // The other core took the group that was refused here for a good one and went on behind it.
    let (root, thread, mut editor, failed) = after_a_failed_append(another_core_goes_on);
    let ours = editor.0.clone();
    let mut theirs = Editor(failed);
    theirs.group(&[gain(-7.0)]);
    let answer = thread.ask(editor.append(&[gain(-9.0)]));
    let Outcome::Recorded(Err(refused)) = answer.outcome else {
        panic!("{answer:?}");
    };
    assert!(matches!(
        refused.fault,
        Fault::CannotWrite { os_error: 112, .. }
    ));
    assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
    // What core had is kept, and the user is told.
    let detail = "The journal has another document, at revision 4.";
    let told = root.aside(DocSetAsideReason::Replaced, true, detail);
    assert_eq!(answer.set_aside, told);
    assert_eq!(root.kept_document(1), ours);
    let line = json!({"path":root.journal(),"keptAs":root.kept(),"revision":2,"detail":detail});
    assert_eq!(root.logged("journal.replaced"), [line]);
    thread.recorded(&mut theirs, &[gain(-8.0)]);
    thread.end();
    // The next core of this run tells it too.
    let thread = root.start(RUN);
    let (document, again) = thread.opened(OPEN);
    assert_eq!((*document.unwrap()).clone(), theirs.0);
    assert_eq!(again, told);
    thread.end();
    assert_eq!(root.document(), theirs.0);

    // It began another document.
    let other = Root::new();
    let theirs = with_records(&other);
    let bytes = other.read();
    let (root, thread, mut editor, _) =
        after_a_failed_append(move |path| fs::write(path, bytes).unwrap());
    let ours = editor.0.clone();
    let refused = thread.change(editor.append(&[gain(-9.0)])).unwrap_err();
    assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
    thread.end();
    assert_eq!(root.header()["document"], other.header()["document"]);
    assert_eq!(root.document(), theirs.0);
    assert_eq!(root.kept_document(1), ours);

    // It has the same document at the same revision, but with another content.
    let mut theirs = Editor::default();
    let track = json!({"name":"Theirs","kind":"audio"});
    let group = theirs.group(&[set_format(), command("track.add", Some(TRACK), track)]);
    let (root, thread, mut editor, _) = after_a_failed_append(move |path| {
        let bytes = fs::read(path).unwrap();
        let line = group.line(Some(2));
        fs::write(path, [&bytes[..header_end(&bytes)], &line].concat()).unwrap();
    });
    let refused = thread.change(editor.append(&[gain(-9.0)])).unwrap_err();
    assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
    thread.end();
    assert_eq!(root.document(), theirs.0);

    // It has another document with a damaged end. What stood there is lost.
    let mut theirs = Editor::default();
    theirs.group(&[set_format(), add_track(), gain(-7.0)]);
    let id = "00000000-0000-4000-8000-0000000000d2";
    let mut damaged = journal_of(id, &theirs.0);
    let mut line = Editor(theirs.0.clone()).group(&[gain(-8.0)]).line(Some(4));
    line[20] ^= 1;
    damaged.extend(line);
    let bytes = damaged.clone();
    let holds = Arc::<Mutex<Option<File>>>::default();
    let held = holds.clone();
    let (root, thread, mut editor, _) = after_a_failed_append(move |path| {
        fs::write(path, bytes).unwrap();
        *held.lock().unwrap() = Some(reader(path));
    });
    let ours = editor.0.clone();
    // As long as that file cannot be set aside, nothing takes the place of the document of core. That is on the disk by
    // now, because core can end at any time, and it is written once.
    for _ in 0..2 {
        thread.refused(&mut editor, &[gain(-8.5)], &[5, 32]);
        assert_eq!(root.names().len(), 2);
        assert_eq!(root.kept_document(1), ours);
    }
    drop(holds.lock().unwrap().take());
    let answer = thread.ask(editor.append(&[gain(-9.0)]));
    let Outcome::Recorded(Err(refused)) = answer.outcome else {
        panic!("{answer:?}");
    };
    assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
    let set_aside = answer.set_aside.unwrap();
    assert_eq!(set_aside.reason, DocSetAsideReason::Replaced);
    assert_eq!(
        set_aside.kept_as,
        Some(root.kept().to_string_lossy().into())
    );
    let detail = format!(
        "The journal has another document, at revision 3. A part of it was damaged, and that file is kept as {}. \
        Line 3 of the journal: the checksum is wrong.",
        root.kept_as(2).display()
    );
    assert_eq!(set_aside.detail, detail);
    assert_eq!(fs::read(root.kept_as(2)).unwrap(), damaged);
    thread.end();
    assert_eq!(root.names().len(), 3);
    assert_eq!(root.document(), theirs.0);

    // A test project does not take its place either.
    let (root, thread, _, failed) = after_a_failed_append(another_core_goes_on);
    let mut theirs = Editor(failed);
    theirs.group(&[gain(-7.0)]);
    let begin = Job::Begin(Arc::new(Document::default()));
    let refused = thread.change(begin).unwrap_err();
    assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
    thread.end();
    assert_eq!(root.document(), theirs.0);
    assert_eq!(root.kept_document(1).revision(), 2);
}

#[test]
fn as_long_as_core_cannot_keep_its_document_no_other_one_takes_the_place() {
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let mut editor = Editor::default();
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    {
        let mut script = script.lock().unwrap();
        script.append_fails_after = Some(usize::MAX);
        script.cuts_fail = STUCK;
        script.meanwhile = Some(Box::new(another_core_goes_on));
        script.keeps_fail = 2;
        // Nor can the file with the other one be flushed when it takes the place.
        script.flushes_fail = 1;
    }
    let ours = editor.0.clone();
    let full = [DISK_FULL as u32];
    for _ in 0..3 {
        // The first one fails at the append. The answers of the others have the document of core too.
        thread.refused(&mut editor, &[gain(-1.0)], &full);
        assert_eq!(root.names(), ["document.utai-journal"]);
    }
    let there = root.read();
    let answer = thread.ask(editor.append(&[gain(-9.0)]));
    let Outcome::Recorded(Err(refused)) = answer.outcome else {
        panic!("{answer:?}");
    };
    let theirs = read_journal(std::io::Cursor::new(there)).unwrap();
    assert_eq!(refused.instead.as_deref(), Some(&theirs.document));
    let set_aside = answer.set_aside;
    assert_eq!(
        set_aside.as_ref().unwrap().reason,
        DocSetAsideReason::Replaced
    );
    let mut theirs = Editor(theirs.document);
    let answer = thread.ask(theirs.append(&[gain(-8.0)]));
    assert!(matches!(answer.outcome, Outcome::Recorded(Ok(()))));
    assert_eq!(answer.set_aside, set_aside);
    thread.end();
    let names = ["document.utai-journal", "document.utai-journal.kept-1"];
    assert_eq!(root.names(), names);
    assert_eq!(root.kept_document(1), ours);
    // The file has what the user was told, and the next core of the run tells it again.
    let thread = root.start(RUN);
    let (document, again) = thread.opened(OPEN);
    assert_eq!((*document.unwrap()).clone(), theirs.0);
    assert_eq!(again, set_aside);
    thread.end();
}

/// A later version writes a journal.
fn newer(path: &Path) {
    let header = r#"{"utaiJournal":2,"document":"d","revision":0,"base":0}"#;
    let line = format!("{:08x} {header}\n", crc32fast::hash(header.as_bytes()));
    fs::write(path, line).unwrap();
}
/// Takes the records away.
fn shorter(path: &Path) {
    let bytes = fs::read(path).unwrap();
    fs::write(path, &bytes[..header_end(&bytes)]).unwrap();
}
/// A reader that keeps a file from being replaced until it is taken out.
type Holds = Arc<Mutex<Option<File>>>;

#[test]
fn what_only_core_has_is_on_the_disk_while_the_journal_cannot_have_it() {
    // A newer version wrote the journal.
    let (root, thread, mut editor, _) = after_a_failed_append(newer);
    let ours = editor.0.clone();
    for _ in 0..2 {
        let refused = thread.change(editor.append(&[gain(-9.0)])).unwrap_err();
        assert!(matches!(refused.fault, Fault::Newer { format: 2, .. }));
        editor.0 = ours.clone();
        assert_eq!(root.kept_document(1), ours);
        assert_eq!(root.names().len(), 2);
    }
    thread.end();

    // The journal has less, and a program keeps it from being replaced.
    let holds = Holds::default();
    let held = holds.clone();
    let (root, thread, mut editor, _) = after_a_failed_append(move |path| {
        shorter(path);
        *held.lock().unwrap() = Some(reader(path));
    });
    // The kept file is there, but another program keeps core from opening it. It counts all the same.
    let other = root.deleter_of(&root.kept());
    let ours = editor.0.clone();
    for _ in 0..2 {
        thread.refused(&mut editor, &[gain(-9.0)], &[5, 32]);
        assert_eq!(root.kept_document(1), ours);
        assert_eq!(root.names().len(), 2);
    }
    drop(other);
    drop(holds.lock().unwrap().take());
    thread.recorded(&mut editor, &[gain(-9.0)]);
    thread.end();
    assert_eq!(root.document(), editor.0);
}

#[test]
fn what_only_core_has_is_on_the_disk_before_it_ends() {
    // Who has the document of core then, the journal or a file beside it, and what the next run tells the user.
    let altered = "The journal ends at revision 0, not at 2. Core still had the whole document.";
    let replaced = "The journal has another document, at revision 4.";
    let cases: [(Meanwhile, bool, _); 4] = [
        (Box::new(|path| fs::remove_file(path).unwrap()), true, None),
        (
            Box::new(shorter),
            true,
            Some((DocSetAsideReason::Altered, altered)),
        ),
        (
            Box::new(another_core_goes_on),
            false,
            Some((DocSetAsideReason::Replaced, replaced)),
        ),
        (Box::new(newer), false, None),
    ];
    for (n, (meanwhile, journal, news)) in cases.into_iter().enumerate() {
        let (root, thread, editor, _) = after_a_failed_append(meanwhile);
        assert_eq!(thread.last(), Ok(()));
        thread.end();
        assert_eq!(root.names().len(), if n == 0 { 1 } else { 2 });
        if !journal {
            assert_eq!(root.kept_document(1), editor.0);
        }
        let told = news.and_then(|(reason, detail)| root.aside(reason, true, detail));
        // Each core of the next run tells it, and those of a later run do not.
        for (run, told) in [(OTHER_RUN, told.clone()), (OTHER_RUN, told), (RUN, None)] {
            let thread = root.start(run);
            let (document, now) = thread.opened(OPEN);
            assert_eq!(now, told);
            if journal {
                assert_eq!(*document.unwrap(), editor.0);
            }
            thread.end();
        }
    }

    // The journal cannot be replaced.
    let holds = Holds::default();
    let held = holds.clone();
    let (root, thread, editor, _) = after_a_failed_append(move |path| {
        shorter(path);
        *held.lock().unwrap() = Some(reader(path));
    });
    let ended = thread.last();
    assert!(
        matches!(
            ended,
            Err(Fault::CannotWrite {
                os_error: 5 | 32,
                ..
            })
        ),
        "{ended:?}"
    );
    thread.end();
    assert_eq!(root.kept_document(1), editor.0);
    drop(holds);

    // Core has no change that the file could lack, so the file stays as it is.
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    {
        let mut script = script.lock().unwrap();
        script.append_fails_after = Some(0);
        script.cuts_fail = STUCK;
        script.meanwhile = Some(Box::new(|path| fs::write(path, "of the user").unwrap()));
    }
    thread.refused(&mut Editor::default(), &[set_format()], &[DISK_FULL as u32]);
    assert_eq!(thread.last(), Ok(()));
    thread.end();
    assert_eq!(root.names(), ["document.utai-journal"]);
    assert_eq!(root.read(), b"of the user");

    // Damage behind what core has is for the next core, which tells the user of it.
    let (root, thread, _, _) = after_a_failed_append(|path| {
        let mut bytes = fs::read(path).unwrap();
        let place = bytes.len() - 5;
        bytes[place] ^= 1;
        fs::write(path, bytes).unwrap();
    });
    assert_eq!(thread.last(), Ok(()));
    thread.end();
    assert_eq!(root.names(), ["document.utai-journal"]);
    let thread = root.start(OTHER_RUN);
    let told = thread.opened(OPEN).1.unwrap();
    assert_eq!(told.reason, DocSetAsideReason::Damaged);
    thread.end();
}

#[test]
fn a_journal_that_was_put_where_there_was_none_wins_too() {
    let other = Root::new();
    let theirs = with_records(&other);
    for begin in [false, true] {
        let root = Root::new();
        let thread = root.start(RUN);
        thread.open().unwrap();
        fs::write(root.journal(), other.read()).unwrap();
        let mut editor = Editor::default();
        let job = editor.append(&[set_format()]);
        let begin = begin.then(|| Job::Begin(Arc::new(editor.0.clone())));
        let refused = thread.change(begin.unwrap_or(job)).unwrap_err();
        let Fault::CannotWrite { os_error: 80, .. } = refused.fault else {
            panic!("{refused:?}");
        };
        assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
        let mut theirs = Editor(theirs.0.clone());
        thread.recorded(&mut theirs, &[gain(-8.0)]);
        thread.end();
        assert_eq!(root.document(), theirs.0);
        assert_eq!(root.names(), ["document.utai-journal"]);
    }

    // It comes after core has looked for one, and before core makes its own. Nothing replaces it unseen.
    for recorded in [false, true] {
        let root = Root::new();
        let (disk, script) = Disk::new(&root);
        let thread = root.start_with(RUN, disk);
        thread.open().unwrap();
        let mut editor = Editor::default();
        if recorded {
            thread.recorded(&mut editor, &[set_format()]);
            let mut script = script.lock().unwrap();
            script.append_fails_after = Some(0);
            script.cuts_fail = STUCK;
            script.meanwhile = Some(Box::new(|path| fs::remove_file(path).unwrap()));
            drop(script);
            thread.refused(&mut editor, &[add_track()], &[DISK_FULL as u32]);
        }
        let ours = editor.0.clone();
        let (journal, bytes) = (root.journal(), other.read());
        let comes = Box::new(move || fs::write(journal, bytes).unwrap());
        script.lock().unwrap().before_starts.push_back(comes);
        thread.refused(&mut editor, &[set_format()], &[80]);
        assert_eq!(root.read(), other.read());
        let answer = thread.ask(editor.append(&[set_format()]));
        let Outcome::Recorded(Err(refused)) = answer.outcome else {
            panic!("{answer:?}");
        };
        assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
        assert_eq!(answer.set_aside.is_some(), recorded);
        thread.end();
        assert_eq!(root.document(), theirs.0);
        if recorded {
            assert_eq!(root.kept_document(1), ours);
        }
        assert_eq!(root.names().len(), if recorded { 2 } else { 1 });
    }
}

#[test]
fn a_file_that_has_less_is_kept_and_core_goes_on_with_what_it_has() {
    // The file has the header, the record of the first change and the refused group.
    type Harm = fn(&mut Vec<u8>);
    let harms: [(Harm, &str); 5] = [
        (
            |bytes| bytes[20] ^= 1,
            "The beginning of the journal: the checksum is wrong.",
        ),
        (
            |bytes| {
                let record = header_end(bytes);
                bytes[record + 30] ^= 1;
            },
            "Line 2 of the journal: the checksum is wrong.",
        ),
        (
            |bytes| bytes.truncate(header_end(bytes)),
            "The journal ends at revision 0, not at 2.",
        ),
        (
            |bytes| bytes.truncate(header_end(bytes) + 30),
            "The journal ends at revision 0, not at 2.",
        ),
        (
            // Behind all that core has.
            |bytes| {
                let place = bytes.len() - 5;
                bytes[place] ^= 1;
            },
            "Line 3 of the journal: the checksum is wrong.",
        ),
    ];
    for (n, (harm, why)) in harms.into_iter().enumerate() {
        let (root, thread, mut editor, _) = after_a_failed_append(move |path| {
            let mut bytes = fs::read(path).unwrap();
            harm(&mut bytes);
            fs::write(path, bytes).unwrap();
        });
        let id = root.header()["document"].clone();
        let mut harmed = root.read();
        let mut lines = harmed.split_inclusive(|byte| *byte == b'\n');
        let refused_group = lines.next_back().unwrap().len();
        harm(&mut harmed);
        if n == 1 {
            // This one can be read far enough to find the refused group, which goes first.
            harmed.truncate(harmed.len() - refused_group);
        }
        if [0, 4].contains(&n) {
            // As long as the file cannot be set aside, the changes are refused and the document stays. Nothing is lost.
            let reader = root.reader();
            let mut other = Editor(editor.0.clone());
            let answer = thread.ask(other.append(&[gain(-8.0)]));
            let held = matches!(
                answer.outcome,
                Outcome::Recorded(Err(Refused {
                    fault: Fault::CannotWrite {
                        os_error: 5 | 32,
                        ..
                    },
                    instead: None,
                }))
            );
            assert!(held && answer.set_aside.is_none(), "{answer:?}");
            assert_eq!(root.read(), harmed);
            drop(reader);
        }
        // Without the beginning no file had the document of core, so that was kept first.
        let kept = if n == 0 { 2 } else { 1 };
        if kept == 2 {
            assert_eq!(root.kept_document(1), editor.0);
        }
        let answer = thread.ask(editor.append(&[gain(-9.0)]));
        assert!(
            matches!(answer.outcome, Outcome::Recorded(Ok(()))),
            "{answer:?}"
        );
        let detail = format!("{why} Core still had the whole document.");
        let told = DocSetAside {
            kept_as: Some(root.kept_as(kept).to_string_lossy().into()),
            ..root
                .aside(DocSetAsideReason::Altered, true, &detail)
                .unwrap()
        };
        assert_eq!(answer.set_aside, Some(told));
        assert_eq!(fs::read(root.kept_as(kept)).unwrap(), harmed);
        thread.recorded(&mut editor, &[gain(-10.0)]);
        thread.end();
        assert_eq!(root.header()["document"], id);
        assert_eq!(root.document(), editor.0);
    }
}

#[test]
fn a_change_of_the_file_during_a_start_anew_that_failed_is_told_with_the_next_change() {
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let mut editor = Editor::default();
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    let reader = root.reader();
    script.lock().unwrap().meanwhile = Some(Box::new(another_core_goes_on));
    while (root.read().len() as u64) < GROWTH {
        grow(&thread, &mut editor);
    }
    let mut theirs = Editor(editor.0.clone());
    theirs.group(&[gain(-7.0)]);
    let refused = thread.change(editor.append(&[gain(-9.0)])).unwrap_err();
    assert_eq!(refused.instead.as_deref(), Some(&theirs.0));
    drop(reader);
    thread.recorded(&mut theirs, &[gain(-8.0)]);
    thread.end();
    assert_eq!(root.document(), theirs.0);
}

#[test]
fn a_file_that_goes_away_during_a_start_anew_that_failed_is_made_again_at_once() {
    let root = Root::new();
    let (disk, script) = Disk::new(&root);
    let mut editor = Editor::default();
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    let reader = root.reader();
    script.lock().unwrap().meanwhile = Some(Box::new(move |path| {
        drop(reader);
        fs::remove_file(path).unwrap();
    }));
    while (root.read().len() as u64) < GROWTH {
        grow(&thread, &mut editor);
    }
    until(|| !root.logged("journal.notStartedAnew").is_empty());
    // Core ends, and nobody has asked it for anything more.
    thread.end();
    assert_eq!(root.document(), editor.0);
    assert_eq!(root.names(), ["document.utai-journal"]);
}

#[test]
fn what_the_user_has_to_know_gets_into_the_journal_also_after_a_start_anew_that_failed() {
    let holds = Holds::default();
    let held = holds.clone();
    let (root, thread, mut editor, failed) = after_a_failed_append(move |path| {
        another_core_goes_on(path);
        *held.lock().unwrap() = Some(reader(path));
    });
    let mut theirs = Editor(failed);
    theirs.group(&[gain(-7.0)]);
    let answer = thread.ask(editor.append(&[gain(-9.0)]));
    let told = answer.set_aside;
    assert_eq!(told.as_ref().unwrap().reason, DocSetAsideReason::Replaced);
    thread.recorded(&mut theirs, &[gain(-8.0)]);
    assert_eq!(root.header()["setAside"], Value::Null);
    drop(holds.lock().unwrap().take());
    thread.recorded(&mut theirs, &[gain(-8.5)]);
    thread.end();
    let thread = root.start(RUN);
    let (document, again) = thread.opened(OPEN);
    assert_eq!(*document.unwrap(), theirs.0);
    assert_eq!(again, told);
    thread.end();
}

#[test]
fn a_file_that_is_gone_is_made_again_and_the_change_is_recorded() {
    let (root, thread, mut editor, _) =
        after_a_failed_append(|path| fs::remove_file(path).unwrap());
    let id = root.header()["document"].clone();
    thread.recorded(&mut editor, &[gain(-9.0)]);
    thread.end();
    assert_eq!(root.header()["document"], id);
    assert_eq!(root.document(), editor.0);
}

#[test]
fn a_journal_that_cannot_be_read_gives_no_document_and_is_not_touched() {
    let root = Root::new();
    let editor = with_records(&root);
    let good = root.read();
    let thread = root.start(RUN);

    // Held by another program.
    let other = root.writer();
    // Core tries again and again, and the log tells it once.
    for _ in 0..2 {
        assert_eq!(os_error(thread.open().unwrap_err()), 32);
    }
    drop(other);
    let other = root.reader();
    other.lock().unwrap();
    assert_eq!(os_error(thread.open().unwrap_err()), 33);
    drop(other);
    let held = root.logged("storage.held");
    let held: Vec<_> = held.iter().map(|wait| &wait["os_error"]).collect();
    assert_eq!(held, [32, 33]);
    assert_eq!(root.read(), good);
    // Then it is there.
    assert_eq!(*thread.open().unwrap(), editor.0);
    thread.end();

    let mut damaged = good.clone();
    damaged[20] ^= 1;
    let newer = root.header().to_string();
    let newer = newer.replace(r#""utaiJournal":1"#, r#""utaiJournal":2"#);
    let newer = format!("{:08x} {newer}\n", crc32fast::hash(newer.as_bytes()));
    for (bytes, format) in [
        (damaged, None),
        (good[..20].to_vec(), None),
        (vec![], None),
        (newer.into_bytes(), Some(2)),
    ] {
        fs::write(root.journal(), &bytes).unwrap();
        let thread = root.start(RUN);
        let found = match thread.open().unwrap_err() {
            Fault::Corrupt { path, .. } => (path, None),
            Fault::Newer { path, format } => (path, Some(format)),
            other => panic!("{other:?}"),
        };
        assert_eq!(found, (root.journal(), format));
        assert_eq!(root.read(), bytes);
        assert_eq!(root.names(), ["document.utai-journal"]);
        // The user can put a good copy in its place, and the lock still keeps other cores away.
        fs::write(root.journal(), &good).unwrap();
        let lock = root.0.join(r"recovery\lock");
        let other = OpenOptions::new().write(true).open(lock);
        assert_eq!(other.unwrap_err().raw_os_error(), Some(32));
        assert_eq!(*thread.open().unwrap(), editor.0);
        thread.end();
    }

    // The data root is not there, and nothing makes it.
    let gone = root.0.join("gone");
    let thread = root.start_with(RUN, Files::new(gone.clone()));
    assert_eq!(os_error(thread.open().unwrap_err()), 3);
    thread.end();
    assert!(!gone.exists());
}

#[test]
fn a_journal_that_goes_away_before_it_could_be_read_gives_no_empty_document_by_itself() {
    let root = Root::new();
    let editor = with_records(&root);
    let good = root.read();
    // As security software does that looks at a file and then takes it away.
    let goes_away = |thread: &Thread| {
        let other = root.writer();
        assert_eq!(os_error(thread.open().unwrap_err()), 32);
        fs::remove_file(root.journal()).unwrap();
        drop(other);
        for _ in 0..2 {
            let Err(Fault::CannotRead { path, os_error: 2 }) = thread.open() else {
                panic!("a document");
            };
            assert_eq!(path, root.journal());
        }
    };
    let thread = root.start(RUN);
    goes_away(&thread);
    // It comes back.
    fs::write(root.journal(), &good).unwrap();
    assert_eq!(*thread.open().unwrap(), editor.0);
    thread.end();
    let thread = root.start(RUN);
    goes_away(&thread);
    // The user does not want to wait for it.
    let (document, set_aside) = thread.opened(Job::New);
    assert_eq!((*document.unwrap()).clone(), Document::default());
    assert_eq!(set_aside, None);
    thread.end();

    // A lock that is held says nothing about a journal.
    let root = Root::new();
    let first = root.start(RUN);
    first.open().unwrap();
    let second = root.start(RUN);
    assert_eq!(os_error(second.open().unwrap_err()), 32);
    first.end();
    assert_eq!(*second.open().unwrap(), Document::default());
    second.end();
}

#[test]
fn an_unfinished_append_is_cut_off_and_core_goes_on_in_the_same_file() {
    let root = Root::new();
    let mut editor = with_records(&root);
    let good = root.read();
    let torn = [&good[..], b"0123abcd {\"revision\":4,\"comm"].concat();
    fs::write(root.journal(), &torn).unwrap();
    let thread = root.start(RUN);
    assert_eq!(thread.opened(OPEN), (Ok(Arc::new(editor.0.clone())), None));
    assert_eq!(root.read(), good);
    let line = json!({"path":root.journal(),"bytes":torn.len() - good.len(),"revision":3});
    assert_eq!(root.logged("journal.tailCut"), [line]);
    thread.recorded(&mut editor, &[gain(-2.0)]);
    thread.end();
    assert_eq!(root.document(), editor.0);

    // It cannot be cut off yet: the document is there, but a change is not.
    let good = root.read();
    fs::write(root.journal(), [&good[..], b"torn"].concat()).unwrap();
    let (disk, script) = Disk::new(&root);
    script.lock().unwrap().cuts_fail = 2;
    let thread = root.start_with(RUN, disk);
    assert_eq!(*thread.open().unwrap(), editor.0);
    thread.refused(&mut editor, &[gain(-3.0)], &[MAPPED as u32]);
    thread.recorded(&mut editor, &[gain(-4.0)]);
    thread.end();
    assert_eq!(root.document(), editor.0);
}

#[test]
fn what_a_core_wrote_before_it_ended_is_flushed_by_the_next_one() {
    let root = Root::new();
    let mut editor = with_records(&root);
    let (disk, script) = Disk::new(&root);
    script.lock().unwrap().flushes_fail = 2;
    let thread = root.start_with(RUN, disk);
    assert_eq!(*thread.open().unwrap(), editor.0);
    assert_eq!(script.lock().unwrap().flushes_fail, 1);
    // Until that works, nothing is written behind it.
    thread.refused(&mut editor, &[gain(-3.0)], &[DISK_FULL as u32]);
    thread.recorded(&mut editor, &[gain(-4.0)]);
    thread.end();
    assert_eq!(root.document(), editor.0);
}

/// The journal of `with_records` with a fault in its last record, and the document before that one.
pub(crate) fn with_damage(root: &Root) -> (Vec<u8>, Editor) {
    with_records(root);
    let mut bytes = root.read();
    let place = bytes.len() - 5;
    bytes[place] ^= 1;
    fs::write(root.journal(), &bytes).unwrap();
    let mut before = Editor::default();
    before.group(&[set_format(), add_track()]);
    (bytes, before)
}

#[test]
fn a_damaged_file_is_kept_and_every_core_of_the_run_tells_it() {
    let root = Root::new();
    let (damaged, mut editor) = with_damage(&root);
    let id = root.header()["document"].clone();
    let thread = root.start(RUN);
    let (document, set_aside) = thread.opened(OPEN);
    assert_eq!(*document.unwrap(), editor.0);
    let detail = "Line 3 of the journal: the checksum is wrong.";
    assert_eq!(
        set_aside,
        root.aside(DocSetAsideReason::Damaged, true, detail)
    );
    assert_eq!(fs::read(root.kept()).unwrap(), damaged);
    let line = json!({"path":root.journal(),"revision":2,"detail":detail,"keptAs":root.kept()});
    assert_eq!(root.logged("journal.damaged"), [line]);
    let answer = thread.ask(editor.append(&[gain(-3.0)]));
    assert_eq!(answer.set_aside, set_aside);
    thread.end();

    let thread = root.start(RUN);
    let (document, again) = thread.opened(OPEN);
    assert_eq!(*document.unwrap(), editor.0);
    assert_eq!(again, set_aside);
    thread.end();
    assert_eq!(root.header()["document"], id);

    // Another run does not tell it, and forgets it with the next start anew.
    let thread = root.start(OTHER_RUN);
    assert_eq!(thread.opened(OPEN).1, None);
    assert_ne!(root.header()["setAside"], Value::Null);
    for _ in 0..5 {
        grow(&thread, &mut editor);
    }
    thread.end();
    assert_eq!(root.header()["setAside"], Value::Null);
    assert_eq!(root.document(), editor.0);
    assert_eq!(fs::read(root.kept()).unwrap(), damaged);
}

#[test]
fn damage_that_cannot_be_set_aside_yet_refuses_the_changes_until_it_can() {
    // The opening and then each change try once to set it aside. The other program lets go right before one of these
    // tries, so that nothing else may take the place of the file in between.
    for refused in [1, 0] {
        let root = Root::new();
        let (damaged, mut editor) = with_damage(&root);
        let reader = root.reader();
        let (disk, script) = Disk::new(&root);
        {
            let tries = &mut script.lock().unwrap().before_starts;
            tries.extend((0..=refused).map(|_| Box::new(|| {}) as _));
            tries.push_back(Box::new(move || drop(reader)));
        }
        let thread = root.start_with(RUN, disk);
        let (document, set_aside) = thread.opened(OPEN);
        assert_eq!(*document.unwrap(), editor.0);
        let detail = "Line 3 of the journal: the checksum is wrong.";
        let told = |kept| root.aside(DocSetAsideReason::Damaged, kept, detail);
        assert_eq!(set_aside, told(false));
        for _ in 0..refused {
            thread.refused(&mut editor, &[gain(-3.0)], &[5, 32]);
        }
        assert_eq!(root.read(), damaged);
        assert_eq!(root.names(), ["document.utai-journal"]);
        // What the document lacked at the opening is lost, also if core sets the file aside only now.
        let answer = thread.ask(editor.append(&[gain(-4.0)]));
        assert!(matches!(answer.outcome, Outcome::Recorded(Ok(()))));
        assert_eq!(answer.set_aside, told(true));
        thread.end();
        assert_eq!(fs::read(root.kept()).unwrap(), damaged);
        assert_eq!(root.document(), editor.0);
    }
}

#[test]
fn a_damaged_file_that_cannot_be_set_aside_is_free_for_the_user_to_move_away() {
    // Windows does not replace a read-only file, and on a full disk there is no new one.
    for read_only in [true, false] {
        let root = Root::new();
        let (damaged, mut editor) = with_damage(&root);
        root.read_only("document.utai-journal", read_only);
        let full = (!read_only).then(|| root.no_new_journal());
        let thread = root.start(RUN);
        let (document, set_aside) = thread.opened(OPEN);
        assert_eq!(*document.unwrap(), editor.0);
        let detail = "Line 3 of the journal: the checksum is wrong.";
        let told = root.aside(DocSetAsideReason::Damaged, false, detail);
        assert_eq!(set_aside, told);
        thread.refused(&mut editor, &[gain(-3.0)], &[5, 32]);
        assert!(!root.kept().exists());

        let away = root.0.join("away");
        fs::rename(root.journal(), &away).unwrap();
        drop(full);
        let answer = thread.ask(editor.append(&[gain(-4.0)]));
        assert!(matches!(answer.outcome, Outcome::Recorded(Ok(()))));
        assert_eq!(answer.set_aside, None);
        thread.end();
        assert_eq!(fs::read(&away).unwrap(), damaged);
        assert_eq!(root.document(), editor.0);
    }
}

#[test]
fn a_file_with_which_nothing_is_lost_does_not_hide_one_with_which_something_may_be() {
    for new in [false, true] {
        let root = Root::new();
        let (_, mut editor) = with_damage(&root);
        let (disk, script) = Disk::new(&root);
        let thread = root.start_with(RUN, disk);
        let job = if new { Job::New } else { OPEN };
        let (_, told) = thread.opened(job);
        let first = told.as_ref().unwrap();
        let kept = root.kept().to_string_lossy().into_owned();
        assert_eq!(first.kept_as.as_ref(), Some(&kept));
        if new {
            assert_eq!(first.reason, DocSetAsideReason::New);
            editor = Editor::default();
            thread.recorded(&mut editor, &[set_format(), add_track()]);
        } else {
            assert_eq!(first.reason, DocSetAsideReason::Damaged);
            thread.recorded(&mut editor, &[gain(-3.0)]);
        }
        {
            let mut script = script.lock().unwrap();
            script.append_fails_after = Some(0);
            script.cuts_fail = 1;
            // Core has more than the file then.
            script.meanwhile = Some(Box::new(|path| {
                let bytes = fs::read(path).unwrap();
                fs::write(path, &bytes[..header_end(&bytes)]).unwrap();
            }));
        }
        thread.refused(&mut editor, &[gain(-4.0)], &[DISK_FULL as u32]);
        let answer = thread.ask(editor.append(&[gain(-5.0)]));
        assert!(matches!(answer.outcome, Outcome::Recorded(Ok(()))));
        assert_eq!(answer.set_aside, told);
        let second = kept.replace("kept-1", "kept-2");
        let logged = root.logged("journal.damaged");
        assert_eq!(logged.last().unwrap()["keptAs"], second);
        assert!(Path::new(&second).exists());
        thread.end();
        // Not the next core of the run either.
        let thread = root.start(RUN);
        let (document, again) = thread.opened(OPEN);
        assert_eq!((*document.unwrap()).clone(), editor.0);
        assert_eq!(again, told);

        // But damage that is there now goes before both.
        thread.ask(Job::Settled);
        thread.end();
        let mut bytes = root.read();
        let place = bytes.len() - 5;
        bytes[place] ^= 1;
        fs::write(root.journal(), &bytes).unwrap();
        let reader = root.reader();
        let thread = root.start(RUN);
        let now = thread.opened(OPEN).1.unwrap();
        assert_eq!(
            (now.reason, now.kept_as),
            (DocSetAsideReason::Damaged, None)
        );
        drop(reader);
        thread.end();
    }
}

#[test]
fn a_long_journal_in_doubt_is_not_started_anew_before_it_was_read_again() {
    let root = Root::new();
    let mut editor = Editor::default();
    let thread = root.start(RUN);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    let reader = root.reader();
    while (root.read().len() as u64) < GROWTH + 2 * GROUP_BYTES as u64 {
        grow(&thread, &mut editor);
    }
    let mut before = Editor(editor.0.clone());
    thread.recorded(&mut editor, &[gain(-1.0)]);
    thread.end();
    drop(reader);
    let long = root.read();

    // The flush fails at the opening, and again before the first change.
    let (disk, script) = Disk::new(&root);
    script.lock().unwrap().flushes_fail = 2;
    let thread = root.start_with(RUN, disk);
    thread.open().unwrap();
    thread.refused(&mut editor, &[gain(-2.0)], &[DISK_FULL as u32]);
    assert!(root.read() == long, "the journal was started anew");
    thread.recorded(&mut editor, &[gain(-3.0)]);
    thread.end();
    assert!(root.read().len() < GROUP_BYTES / 2);
    assert_eq!(root.document(), editor.0);

    // The only copy of a damaged part would be gone.
    let mut damaged = long;
    let place = damaged.len() - 5;
    damaged[place] ^= 1;
    fs::write(root.journal(), &damaged).unwrap();
    // There is room for a new file only after the opening.
    let full = root.no_new_journal();
    let (disk, script) = Disk::new(&root);
    {
        let starts = &mut script.lock().unwrap().before_starts;
        starts.push_back(Box::new(|| {}));
        starts.push_back(Box::new(move || drop(full)));
    }
    let thread = root.start_with(RUN, disk);
    let (document, set_aside) = thread.opened(OPEN);
    assert_eq!(*document.unwrap(), before.0);
    assert_eq!(set_aside.unwrap().kept_as, None);
    thread.recorded(&mut before, &[gain(-4.0)]);
    thread.end();
    assert!(fs::read(root.kept()).unwrap() == damaged);
    assert_eq!(root.document(), before.0);
}

#[test]
fn a_read_only_journal_can_be_read_and_refuses_the_changes_until_it_can_be_written() {
    let root = Root::new();
    let mut editor = with_records(&root);
    let journal = "document.utai-journal";
    root.read_only(journal, true);
    let thread = root.start(RUN);
    assert_eq!(*thread.open().unwrap(), editor.0);
    thread.refused(&mut editor, &[gain(-3.0)], &[5]);
    root.read_only(journal, false);
    thread.recorded(&mut editor, &[gain(-4.0)]);
    thread.end();
    assert_eq!(root.document(), editor.0);

    // Who does not get the lock does not read the journal, whatever the reason.
    root.read_only("lock", true);
    let thread = root.start(RUN);
    match thread.open() {
        Err(Fault::CannotRead { path, os_error }) => {
            assert!(path.ends_with("lock") && os_error == 5, "{path:?}");
        }
        other => panic!("{other:?}"),
    }
    root.read_only("lock", false);
    assert_eq!(*thread.open().unwrap(), editor.0);
    thread.end();
}

#[test]
fn a_new_journal_that_is_there_but_cannot_be_opened_yet_is_told_as_it_is() {
    // The damaged file was set aside.
    let root = Root::new();
    let (damaged, mut editor) = with_damage(&root);
    let other = root.deleter();
    let thread = root.start(RUN);
    let (document, set_aside) = thread.opened(OPEN);
    assert_eq!(*document.unwrap(), editor.0);
    let kept = set_aside.and_then(|told| told.kept_as).unwrap();
    assert_eq!(fs::read(&kept).unwrap(), damaged);
    assert_eq!(root.logged("journal.damaged")[0]["keptAs"], kept);
    drop(other);
    thread.recorded(&mut editor, &[gain(-4.0)]);

    // The journal was started anew because of its length.
    let other = root.deleter();
    for _ in 0..5 {
        grow(&thread, &mut editor);
    }
    until(|| !root.logged("journal.notStartedAnew").is_empty());
    assert_eq!(root.logged("journal.notStartedAnew")[0]["replaced"], true);
    drop(other);
    thread.recorded(&mut editor, &[gain(-5.0)]);
    assert!(root.read().len() < GROUP_BYTES / 2);

    // The document of the old file is gone, and core must not go on showing it.
    let other = root.deleter();
    let mut project = Editor::default();
    project.group(&[set_format()]);
    let begin = Job::Begin(Arc::new(project.0.clone()));
    let refused = thread.change(begin).unwrap_err();
    assert!(matches!(
        refused.fault,
        Fault::CannotWrite { os_error: 32, .. }
    ));
    assert_eq!(refused.instead.as_deref(), Some(&project.0));
    drop(other);
    thread.recorded(&mut project, &[add_track()]);

    // The new document is there.
    let other = root.deleter();
    let (document, set_aside) = thread.opened(Job::New);
    assert_eq!(*document.unwrap(), Document::default());
    let kept = set_aside.and_then(|told| told.kept_as).unwrap();
    let kept = read_journal(File::open(kept).unwrap()).unwrap();
    assert_eq!(kept.document, project.0);
    drop(other);
    let mut editor = Editor::default();
    thread.recorded(&mut editor, &[set_format()]);
    thread.end();
    assert_eq!(root.document(), editor.0);
}

#[test]
fn a_reader_that_keeps_the_journal_from_being_started_anew_costs_no_change() {
    let root = Root::new();
    let mut editor = Editor::default();
    let thread = root.start(RUN);
    thread.open().unwrap();
    thread.recorded(&mut editor, &[set_format(), add_track()]);
    let reader = root.reader();
    while (root.read().len() as u64) < GROWTH {
        grow(&thread, &mut editor);
    }
    // The old file is held again at once, not only with the next change.
    until(|| !root.logged("journal.notStartedAnew").is_empty());
    until(|| {
        let other = OpenOptions::new().append(true).open(root.journal());
        other.is_err_and(|error| error.raw_os_error() == Some(32))
    });
    // The next answers come after the start anew that failed. It is not tried again for each of them.
    thread.recorded(&mut editor, &[gain(-1.0)]);
    thread.recorded(&mut editor, &[gain(-2.0)]);
    let long = root.read().len() as u64;
    assert!(long > GROWTH);
    let failed = root.logged("journal.notStartedAnew");
    assert!(failed.len() == 1 && failed[0]["replaced"] == false);
    drop(reader);
    while root.read().len() as u64 >= GROWTH {
        assert!((root.read().len() as u64) < long + GROWTH + 1000);
        grow(&thread, &mut editor);
        thread.recorded(&mut editor, &[gain(-3.0)]);
    }
    thread.end();
    assert_eq!(root.logged("journal.notStartedAnew").len(), 1);
    assert_eq!(root.names(), ["document.utai-journal"]);
    assert_eq!(root.document(), editor.0);
}

#[test]
fn a_new_document_keeps_the_old_file_and_a_held_one_stays() {
    let root = Root::new();
    let thread = root.start(RUN);
    // Without a file there is nothing to keep.
    let (document, set_aside) = thread.opened(Job::New);
    assert_eq!((*document.unwrap()).clone(), Document::default());
    assert_eq!((set_aside, root.names().len()), (None, 0));
    thread.end();

    with_records(&root);
    let mut damaged = root.read();
    damaged[20] ^= 1;
    fs::write(root.journal(), &damaged).unwrap();
    let thread = root.start(RUN);
    assert!(matches!(thread.open(), Err(Fault::Corrupt { .. })));
    // Another program reads it, and then it can only be read.
    for read_only in [false, true] {
        let reader = (!read_only).then(|| root.reader());
        root.read_only("document.utai-journal", read_only);
        let (document, set_aside) = thread.opened(Job::New);
        match document.unwrap_err() {
            Fault::CannotWrite { path, os_error } => {
                assert!(path == root.journal() && matches!(os_error, 5 | 32))
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(set_aside, None);
        assert_eq!(root.read(), damaged);
        assert_eq!(root.names(), ["document.utai-journal"]);
        drop(reader);
    }
    root.read_only("document.utai-journal", false);
    assert!(matches!(thread.open(), Err(Fault::Corrupt { .. })));
    let (document, set_aside) = thread.opened(Job::New);
    assert_eq!(*document.unwrap(), Document::default());
    let detail = "The user began a new document.";
    assert_eq!(set_aside, root.aside(DocSetAsideReason::New, true, detail));
    assert_eq!(fs::read(root.kept()).unwrap(), damaged);
    let mut editor = Editor::default();
    thread.recorded(&mut editor, &[set_format()]);
    thread.end();
    assert_eq!(root.document(), editor.0);
}

fn not_replayed(root: &Root, starts: u32, before: bool) -> Fault {
    Fault::NotReplayed {
        path: root.journal(),
        starts,
        before,
    }
}

#[test]
fn two_openings_in_a_row_that_end_core_are_the_last_ones_that_the_user_did_not_ask_for() {
    let root = Root::new();
    let editor = with_records(&root);
    assert_eq!(root.marked(RUN), None, "nothing was read");
    let there = root.read();
    // Core has had the document for a while, or was asked to end. It can end now as it likes.
    for _ in 0..2 {
        for job in [Job::Settled, Job::End] {
            let thread = root.start(RUN);
            thread.open().unwrap();
            assert_eq!(root.marked(RUN), Some((1, LAST)));
            thread.ask(job);
            assert_eq!(root.marked(RUN), None);
            // That it is gone already is no failure.
            assert_eq!(thread.last(), Ok(()));
            thread.end();
        }
    }
    for starts in [1, 2] {
        let thread = root.start(RUN);
        thread.open().unwrap();
        assert_eq!(root.marked(RUN), Some((starts, LAST)));
        thread.end();
    }
    // This holds for every later core of the run too.
    for told in 1..=2 {
        let thread = root.start(RUN);
        assert_eq!(thread.open(), Err(not_replayed(&root, 2, true)));
        thread.end();
        let logged = vec![json!({"starts":2,"place":LAST}); told];
        assert_eq!(root.logged("journal.notReplayed"), logged);
    }
    assert_eq!(root.read(), there);
    assert_eq!(root.marked(RUN), Some((2, LAST)));

    // What the user asked for counts on.
    for starts in 3..=4 {
        let thread = root.start(RUN);
        let refused = not_replayed(&root, starts - 1, true);
        assert_eq!(thread.open(), Err(refused));
        let (document, set_aside) = thread.opened(Job::Open { again: true });
        assert_eq!((*document.unwrap()).clone(), editor.0);
        assert_eq!(set_aside, None);
        assert_eq!(root.marked(RUN), Some((starts, LAST)));
        thread.end();
    }
    // In another run nobody knows what ended core.
    root.set_mark(RUN, 2, 1);
    assert_eq!(root.document(), editor.0);
    assert_eq!(root.marked(OTHER_RUN), Some((1, LAST)));
    assert_eq!(root.logged("journal.markFailed"), [] as [Value; 0]);
}

#[test]
fn a_held_file_does_not_make_core_forget_that_the_user_asked_for_it() {
    let root = Root::new();
    let editor = with_records(&root);
    root.set_mark(RUN, 2, 1);
    let thread = root.start(RUN);
    thread.open().unwrap_err();
    let writer = root.writer();
    let (held, _) = thread.opened(Job::Open { again: true });
    assert_eq!(os_error(held.unwrap_err()), 32);
    // Core tries it by itself now.
    assert_eq!(os_error(thread.open().unwrap_err()), 32);
    assert_eq!(root.marked(RUN), Some((2, 1)));
    drop(writer);
    assert_eq!((*thread.open().unwrap()).clone(), editor.0);
    assert_eq!(root.marked(RUN), Some((3, LAST)));
    thread.end();
}

#[test]
fn a_mark_that_another_program_reads_goes_when_that_one_has_done_or_stays_and_is_logged() {
    let root = Root::new();
    with_records(&root);
    let thread = root.start(RUN);
    thread.open().unwrap();
    let held = reader(&root.mark());
    let asked = Instant::now();
    let answer = thread.ask(Job::Settled);
    assert!(matches!(answer.outcome, Outcome::Settled));
    assert!(asked.elapsed() >= PATIENCE);
    let failed = [json!({"os_error":32})];
    assert_eq!(root.logged("journal.markFailed"), failed);
    assert_eq!(root.marked(RUN), Some((1, LAST)));

    // This one waits for the same mark longer than the thread does, so that the machine may be slow.
    let mut files = Files::new(root.0.clone());
    thread.end();
    files.claim(Instant::now() + DEADLINE).unwrap();
    let removes = std::thread::spawn(move || files.remove_mark(Instant::now() + DEADLINE));
    std::thread::sleep(PATIENCE / 4);
    assert!(!removes.is_finished());
    drop(held);
    removes.join().unwrap().unwrap();
    assert_eq!(root.marked(RUN), None);
    assert_eq!(root.logged("journal.markFailed"), failed);
}

#[test]
fn the_user_can_leave_out_the_record_at_which_core_ended_and_the_old_file_stays() {
    for (place, line, revision) in [(1, 2, 0), (2, 3, 2), (LAST, 3, 2)] {
        let root = Root::new();
        with_records(&root);
        let there = root.read();
        root.set_mark(RUN, 2, place);
        let thread = root.start(RUN);
        assert_eq!(thread.open(), Err(not_replayed(&root, 2, true)));
        // As long as the old file cannot be kept, it stays the journal, and no core opens it.
        let other = root.no_new_journal();
        let (document, set_aside) = thread.opened(Job::Before);
        assert!(matches!(document, Err(Fault::CannotWrite { .. })));
        assert_eq!(set_aside, None);
        assert_eq!(root.names().len(), 2);
        assert_eq!(root.marked(RUN), Some((2, place)));
        drop(other);

        let (document, set_aside) = thread.opened(Job::Before);
        let mut editor = Editor((*document.unwrap()).clone());
        assert_eq!(editor.0.revision(), revision);
        let detail = format!(
            "Line {line} of the journal: it is left out with all that follows, as the user chose."
        );
        let told = root.aside(DocSetAsideReason::Before, true, &detail);
        assert_eq!(set_aside, told);
        assert_eq!(fs::read(root.kept()).unwrap(), there);
        assert_eq!(root.marked(RUN), None);
        thread.recorded(&mut editor, &[set_format()]);
        thread.end();
        let thread = root.start(RUN);
        let (document, set_aside) = thread.opened(OPEN);
        assert_eq!((*document.unwrap()).clone(), editor.0);
        assert_eq!(set_aside, told);
        thread.end();
    }
}

#[test]
fn one_record_after_the_other_can_be_left_out_down_to_the_base() {
    let lines = |journal: &[u8]| -> Vec<Vec<u8>> {
        let lines = journal.split_inclusive(|byte| *byte == b'\n');
        lines.skip(1).map(<[u8]>::to_vec).collect()
    };
    let root = Root::new();
    let mut editor = with_records(&root);
    let mut journal = journal_of("00000000-0000-4000-8000-0000000000d1", &editor.0);
    let mut documents = vec![];
    for db in [-2.0, -3.0, -4.0] {
        documents.push(editor.0.clone());
        let group = editor.group(&[gain(db)]);
        journal.extend(group.line(Some(editor.0.revision())));
    }
    fs::write(root.journal(), &journal).unwrap();
    let mut left = lines(&journal);
    while let Some(document) = documents.pop() {
        root.set_mark(RUN, 2, LAST);
        let thread = root.start(RUN);
        assert_eq!(thread.open(), Err(not_replayed(&root, 2, true)));
        assert_eq!(*thread.opened(Job::Before).0.unwrap(), document);
        thread.end();
        left.pop();
        assert_eq!(lines(&root.read()), left);
    }
}

#[test]
fn nothing_is_left_out_of_a_journal_that_is_not_the_one_that_ended_core() {
    let root = Root::new();
    let mut editor = with_records(&root);
    root.set_mark(RUN, 2, 1);
    let thread = root.start(RUN);
    assert_eq!(thread.open(), Err(not_replayed(&root, 2, true)));
    let mut other = root.read();
    let group = editor.group(&[gain(-2.0)]);
    other.extend(group.line(Some(editor.0.revision())));
    fs::write(root.journal(), &other).unwrap();
    let nothing = (Err(not_replayed(&root, 2, false)), None);
    assert_eq!(thread.opened(Job::Before), nothing);
    assert_eq!(root.read(), other);
    assert_eq!(root.names(), ["document.utai-journal"]);
    let (document, _) = thread.opened(Job::Open { again: true });
    assert_eq!(*document.unwrap(), editor.0);
    thread.end();
}

#[test]
fn where_nothing_can_be_left_out_the_file_stays_and_the_user_can_still_begin_a_new_document() {
    // Core ended before the first record, or it started the journal anew after the replay.
    for (place, before) in [(0, false), (LAST, true)] {
        let root = Root::new();
        let document = with_records(&root).0;
        let there = journal_of("00000000-0000-4000-8000-0000000000d1", &document);
        fs::write(root.journal(), &there).unwrap();
        root.set_mark(RUN, 2, place);
        let thread = root.start(RUN);
        assert_eq!(thread.open(), Err(not_replayed(&root, 2, before)));
        let nothing = (Err(not_replayed(&root, 2, false)), None);
        assert_eq!(thread.opened(Job::Before), nothing);
        assert_eq!(root.read(), there);
        assert_eq!(root.names(), ["document.utai-journal"]);
        assert_eq!(root.marked(RUN), Some((2, place)));
        let (document, _) = thread.opened(Job::New);
        assert_eq!(*document.unwrap(), Document::default());
        assert_eq!(fs::read(root.kept()).unwrap(), there);
        assert_eq!(root.marked(RUN), None);
        thread.end();
    }
}

#[test]
fn an_opening_that_fails_has_not_ended_core_and_touches_no_mark_of_another_one() {
    let root = Root::new();
    with_records(&root);
    let good = root.read();
    // It was begun and came to its end, so it takes the place of the one that ended core.
    root.set_mark(RUN, 1, 1);
    fs::write(root.journal(), &good[1..]).unwrap();
    let thread = root.start(RUN);
    for _ in 0..3 {
        assert!(matches!(thread.open(), Err(Fault::Corrupt { .. })));
        assert_eq!(root.marked(RUN), None);
    }
    fs::write(root.journal(), &good).unwrap();
    // It did not get as far as that.
    root.set_mark(RUN, 1, 1);
    let writer = root.writer();
    assert_eq!(os_error(thread.open().unwrap_err()), 32);
    assert_eq!(root.marked(RUN), Some((1, 1)));
    drop(writer);
    thread.open().unwrap();
    assert_eq!(root.marked(RUN), Some((2, LAST)));

    // While this core has the lock, the mark is its own.
    let second = root.start(RUN);
    assert_eq!(os_error(second.open().unwrap_err()), 32);
    for job in [Job::Settled, Job::End] {
        second.ask(job);
        assert_eq!(root.marked(RUN), Some((2, LAST)));
    }
    second.end();
    thread.end();
}

#[test]
fn a_mark_that_cannot_be_written_costs_no_document_and_one_line_for_each_opening() {
    let root = Root::new();
    let editor = with_records(&root);
    fs::create_dir(root.mark()).unwrap();
    for openings in 1..=3 {
        let thread = root.start(RUN);
        assert_eq!((*thread.open().unwrap()).clone(), editor.0);
        thread.end();
        let failed = vec![json!({"os_error":5}); openings];
        assert_eq!(root.logged("journal.markFailed"), failed);
    }
}

#[test]
fn a_test_project_begins_a_journal_of_its_own_and_one_that_cannot_leaves_the_old_one() {
    let root = Root::new();
    let mut editor = with_records(&root);
    let id = root.header()["document"].clone();
    let mut project = Editor(editor.0.clone());
    project.group(&[gain(-6.0)]);
    let begin = || Job::Begin(Arc::new(project.0.clone()));
    let thread = root.start(RUN);
    thread.open().unwrap();
    let reader = root.reader();
    let refused = thread.change(begin()).unwrap_err();
    assert!(matches!(refused.fault, Fault::CannotWrite { .. }) && refused.instead.is_none());
    thread.recorded(&mut editor, &[gain(-3.0)]);
    assert_eq!(root.header()["document"], id);
    drop(reader);

    thread.change(begin()).unwrap();
    let header = root.header();
    assert_eq!(header["test"], true);
    assert_ne!(header["document"], id);
    assert_eq!(header["revision"], project.0.revision());
    thread.recorded(&mut project, &[gain(-7.0)]);
    thread.end();
    assert_eq!(root.document(), project.0);
    assert_eq!(root.names(), ["document.utai-journal"]);
}
