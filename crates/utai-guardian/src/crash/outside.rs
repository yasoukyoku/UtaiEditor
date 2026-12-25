// SPDX-License-Identifier: GPL-3.0-or-later
//! The dump of a process that hangs. It cannot ask for one, so the guardian writes it from outside, on a thread of its own:
//! a disk that does not answer while the dump is written must not hold up the loop that looks after all processes. That
//! thread logs nothing. So one that never comes back can be left to itself, and the last line of the guardian stays the last
//! one. The loop gives a dump its name and logs what became of it.
use super::{
    records::{Crashes, Say, say_failed, say_written},
    requests::{Failure, Outcome},
    turns::{NoTurn, Reason, Stop, Turns, held_by_one_left_behind},
};
use crate::runtime::Record;
use serde_json::json;
use std::{
    fs::{self, File},
    io,
    os::windows::io::AsRawHandle,
    path::PathBuf,
    sync::{
        Arc, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};
use utai_crash_format::{filetime, read_dump};
use utai_protocol::types::DumpTrigger;
use utai_supervise::{DumpChoice, DumpError, DumpKind, DumpSource, LATE, Process};
use windows_sys::Win32::{
    Foundation::{ERROR_CANCELLED, ERROR_INVALID_DATA, ERROR_TIMEOUT},
    System::IO::CancelSynchronousIo,
};

/// A dump that was stopped at its limit has this long to end.
pub const GRACE: Duration = Duration::from_secs(1);

/// Writes a dump of this kind into the file, until the last argument says that nobody wants it any more. A test can take
/// another one.
pub type WriteDump = Arc<
    dyn Fn(&Process, &File, DumpKind, &dyn Fn() -> bool) -> Result<DumpSource, DumpError>
        + Send
        + Sync,
>;

/// Whoever writes the dumps of the processes that hang.
pub struct Outside {
    crashes: Arc<Crashes>,
    write: WriteDump,
    limit: Duration,
    /// `GRACE`, unless a test gives a dump longer.
    pub grace: Duration,
    /// Each thread has a copy until its end.
    #[cfg(test)]
    working: Arc<()>,
    /// Each dump that the loop looks after has a copy.
    open: Arc<()>,
}

/// A dump that is being written.
pub struct HangDump {
    time: u64,
    begun: Instant,
    limit: Duration,
    grace: Duration,
    /// The part of the limit that is over.
    spent: Duration,
    stop: Arc<Stop>,
    result: Receiver<Result<Whole, Unwritten>>,
    thread: Option<Arc<JoinHandle<()>>>,
    cancels: Cancels,
    /// It was given up while a cancel was still under way.
    no_cancel_ended_it: bool,
    never_began: bool,
    gave_way: bool,
    holding: Holding,
    _open: Arc<()>,
}

/// Whether the thread of a dump is inside the call that writes it, also one that was left to itself. A dump of the process
/// itself can hold every thread of the process until that call returns, and so can one of a snapshot that could not be
/// taken: then the dump is that of the process itself, which the thread learns only when the call returns.
#[derive(Clone, Default)]
pub struct Holding(Arc<AtomicBool>);

impl Holding {
    pub fn holds(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Marks the call, until it returns or the writer panics.
struct InTheCall<'a>(&'a AtomicBool);

impl<'a> InTheCall<'a> {
    fn new(holding: &'a Holding) -> Self {
        holding.0.store(true, Ordering::Release);
        Self(&holding.0)
    }
}

impl Drop for InTheCall<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// What became of the dump of a process that hung.
pub struct Hang {
    /// When it was found to hang.
    pub time: u64,
    pub outcome: Outcome,
}

/// A dump that has everything but its name.
struct Whole {
    part: PathBuf,
    bytes: u64,
    source: DumpSource,
    choice: DumpChoice,
}

/// A dump that is not there, which kind it was to be if it had its turn, and why there was no snapshot if it was to be
/// that of the process itself.
struct Unwritten {
    outcome: Outcome,
    /// Boxed, so that the error stays small.
    choice: Option<Box<DumpChoice>>,
    without_snapshot: Option<utai_supervise::Error>,
}

impl From<Outcome> for Unwritten {
    fn from(outcome: Outcome) -> Self {
        Self {
            outcome,
            choice: None,
            without_snapshot: None,
        }
    }
}

impl Outside {
    pub fn new(crashes: Arc<Crashes>, write: WriteDump, limit: Duration) -> Self {
        Self {
            crashes,
            write,
            limit,
            grace: GRACE,
            #[cfg(test)]
            working: Arc::default(),
            open: Arc::default(),
        }
    }

    /// Whether the loop looks after a dump, from its start until its limit and the second after it at most. Then the clone of
    /// a process can be in the job. A thread that was left to itself can keep its clone longer.
    pub fn is_dumping(&self) -> bool {
        Arc::strong_count(&self.open) > 1
    }

    /// Whether a thread still writes a dump, also one that was left to itself.
    #[cfg(test)]
    pub fn is_working(&self) -> bool {
        Arc::strong_count(&self.working) > 1
    }

    /// Begins the dump of this process. `over` is called on its thread when there is a result.
    pub fn start(&self, record: &Record, over: impl FnOnce() + Send + 'static) -> HangDump {
        let time = filetime(SystemTime::now());
        let stop = Arc::new(Stop::default());
        let holding = Holding::default();
        let cancels = Cancels::default();
        let work = Work {
            crashes: self.crashes.clone(),
            write: self.write.clone(),
            limit: self.limit,
            process: record.process.clone(),
            instance: record.entry.instance.clone(),
            time,
            stop: stop.clone(),
            holding: holding.clone(),
            cancels: cancels.clone(),
        };
        #[cfg(test)]
        let working = self.working.clone();
        let (tell, result) = mpsc::channel();
        let without_a_thread = tell.clone();
        let thread = thread::Builder::new()
            .name("hang dump".into())
            .spawn(move || {
                #[cfg(test)]
                let _working = working;
                // If it was left to itself, nobody listens. A dump that is whole all the same waits for the next start.
                let _ = tell.send(work.dump());
                over();
            })
            .map_err(|error| {
                let failure = Failure::new("CreateThread", &error);
                let _ = without_a_thread.send(Err(Outcome::Failed(failure).into()));
            });
        HangDump {
            time,
            begun: Instant::now(),
            limit: self.limit,
            grace: self.grace,
            spent: Duration::ZERO,
            stop,
            result,
            thread: thread.ok().map(Arc::new),
            cancels,
            no_cancel_ended_it: false,
            never_began: false,
            gave_way: false,
            holding,
            _open: self.open.clone(),
        }
    }

    /// One look at a dump, `elapsed` after the one before. When it is over, this gives a whole dump its name and says in the
    /// log what became of it.
    pub fn look(
        &self,
        dump: &mut HangDump,
        record: &Record,
        elapsed: Duration,
        say: Say<'_>,
    ) -> Option<Hang> {
        let result = dump.look(elapsed, &self.crashes.turns)?;
        let (instance, pid) = (&record.entry.instance, record.process.pid());
        let mut fields = record.fields();
        fields["trigger"] = json!(DumpTrigger::HangWatchdog);
        let without_snapshot = match &result {
            Ok(Whole {
                source: DumpSource::Process(error),
                ..
            }) => Some(error),
            Ok(_) => None,
            Err(unwritten) => unwritten.without_snapshot.as_ref(),
        };
        let without_snapshot = without_snapshot.map(ToString::to_string);
        if let Some(why) = &without_snapshot {
            fields["snapshotFailed"] = why.as_str().into();
        }
        let choice = match &result {
            Ok(whole) => Some(whole.choice),
            Err(unwritten) => unwritten.choice.as_deref().copied(),
        };
        if let Some(choice) = choice {
            fields["dumpKind"] = choice.kind.name().into();
            fields["dumpReason"] = choice.reason.name().into();
            if let Some(bytes) = choice.private_bytes {
                fields["privateBytes"] = bytes.into();
            }
            if let Some(bytes) = choice.commit_headroom {
                fields["commitHeadroom"] = bytes.into();
            }
        }
        let mut outcome = match result {
            Ok(Whole { part, bytes, .. }) => {
                let named = self.crashes.files.publish(&part, instance, dump.time, pid);
                match named {
                    Ok(file) => Outcome::Written { file, bytes },
                    Err(error) => {
                        Outcome::Failed(Failure::new("MoveFileExW", &error).but_stays(&part))
                    }
                }
            }
            Err(unwritten) => unwritten.outcome,
        };
        if let Outcome::Failed(failure) | Outcome::Interrupted(failure) = &mut outcome {
            // So that the record says it as well.
            if let Some(why) = &without_snapshot {
                failure.detail += &format!("; there was no snapshot: {why}");
            }
        }
        // A process that asked for its own dump stopped this one: the process that hangs is not to blame.
        dump.gave_way = matches!(outcome, Outcome::Interrupted(_))
            && dump.stop.reason() == Some(Reason::Request);
        if let Outcome::Written { file, bytes } = &outcome {
            say_written(fields, file, *bytes, dump.begun, say);
        } else if let Outcome::Failed(failure) | Outcome::Interrupted(failure) = &outcome {
            say_failed(&record.entry.role.0, fields, failure, say);
        }
        Some(Hang {
            time: dump.time,
            outcome,
        })
    }
}

impl HangDump {
    /// Whether it waited for its file when its limit was over, so that the disk may be to blame and not the process.
    pub fn waited_for_its_file(&self) -> bool {
        self.no_cancel_ended_it || self.cancels.0.ended_one_late.load(Ordering::Acquire)
    }

    /// Whether it had not begun when its limit was over: it waited for its turn behind another dump, or for its file to be
    /// made. Then the process is not to blame either.
    pub fn never_began(&self) -> bool {
        self.never_began
    }

    /// Whether a process that asked for its own dump stopped it. Then the process that hangs is not to blame either.
    pub fn gave_way(&self) -> bool {
        self.gave_way
    }

    /// Whether its thread is in the call that writes it, for as long as that thread runs.
    pub fn holding(&self) -> Holding {
        self.holding.clone()
    }

    fn look(&mut self, elapsed: Duration, turns: &Turns) -> Option<Result<Whole, Unwritten>> {
        match self.result.try_recv() {
            Ok(result) => return Some(result),
            Err(TryRecvError::Disconnected) => {
                let failure = Failure {
                    call: "hang dump",
                    os_error: ERROR_INVALID_DATA,
                    detail: "its thread panicked".into(),
                };
                return Some(Err(Outcome::Failed(failure).into()));
            }
            Err(TryRecvError::Empty) => {}
        }
        // As for every silence, only time in which the loop itself ran counts.
        if elapsed <= LATE {
            self.spent += elapsed;
        }
        let is_late = self.spent >= self.limit;
        if is_late {
            self.never_began |= turns.stop_at_limit(&self.stop);
        }
        let reason = self.stop.reason()?;
        let is_given_up = self.spent >= self.limit + self.grace;
        // The question whether to go on reaches only a dump that computes, and this only one that waits for its file.
        if let Some(thread) = &self.thread {
            // Each cancel has the handle until it returns. One of an earlier look that is still away waits, almost always, for
            // an operation that it cannot end. There is one, because a look counts for `LATE` at most and so never for more
            // than `GRACE`: the look that gives up is not the first one after the limit.
            self.no_cancel_ended_it = is_given_up && Arc::strong_count(thread) > 1;
            self.cancels.cancel(thread, is_late);
        }
        if !is_given_up {
            return None;
        }
        turns.left_behind(&self.stop);
        let mut failure = stopped(reason, self.limit);
        failure.detail += "; it did not stop when it was asked to";
        Some(Err(Outcome::Interrupted(failure).into()))
    }
}

/// Cancels the file operation that the thread of a dump waits for.
///
/// Each cancel has a thread of its own, because `CancelSynchronousIo` may never return (measured; its documentation says
/// that it does not wait). It returns only once it finds the thread in no file operation. So it waits for one that no cancel
/// can end, for one that began just as the call came, and for the next one if that begins at once. The end of the operation
/// or of the thread lets it return, and mostly another cancel does. So the loop must not make the call, and only the thread
/// of the dump may wait for it, between two operations. A cancel does not begin while that thread holds the lock of the
/// loader, which each new thread needs.
#[derive(Clone, Default)]
struct Cancels(Arc<Cancelling>);

#[derive(Default)]
struct Cancelling {
    /// Held for reading during each cancel, so that a change waits for those that are under way.
    allowed: RwLock<Allowed>,
    /// A cancel at the limit has ended an operation.
    ended_one_late: AtomicBool,
}

#[derive(Clone, Copy, Default)]
enum Allowed {
    #[default]
    Always,
    AtTheLimit,
    Never,
}

impl Cancels {
    /// `is_late`: the limit of the dump is over. Without a thread for the cancel nothing happens, and the next look tries it
    /// again.
    fn cancel(&self, thread: &Arc<JoinHandle<()>>, is_late: bool) {
        let (cancels, thread) = (self.0.clone(), thread.clone());
        let cancel = move || {
            let allowed = cancels
                .allowed
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            let is_allowed = match *allowed {
                Allowed::Always => true,
                Allowed::AtTheLimit => is_late,
                Allowed::Never => false,
            };
            // SAFETY: The handle is that of the thread, which nobody joins, and it has every right.
            if is_allowed && unsafe { CancelSynchronousIo(thread.as_raw_handle()) != 0 } && is_late
            {
                cancels.ended_one_late.store(true, Ordering::Release);
            }
            // Until here, so that a change waits for this cancel and knows what it did.
            drop(allowed);
        };
        let _ = thread::Builder::new()
            .name("hang dump cancel".into())
            .spawn(cancel);
    }

    /// Only for the thread of the dump: what it does from now on is cancelled only as this allows. It waits for the cancels
    /// that are under way, which return because the thread is in no file operation.
    fn allow(&self, allowed: Allowed) {
        *self
            .0
            .allowed
            .write()
            .unwrap_or_else(PoisonError::into_inner) = allowed;
    }
}

/// Removes the part of a dump that is not handed on, also when the writer panics. No cancel ends that removal. When the
/// thread of the dump is done with it, no cancel is under way any more, so whoever then hears of the dump knows whether a
/// cancel ended an operation at the limit.
struct Part {
    path: Option<PathBuf>,
    cancels: Cancels,
}

impl Part {
    fn hand_on(mut self) -> PathBuf {
        self.cancels.allow(Allowed::Never);
        self.path.take().unwrap_or_default()
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(part) = self.path.take() {
            self.cancels.allow(Allowed::Never);
            let _ = fs::remove_file(part);
        }
    }
}

/// What the thread needs.
struct Work {
    crashes: Arc<Crashes>,
    write: WriteDump,
    limit: Duration,
    process: Arc<Process>,
    instance: String,
    time: u64,
    stop: Arc<Stop>,
    holding: Holding,
    cancels: Cancels,
}

impl Work {
    fn dump(&self) -> Result<Whole, Unwritten> {
        let (file, part) = self
            .crashes
            .files
            .create(&self.instance, self.time, self.process.pid())
            .map_err(|(call, error)| self.failed(Failure::new(call, &error)))?;
        let part = Part {
            path: Some(part),
            cancels: self.cancels.clone(),
        };
        // After the part, so that it is closed before the part is removed.
        let mut file = file;
        let written = self.write_into(&mut file);
        drop(file);
        let (bytes, source, choice) = written?;
        Ok(Whole {
            part: part.hand_on(),
            bytes,
            source,
            choice,
        })
    }

    fn write_into(&self, file: &mut File) -> Result<(u64, DumpSource, DumpChoice), Unwritten> {
        let turn = self
            .crashes
            .turns
            .patient(&self.stop)
            .map_err(|no_turn| match no_turn {
                NoTurn::Late => Outcome::Interrupted(Failure {
                    call: "MiniDumpWriteDump",
                    os_error: ERROR_TIMEOUT,
                    detail: format!(
                        "the dump waited more than {} ms for its turn",
                        self.limit.as_millis()
                    ),
                }),
                NoTurn::LeftBehind => Outcome::Failed(held_by_one_left_behind()),
            })?;
        let is_stopped = || self.stop.reason().is_some();
        // With the turn, so that it is chosen by the memory of the process just before its dump.
        let choice = self.process.dump_choice();
        let in_the_call = InTheCall::new(&self.holding);
        let written = (self.write)(&self.process, file, choice.kind, &is_stopped);
        drop(in_the_call);
        // A request needs DbgHelp and nothing else, so the dump flushes and reads its file in peace.
        self.cancels.allow(Allowed::AtTheLimit);
        drop(turn);
        let source = written.map_err(|failed| {
            let error = failed.error;
            let system = io::Error::from_raw_os_error(error.os_error.cast_signed());
            let mut failure = Failure::new(error.call, &system);
            let outcome = if is_stopped() || self.process.is_running().unwrap_or(true) {
                self.failed(failure)
            } else {
                failure.detail = format!("the process ended meanwhile, {}", failure.detail);
                Outcome::Interrupted(failure)
            };
            Unwritten {
                outcome,
                choice: Some(Box::new(choice)),
                without_snapshot: failed.without_snapshot,
            }
        })?;
        // The turn is given back, so a request no longer stops what follows. Only the limit does.
        let after_the_turn = |failure| Unwritten {
            outcome: self.failed_after_the_turn(failure),
            choice: Some(Box::new(choice)),
            without_snapshot: match &source {
                DumpSource::Process(error) => Some(error.clone()),
                DumpSource::Snapshot | DumpSource::Live => None,
            },
        };
        file.sync_all()
            .map_err(|error| after_the_turn(Failure::new("FlushFileBuffers", &error)))?;
        let facts =
            read_dump(file).map_err(|error| after_the_turn(Failure::new("read_dump", &error)))?;
        Ok((facts.bytes, source, choice))
    }

    /// After a dump was stopped, every failure comes from that.
    fn failed(&self, failure: Failure) -> Outcome {
        match self.stop.reason() {
            Some(reason) => Outcome::Interrupted(stopped(reason, self.limit)),
            None => Outcome::Failed(failure),
        }
    }

    /// The same once the dump has given the turn back: only its limit stops it then.
    fn failed_after_the_turn(&self, failure: Failure) -> Outcome {
        if self.stop.is_late() {
            return Outcome::Interrupted(stopped(Reason::Limit, self.limit));
        }
        Outcome::Failed(failure)
    }
}

/// Why a dump was stopped.
fn stopped(reason: Reason, limit: Duration) -> Failure {
    let (os_error, detail) = match reason {
        Reason::Limit => (
            ERROR_TIMEOUT,
            format!("the dump took more than {} ms", limit.as_millis()),
        ),
        Reason::Request => (
            ERROR_CANCELLED,
            "a process asked for its own dump, which goes first".into(),
        ),
    };
    Failure {
        call: "MiniDumpWriteDump",
        os_error,
        detail,
    }
}

#[cfg(test)]
mod tests;
