// SPDX-License-Identifier: GPL-3.0-or-later
//! The records of the exports that have not ended, and the partial files that an audio process has left
//! (docs/dev/core.md, "Records of exports"). None of these files is touched on the dispatcher. The records have a thread
//! of their own, and so has each look at a partial file, because that lies in a folder of the user, which can be slow or
//! gone.
use crate::{
    exports::{self, By},
    links, platform,
    runtime::{Input, app_error, write_log},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use utai_errors::ErrorCode;
use utai_log::{Level, Logger};
use utai_protocol::types::{ErrorObject, ExportRun};
use utai_storage::{NotWritten, PATIENCE, Read, Waited, retry};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SHARING_VIOLATION};

const FOLDER: &str = r"recovery\exports";
/// Rises only when an older program would misread a record.
const FORMAT: u32 = 1;
/// Two of the longest paths fit into it.
const MAX_BYTES: u64 = 1 << 20;
/// How many records a core takes. Each of them has a thread for the look at its partial file.
const MOST: usize = 64;
/// How many files a core reads for that, the newest ones first.
const NAMES: usize = 256;
/// How long a record of an export stays whose end the user knows, if nobody can tell what became of its partial file.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// As many lines of the log of a dead process as the guardian keeps of what a process prints.
const LAST_LOG_LINES: usize = 20;
/// The pause between two tries when the disk does not take a record or does not let it go.
const AGAIN: Duration = Duration::from_secs(1);

/// What one file says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    #[serde(rename = "utaiExport")]
    format: u32,
    pub run: ExportRun,
    pub stage: Stage,
}
/// What the next core has to know of an export.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Stage {
    /// Nobody has told the user of an end.
    Open,
    /// Nor of this one: the export was cancelled, and there is no new file.
    Cancelled(By),
    /// The user knows the end. Only the partial file can still be there.
    Ended,
}
impl Record {
    fn new(run: ExportRun, stage: Stage) -> Self {
        Self {
            format: FORMAT,
            run,
            stage,
        }
    }
}
/// What a look at a partial file finds, and leaves behind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Remains {
    /// It was there, nobody was writing it, and now it is gone.
    Removed,
    Absent,
    /// Somebody has it, its folder cannot be reached, or it is nothing that core may remove.
    Unknown,
}

/// What core does with these files. A test puts a disk that stands still in the place of [`Files`].
pub(crate) trait Disk: Send + Sync + 'static {
    fn read(&self) -> Vec<Record>;
    /// The record is on the disk when this returns. `again` says that this has failed before: then there is one try and no
    /// new line in the log.
    fn write(&self, record: &Record, again: bool) -> Result<(), ErrorObject>;
    /// Whether the record is gone. `again` is as above.
    fn remove(&self, task: &str, again: bool) -> bool;
    /// Removes the partial file of an export that nobody works on, unless somebody has it.
    fn look(&self, run: &ExportRun) -> Remains;
    /// What this process of this run wrote into its log last.
    fn last_events(&self, instance: &str, pid: u32) -> Vec<String>;
}

enum Job {
    Read,
    /// The first record of an export, which waits for it.
    Begin(Box<Record>),
    /// From now on the disk has this record of the export with this task id, or none.
    Settle(String, Option<Box<Record>>),
}
pub(crate) enum Answer {
    Read(Vec<Record>),
    /// The record of the export with this task id is on the disk, or why it is not.
    Begun(String, Result<(), ErrorObject>),
    /// So many jobs of the last kind are done.
    Settled(usize),
}
/// Does one job after the other until the dispatcher is gone. What the disk refuses at the end of an export is tried again
/// and again: with a wrong record the next core would tell the user another end.
fn work(files: &dyn Disk, jobs: &mpsc::Receiver<Job>, answer: impl Fn(Answer) -> bool) {
    let settle = |task: &str, record: &Option<Box<Record>>, again| match record {
        Some(record) => files.write(record, again).is_ok(),
        None => files.remove(task, again),
    };
    let mut refused = BTreeMap::new();
    loop {
        let job = if refused.is_empty() {
            jobs.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            jobs.recv_timeout(AGAIN)
        };
        let goes_on = match job {
            Ok(Job::Read) => answer(Answer::Read(files.read())),
            Ok(Job::Begin(record)) => {
                let written = files.write(&record, false);
                answer(Answer::Begun(record.run.task_id, written))
            }
            Ok(Job::Settle(task, record)) => {
                // The newer one counts.
                let mut done = usize::from(refused.remove(&task).is_some());
                if settle(&task, &record, false) {
                    done += 1;
                } else {
                    refused.insert(task, record);
                }
                answer(Answer::Settled(done))
            }
            Err(RecvTimeoutError::Timeout) => {
                let before = refused.len();
                refused.retain(|task, record| !settle(task, record, true));
                answer(Answer::Settled(before - refused.len()))
            }
            Err(RecvTimeoutError::Disconnected) => false,
        };
        if !goes_on {
            return;
        }
    }
}

/// The dispatcher's end of the threads.
pub(crate) struct Records {
    disk: Arc<dyn Disk>,
    jobs: mpsc::Sender<Job>,
    answers: mpsc::SyncSender<Input>,
    /// How many jobs are not done.
    open: usize,
    were_read: bool,
}
impl Records {
    pub fn start(disk: impl Disk, answers: mpsc::SyncSender<Input>) -> Result<Self, ErrorObject> {
        let disk: Arc<dyn Disk> = Arc::new(disk);
        let (jobs, receive) = mpsc::channel();
        let (files, send) = (disk.clone(), answers.clone());
        thread::Builder::new()
            .name("core exports".into())
            .spawn(move || {
                let answer = |answer| send.send(Input::Record(Box::new(answer))).is_ok();
                work(&*files, &receive, answer);
            })
            .map_err(links::thread_error)?;
        Ok(Self {
            disk,
            jobs,
            answers,
            open: 0,
            were_read: false,
        })
    }
    fn send(&mut self, job: Job) {
        self.open += 1;
        // The thread ends only after the dispatcher, or with a panic, which ends core.
        let _ = self.jobs.send(job);
    }
    /// Reads what the cores before this one have left. Only the one that has the lock of the journal may ask for it.
    pub fn read_once(&mut self) {
        if !std::mem::replace(&mut self.were_read, true) {
            self.send(Job::Read);
        }
    }
    /// Writes the first record of an export. The answer is `Answer::Begun`.
    pub fn begin(&mut self, run: ExportRun) {
        let record = Record::new(run, Stage::Open);
        self.send(Job::Begin(Box::new(record)));
    }
    pub fn mark(&mut self, run: ExportRun, stage: Stage) {
        let task = run.task_id.clone();
        let record = Record::new(run, stage);
        self.send(Job::Settle(task, Some(Box::new(record))));
    }
    pub fn remove(&mut self, task: &str) {
        self.send(Job::Settle(task.into(), None));
    }
    pub fn answered(&mut self, answer: &Answer) {
        self.open -= match answer {
            Answer::Read(_) | Answer::Begun(..) => 1,
            Answer::Settled(jobs) => *jobs,
        };
    }
    /// Whether the disk has all that core wanted to write, and nothing that core wanted to remove.
    pub fn is_idle(&self) -> bool {
        self.open == 0
    }
    /// Looks at the partial file on a thread that nothing else waits for. The answer is `Input::Looked`. Before it comes
    /// `Input::LastEvents` for the process with this instance and this pid: the log is on the disk of UtaiEditor, and the
    /// partial file can be where nobody answers.
    pub fn look(&self, run: ExportRun, worker: Option<(String, u32)>) -> Result<(), ErrorObject> {
        let (disk, answers) = (self.disk.clone(), self.answers.clone());
        let thread = thread::Builder::new().name("core partial".into());
        let started = thread.spawn(move || {
            if let Some((instance, pid)) = worker {
                let events = disk.last_events(&instance, pid);
                let _ = answers.send(Input::LastEvents(run.task_id.clone(), events));
            }
            let remains = disk.look(&run);
            let _ = answers.send(Input::Looked(run.task_id, remains));
        });
        started.map(|_| ()).map_err(links::thread_error)
    }
}

/// The records in `recovery/exports/<taskId>.json` below the data root. What stands there is not trusted: a record that
/// this program cannot have written is left alone, and only a path that core makes itself is ever removed.
pub(crate) struct Files {
    root: PathBuf,
    /// Where all processes of this run write their logs.
    log_dir: PathBuf,
    run8: String,
    log: Arc<Logger>,
}
impl Files {
    /// Touches nothing yet.
    pub fn new(root: PathBuf, log_dir: PathBuf, run: &str, log: Arc<Logger>) -> Self {
        Self {
            root,
            log_dir,
            run8: run[..8].into(),
            log,
        }
    }
    /// The files whose names end so, with the time of the last write, the newest ones first.
    fn names(&self, end: &str) -> Vec<(SystemTime, String)> {
        let folder = self.root.join(FOLDER);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return vec![],
            Err(error) => {
                self.failed(&folder, &error);
                return vec![];
            }
        };
        let mut files: Vec<_> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let task = entry.file_name().to_str()?.strip_suffix(end)?.to_owned();
                let written = entry.metadata().and_then(|file| file.modified()).ok()?;
                utai_doc::valid_uuid(&task).then_some((written, task))
            })
            .collect();
        files.sort_by_key(|(written, _)| Reverse(*written));
        files
    }
    fn read_one(&self, task: &str, until: Instant) -> Result<Record, String> {
        let file = fs::symlink_metadata(self.root.join(name(task)));
        let file = file.map_err(|error| error.kind().to_string())?;
        if !file.is_file() || file.len() > MAX_BYTES {
            return Err("It is no file, or a very long one.".into());
        }
        match utai_storage::read(&self.root, &name(task), until) {
            Read::Found(found) => match found.parse(|bytes| parse(bytes, task)) {
                Ok((record, _)) => Ok(record),
                Err((why, _)) => Err(why),
            },
            Read::Absent(_) => Err("It is not there any more.".into()),
            Read::Unreadable(failure) => Err(format!("Win32 {}", failure.os_error)),
        }
    }
    /// How long files are held on the machines of users is only known from this line.
    fn held(&self, path: &Path, waited: Option<Waited>, ok: bool) {
        if let Some(waited) = waited {
            let fields = json!({"path":path,"tries":waited.tries,"waited_ms":waited.time.as_millis() as u64,"os_error":waited.os_error,"ok":ok});
            write_log(&self.log, Level::Warn, "storage.held", fields, None);
        }
    }
    fn failed(&self, path: &Path, error: &io::Error) {
        self.warn(json!({"path":path,"os_error":error.raw_os_error().unwrap_or(0)}));
    }
    fn warn(&self, fields: Value) {
        write_log(&self.log, Level::Warn, "core.exportFile", fields, None);
    }
}
impl Disk for Files {
    fn read(&self) -> Vec<Record> {
        // What a core that ended in the middle of a write has left. No record has this name.
        for (_, task) in self.names(".json.utai-partial") {
            let path = self.root.join(half_written(&task));
            if let Err(error) = platform::remove_plain_file(&path) {
                self.failed(&path, &error);
            }
        }
        let names = self.names(".json");
        let not_read = names.len().saturating_sub(NAMES);
        // All of them together, because the record of a new export waits behind this. What is held longer is for the next
        // start.
        let until = Instant::now() + PATIENCE;
        let (mut records, mut ended) = (vec![], vec![]);
        for (written, task) in names.into_iter().take(NAMES) {
            let is_old = || written.elapsed().is_ok_and(|age| age > KEPT);
            let why = match self.read_one(&task, until) {
                Ok(record) if record.stage != Stage::Ended => {
                    records.push(record);
                    continue;
                }
                Ok(_) if is_old() => {
                    self.remove(&task, true);
                    "Its partial file could not be removed for 30 days.".into()
                }
                Ok(record) => {
                    ended.push(record);
                    continue;
                }
                Err(why) => why,
            };
            self.warn(json!({"path":self.root.join(name(&task)),"why":why}));
        }
        // First the ones that the user has not heard of.
        records.append(&mut ended);
        let not_taken = not_read + records.len().saturating_sub(MOST);
        if not_taken > 0 {
            self.warn(json!({"path":self.root.join(FOLDER),"notTaken":not_taken}));
        }
        records.truncate(MOST);
        records
    }
    fn write(&self, record: &Record, again: bool) -> Result<(), ErrorObject> {
        // Audio can tell of an export with any id, and this one would be the name of a file. No other core would take it.
        if !exports::is_ours(&record.run) {
            return Ok(());
        }
        let until = patience(again);
        let file = name(&record.run.task_id);
        let path = self.root.join(&file);
        let refused = |path: &Path, os_error: i32| {
            if !again {
                self.warn(json!({"path":path,"os_error":os_error}));
            }
            Err(app_error(
                ErrorCode::StorageCannotWrite,
                json!({"path":path,"os_error":os_error}),
                "The record of the export could not be written, so the export was not begun.",
            ))
        };
        // The write goes into whatever has the name of the half-written record, and that can be a second name of a file of
        // the user.
        let half = self.root.join(half_written(&record.run.task_id));
        let (removed, waited) = retry(until, || platform::remove_plain_file(&half));
        if let Err(error) = removed
            && error.kind() != io::ErrorKind::NotFound
        {
            self.held(&half, waited, false);
            return refused(&half, error.raw_os_error().unwrap_or(0));
        }
        let bytes = serde_json::to_vec(record).expect("a record has a text");
        let slot = match utai_storage::read(&self.root, &file, until) {
            Read::Absent(slot) => Ok(slot),
            // Whatever it is, it has the name of this export.
            Read::Found(found) => {
                let any = found.parse(|_| Ok::<_, std::convert::Infallible>(()));
                Ok(any.map_err(|(never, _)| never).expect("any content").1)
            }
            Read::Unreadable(failure) => Err(NotWritten::Failed(failure)),
        };
        match slot.and_then(|slot| slot.write(&bytes, until)) {
            Ok(waited) => {
                self.held(&path, waited, true);
                Ok(())
            }
            Err(NotWritten::Changed) => refused(&path, ERROR_SHARING_VIOLATION as i32),
            Err(NotWritten::Failed(failure)) => {
                self.held(&path, failure.waited, false);
                refused(&path, failure.os_error)
            }
        }
    }
    fn remove(&self, task: &str, again: bool) -> bool {
        // As above.
        if !utai_doc::valid_uuid(task) {
            return true;
        }
        let path = self.root.join(name(task));
        let (removed, waited) = retry(patience(again), || platform::remove_plain_file(&path));
        self.held(&path, waited, removed.is_ok());
        match removed {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                if !again {
                    self.failed(&path, &error);
                }
                false
            }
            _ => true,
        }
    }
    fn look(&self, run: &ExportRun) -> Remains {
        if !exports::is_ours(run) {
            return Remains::Unknown;
        }
        let path = exports::partial_path(&run.output_path, &run.task_id);
        let path = Path::new(&path);
        let (removed, waited) = retry(patience(false), || platform::remove_plain_file(path));
        self.held(path, waited, removed.is_ok());
        match removed {
            Ok(()) => Remains::Removed,
            // Another error says that the folder is not there. It can be on a drive that comes back.
            Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => {
                Remains::Absent
            }
            Err(error) => {
                self.failed(path, &error);
                Remains::Unknown
            }
        }
    }
    fn last_events(&self, instance: &str, pid: u32) -> Vec<String> {
        let folder = &self.log_dir;
        let events =
            utai_log::files::last_events(folder, instance, &self.run8, pid, LAST_LOG_LINES);
        events.unwrap_or_else(|error| {
            self.warn(json!({"path":folder,"why":format!("{error:?}")}));
            vec![]
        })
    }
}

/// Until when a file that another program holds is tried.
fn patience(again: bool) -> Instant {
    Instant::now() + if again { Duration::ZERO } else { PATIENCE }
}
/// The file of an export below the data root. The id is a UUID.
fn name(task: &str) -> String {
    format!(r"{FOLDER}\{task}.json")
}
/// Where `utai-storage` writes it first.
fn half_written(task: &str) -> String {
    name(task) + ".utai-partial"
}
fn parse(bytes: &[u8], task: &str) -> Result<Record, String> {
    // Not the words of the error, because they can repeat what the file says, at any length.
    let bad =
        |error: serde_json::Error| format!("{:?} error at {}", error.classify(), error.column());
    let record: Record = serde_json::from_slice(bytes).map_err(bad)?;
    if record.format != FORMAT {
        return Err(format!("It has format {}.", record.format));
    }
    if record.run.task_id != task || !exports::is_ours(&record.run) {
        return Err("No core has made this path, this range or this id.".into());
    }
    Ok(record)
}

#[cfg(test)]
mod tests;
