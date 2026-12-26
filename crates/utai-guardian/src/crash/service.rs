// SPDX-License-Identifier: GPL-3.0-or-later
//! Who gets a dump, and what becomes of it.
//!
//! A client sends its announcement and minidumper's crash request in one call, but minidumper hands over only the first
//! of the two. It asks for a file without saying for whom, and then writes the dump of the process that the request
//! names. So a request is served only while an announcement is waiting that passed the check, and the finished dump tells
//! whose it is.
use super::{
    limits::{Repeats, Watch},
    records::{Crashes, Say, Who, say_failed, say_written},
    requests::{Failure, Outcome, Refusal, Requests},
    turns::{NoTurn, Turn, held_by_one_left_behind},
    voice::Voice,
};
use crate::runtime::{Record, Shared};
use minidumper::{LoopAction, MinidumpBinary, ServerHandler};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};
use utai_crash_format::{ANNOUNCEMENT_MESSAGE_KIND, Announcement, DumpFacts, Trigger, read_dump};
use utai_log::Level;
use utai_supervise::{Job, Process, TargetError};
use windows_sys::Win32::Foundation::ERROR_TIMEOUT;

/// How long the dump of a process that hangs has to give way. It is part of the limit for the dump that waits, so that the
/// client gets its answer in time as before.
pub const TURN_LIMIT: Duration = Duration::from_secs(3);

/// How long an announcement can be ahead of its request. A client sends both at once, so only the dumps of other
/// processes come in between.
pub const REQUEST_WITHIN: Duration = Duration::from_secs(60);

pub struct Service {
    shared: Arc<Shared>,
    voice: Arc<Voice>,
    /// Not held: closing the job at the end of the guardian must not depend on this server.
    job: Weak<Job>,
    crashes: Arc<Crashes>,
    /// The time for one dump, see [`Watch`].
    limit: Duration,
    /// [`TURN_LIMIT`], unless a test gives the dump of a process that hangs longer.
    turn_limit: Duration,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The announcements whose requests are still to come, the oldest first.
    expected: VecDeque<Expected>,
    /// How many of these requests came already: their dumps failed, and nothing told whose they were.
    failed: usize,
    /// The dump that is being written.
    dump: Option<Dump>,
    /// Processes in the job that the guardian did not start itself. Each stays until it has ended.
    unknown: Vec<Asker>,
    refused: HashMap<Refusal, Repeats>,
}

struct Expected {
    since: Instant,
    /// `None` for an announcement that was refused and is in the log: its request comes as well and needs no line.
    waiting: Option<Waiting>,
}

impl State {
    fn expect(&mut self, waiting: Option<Waiting>) {
        self.expected.push_back(Expected {
            since: Instant::now(),
            waiting,
        });
    }

    fn waiting(&self) -> impl Iterator<Item = &Waiting> {
        self.expected
            .iter()
            .filter_map(|expected| expected.waiting.as_ref())
    }

    /// Takes out the announcement whose request came. If several fit, it is the last one: a thread asks again when its
    /// request before is over, and that one may have failed.
    fn arrived(&mut self, fits: impl Fn(Option<&Waiting>) -> bool) -> Option<Expected> {
        let place = self
            .expected
            .iter()
            .rposition(|expected| fits(expected.waiting.as_ref()))?;
        self.expected.remove(place)
    }

    /// Takes out the announcements whose requests are not to come any more: all when as many failed, else the old ones.
    fn over(&mut self, now: Instant) -> Vec<Waiting> {
        let is_old = |expected: &&Expected| now.duration_since(expected.since) >= REQUEST_WITHIN;
        let count = if self.failed < self.expected.len() {
            self.expected.iter().take_while(is_old).count()
        } else {
            self.expected.len()
        };
        // The first requests came first as a rule, so these are the ones that failed.
        self.failed = self.failed.saturating_sub(count);
        self.expected
            .drain(..count)
            .filter_map(|expected| expected.waiting)
            .collect()
    }
}

/// Who asks. The process is held from the check until its dump is finished, so that Windows gives its pid to no other.
#[derive(Clone)]
struct Asker {
    role: String,
    instance: String,
    process: Arc<Process>,
    requests: Arc<Requests>,
    /// The guardian started it and waits for its end. For any other process nobody does.
    is_child: bool,
}

impl Asker {
    fn fields(&self) -> Value {
        json!({"role": self.role, "instance": self.instance, "pid": self.process.pid()})
    }

    /// What a dump that failed means for a request of this process. `ended` is the process that the limit ended.
    fn without_a_dump(&self, ended: Option<u32>, failure: Failure) -> Outcome {
        if self.process.is_running().unwrap_or(true) || ended == Some(self.process.pid()) {
            Outcome::Failed(failure)
        } else {
            Outcome::Interrupted(failure)
        }
    }
}

/// Why a request was refused, with the call of the check that failed, if one did.
struct Refused(Refusal, Option<utai_supervise::Error>);

impl From<Refusal> for Refused {
    fn from(why: Refusal) -> Self {
        Self(why, None)
    }
}

struct Waiting {
    asker: Asker,
    announcement: Announcement,
}

struct Dump {
    part: PathBuf,
    begun: Instant,
    watch: Watch,
    /// Also for a server that ends in the middle of a dump.
    turn: Turn,
}

impl Waiting {
    fn fields(&self) -> Value {
        let mut fields = self.asker.fields();
        fields["thread"] = self.announcement.thread_id.into();
        fields["exceptionCode"] =
            utai_supervise::exit_code_text(self.announcement.exception_code).into();
        fields["trigger"] = self.announcement.trigger.name().into();
        fields
    }

    fn is_shown_by(&self, facts: &DumpFacts) -> bool {
        facts.pid == Some(self.announcement.pid)
            // A request without the exception of its thread gives a dump without a thread.
            && facts
                .thread_id
                .is_none_or(|thread| thread == self.announcement.thread_id)
    }
}

impl Service {
    pub fn new(
        shared: Arc<Shared>,
        voice: Arc<Voice>,
        job: Weak<Job>,
        crashes: Arc<Crashes>,
        limit: Duration,
    ) -> Self {
        Self {
            shared,
            voice,
            job,
            crashes,
            limit,
            turn_limit: TURN_LIMIT,
            state: Mutex::default(),
        }
    }

    /// Forgets what waits, because the connections of the server that ended are gone. A client sends all of it again.
    pub fn reset(&self) {
        let mut state = self.lock();
        if let Some(dump) = state.dump.take() {
            let _ = fs::remove_file(dump.part);
        }
        // Whoever does not ask again had an answer: that of a dump that failed.
        state.failed = state.expected.len();
        self.settle(state);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn child(&self, pid: u32) -> Option<Arc<Record>> {
        // The guardian holds each child that is in this list, so its pid is no other's. Once its end is finished it is not in
        // the list any more, and a late announcement is that of a process that nobody knows.
        self.shared
            .records
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|record| record.process.pid() == pid)
            .cloned()
    }

    fn announced(&self, kind: u32, message: &[u8]) {
        let read = Announcement::decode(message);
        let (Ok((announcement, text)), ANNOUNCEMENT_MESSAGE_KIND) = (read, kind) else {
            self.refused(None, Refusal::Malformed.into());
            return self.expect(None);
        };
        // The text of a panic goes into the log and the record. A process that is not ours may have left the text of
        // Windows in it.
        let text = utai_log::without_system_text(&text);
        let pid = announcement.pid;
        let verdict = self.identify(&announcement).and_then(|asker| {
            let verdict = asker.requests.accept(announcement, text.clone());
            verdict.inspect_err(|_| self.record_without_an_end(&asker))?;
            Ok(asker)
        });
        let asker = match verdict {
            Ok(asker) => asker,
            Err(refused) => {
                // `accept` has noted its own refusal.
                if refused.0 != Refusal::PanicLimit
                    && let Some(child) = self.child(pid)
                {
                    child.requests.refuse(announcement, text, refused.0);
                }
                self.refused(Some(pid), refused);
                return self.expect(None);
            }
        };
        let waiting = Waiting {
            asker,
            announcement,
        };
        let mut fields = waiting.fields();
        if !text.is_empty() {
            fields["message"] = text.into();
        }
        self.voice.log(
            Level::Info,
            "crash.dumpRequested",
            "A process asked for a dump.",
            fields,
            None,
        );
        self.expect(Some(waiting));
    }

    fn expect(&self, waiting: Option<Waiting>) {
        let mut state = self.lock();
        state.expect(waiting);
        self.settle(state);
    }

    /// Looks for requests that are not to come any more. If a dump failed that may have been theirs, it was.
    fn settle(&self, mut state: MutexGuard<'_, State>) {
        let over = state.over(Instant::now());
        drop(state);
        for Waiting {
            asker,
            announcement,
        } in over
        {
            asker.requests.confirm(&announcement);
            self.record_without_an_end(&asker);
        }
    }

    /// Checks who announced itself. The text that a process sends names it, so nothing is believed that Windows does not
    /// say about the process as well.
    fn identify(&self, announcement: &Announcement) -> Result<Asker, Refused> {
        let start = announcement.process_start_time.to_string();
        if let Some(child) = self.child(announcement.pid) {
            // The guardian started it in the job.
            if child.process.process_start_time() != start {
                return Err(Refusal::UnknownProcess.into());
            }
            if !child.process.is_running().unwrap_or(true) {
                return Err(Refusal::ProcessEnded.into());
            }
            return Ok(Asker {
                role: child.entry.role.0.clone(),
                instance: child.entry.instance.clone(),
                process: child.process.clone(),
                requests: child.requests.clone(),
                is_child: true,
            });
        }
        let job = self.job.upgrade().ok_or(Refusal::UnknownProcess)?;
        let process = job
            .open_member(announcement.pid, &start)
            .map_err(|error| match error {
                TargetError::NotInJob => Refusal::NotInJob.into(),
                TargetError::Mismatch => Refusal::UnknownProcess.into(),
                TargetError::Call(error) => Refused(Refusal::UnknownProcess, Some(error)),
            })?;
        let mut state = self.lock();
        let unknown = &mut state.unknown;
        unknown.retain(|asker| asker.process.is_running().unwrap_or(false));
        if let Some(known) = unknown
            .iter()
            .find(|asker| asker.process.pid() == process.pid())
        {
            return Ok(known.clone());
        }
        let asker = Asker {
            role: "unknown".into(),
            instance: "unknown".into(),
            process: Arc::new(process),
            requests: Arc::default(),
            is_child: false,
        };
        unknown.push(asker.clone());
        Ok(asker)
    }

    fn refused(&self, pid: Option<u32>, Refused(why, error): Refused) {
        let repeats = self
            .lock()
            .refused
            .entry(why)
            .or_default()
            .next(Instant::now());
        if let Some(repeats) = repeats {
            let mut fields = json!({"pid": pid, "reason": why.name(), "repeats": repeats});
            if let Some(error) = error {
                fields["detail"] = error.to_string().into();
            }
            self.voice.log(
                Level::Warn,
                "crash.requestRefused",
                "A request for a dump was refused.",
                fields,
                None,
            );
        }
    }

    /// A request that belongs to no accepted announcement.
    fn not_announced(&self, mut state: MutexGuard<'_, State>, pid: Option<u32>) {
        if state.arrived(|waiting| waiting.is_none()).is_some() {
            return self.settle(state);
        }
        drop(state);
        self.refused(pid, Refusal::NotAnnounced.into());
    }

    /// Watches over the dump that begins now and has this much of its limit left. A process that has crashed is lost anyway, so
    /// the limit ends it before one that would live on. Each further one has the whole limit: the wait for the turn is over.
    fn watch(&self, state: &State, left: Duration) -> io::Result<Watch> {
        let mut waiting: Vec<_> = state.waiting().collect();
        waiting.sort_by_key(|waiting| waiting.announcement.trigger != Trigger::CrashHandler);
        let mut askers: Vec<Asker> = Vec::new();
        for Waiting { asker, .. } in waiting {
            let is_known = |known: &Asker| known.process.pid() == asker.process.pid();
            if asker.process.is_running().unwrap_or(true) && !askers.iter().any(is_known) {
                askers.push(asker.clone());
            }
        }
        let processes = askers.iter().map(|asker| asker.process.clone()).collect();
        let (voice, limit) = (self.voice.clone(), self.limit);
        Watch::start(processes, left, limit, move |place, left| {
            let mut fields = askers[place].fields();
            fields["limitMs"] = (limit.as_millis() as u64).into();
            fields["leftMs"] = (left.as_millis() as u64).into();
            voice.log(
                Level::Warn,
                "crash.dumpTimeout",
                "A process was ended because a dump took too long.",
                fields,
                None,
            );
        })
    }

    fn begin(&self) -> io::Result<(File, PathBuf)> {
        let mut state = self.lock();
        // The oldest one, as a rule: the server reads the messages in the order in which they came.
        let Some(first) = state.waiting().next() else {
            self.not_announced(state, None);
            return Err(io::Error::other("no announcement was accepted"));
        };
        let begun = Instant::now();
        let turn = match self.crashes.turns.urgent(self.turn_limit) {
            Ok(turn) => turn,
            Err(no_turn) => {
                let failure = if no_turn == NoTurn::LeftBehind {
                    held_by_one_left_behind()
                } else {
                    Failure {
                        call: "MiniDumpWriteDump",
                        os_error: ERROR_TIMEOUT,
                        detail: format!(
                            "the dump of a process that hangs did not give way within {} ms",
                            self.turn_limit.as_millis()
                        ),
                    }
                };
                let error = io::Error::other(failure.to_string());
                self.one_failed(state, None, failure);
                return Err(error);
            }
        };
        let left = self.limit.saturating_sub(begun.elapsed());
        let (time, pid) = (first.announcement.request_time, first.announcement.pid);
        let files = &self.crashes.files;
        let started = files
            .create(&first.asker.instance, time, pid)
            .and_then(|(file, part)| match self.watch(&state, left) {
                Ok(watch) => Ok((file, part, watch)),
                Err(error) => {
                    drop(file);
                    let _ = fs::remove_file(part);
                    Err(("CreateThread", error))
                }
            });
        match started {
            Ok((file, part, watch)) => {
                state.dump = Some(Dump {
                    part: part.clone(),
                    begun,
                    watch,
                    turn,
                });
                Ok((file, part))
            }
            Err((call, error)) => {
                self.one_failed(state, None, Failure::new(call, &error));
                Err(error)
            }
        }
    }

    fn end(&self, result: Result<MinidumpBinary, minidumper::Error>) {
        let mut state = self.lock();
        let Some(Dump {
            part,
            begun,
            watch,
            turn,
        }) = state.dump.take()
        else {
            return;
        };
        let ended = watch.ended();
        drop((watch, turn));
        let mut read = result.map_err(|error| Failure::of_a_dump(&error)).and_then(
            |MinidumpBinary { mut file, .. }| {
                file.sync_all()
                    .map_err(|error| Failure::new("FlushFileBuffers", &error))?;
                read_dump(&mut file).map_err(|error| Failure::new("read_dump", &error))
            },
        );
        // Windows calls the dump of a process that ends in the middle of it a success, and it can be read.
        if ended.is_some() && read.as_ref().map_or(ended, |facts| facts.pid) == ended {
            read = Err(Failure {
                call: "MiniDumpWriteDump",
                os_error: ERROR_TIMEOUT,
                detail: format!(
                    "the process was ended because its dump took more than {} ms",
                    self.limit.as_millis()
                ),
            });
        }
        let facts = match read {
            Ok(facts) => facts,
            Err(failure) => {
                let _ = fs::remove_file(part);
                return self.one_failed(state, ended, failure);
            }
        };
        let is_shown = |waiting: Option<&Waiting>| waiting.is_some_and(|w| w.is_shown_by(&facts));
        let Some(owner) = state.arrived(is_shown).and_then(|owner| owner.waiting) else {
            // All that waited wait on: their own requests are still to come.
            let _ = fs::remove_file(part);
            return self.not_announced(state, facts.pid);
        };
        self.settle(state);
        let publish = || {
            let files = &self.crashes.files;
            let Announcement {
                request_time, pid, ..
            } = owner.announcement;
            let name = files.publish(&part, &owner.asker.instance, request_time, pid)?;
            self.log_dump(&owner, &name, facts.bytes, begun);
            Ok(name)
        };
        let requests = &owner.asker.requests;
        let failure = match requests.written(&owner.announcement, facts.bytes, publish) {
            Some(Ok(_)) => return self.record_without_an_end(&owner.asker),
            Some(Err(error)) => Failure::new("MoveFileExW", &error),
            None => Failure {
                call: "publish",
                os_error: ERROR_TIMEOUT,
                detail: "the process ended too long ago".into(),
            },
        };
        self.failed(&owner, Outcome::Failed, failure.but_stays(&part));
    }

    /// The dump of one of the requests failed, and minidumper does not say which one it was. It is known when there was only
    /// one, or when the limit `ended` its process.
    fn one_failed(
        &self,
        mut state: MutexGuard<'_, State>,
        ended: Option<u32>,
        mut failure: Failure,
    ) {
        let is_alone = state.expected.len() == 1;
        let owner = state.arrived(|waiting| {
            is_alone || ended.is_some() && ended == waiting.map(|w| w.announcement.pid)
        });
        if let Some(owner) = owner.and_then(|owner| owner.waiting) {
            self.settle(state);
            let outcome = |failure| owner.asker.without_a_dump(ended, failure);
            return self.failed(&owner, outcome, failure);
        }
        let waiting: Vec<_> = state.waiting().map(|w| w.asker.fields()).collect();
        let fields = json!({"waiting": waiting});
        say_failed("unknown", fields, &failure, &self.say());
        failure.detail += &format!(", for one of {} requests", state.expected.len());
        for Waiting {
            asker,
            announcement,
        } in state.waiting()
        {
            let outcome = asker.without_a_dump(ended, failure.clone());
            asker.requests.suspect(announcement, outcome);
        }
        state.failed = state.expected.len().min(state.failed + 1);
        self.settle(state);
    }

    fn log_dump(&self, owner: &Waiting, name: &str, bytes: u64, begun: Instant) {
        let mut fields = owner.fields();
        fields["processStartTime"] = owner.asker.process.process_start_time().into();
        say_written(fields, name, bytes, begun, &self.say());
    }

    fn failed(&self, owner: &Waiting, outcome: impl FnOnce(Failure) -> Outcome, failure: Failure) {
        let asker = &owner.asker;
        say_failed(&asker.role, owner.fields(), &failure, &self.say());
        // After its line, because the end of the process waits for this and has a line as well.
        asker.requests.finish(&owner.announcement, outcome(failure));
        self.record_without_an_end(asker);
    }

    fn say(&self) -> impl Fn(Level, &str, &str, Value, Option<&str>) {
        |level, evt, msg, fields, code| self.voice.log(level, evt, msg, fields, code)
    }

    /// The record of a child is written when its end is known. Nobody waits for the end of another process, so each of its
    /// requests gets its record when the server is done with it.
    fn record_without_an_end(&self, asker: &Asker) {
        if asker.is_child {
            return;
        }
        let who = Who {
            role: asker.role.clone(),
            instance: asker.instance.clone(),
            pid: asker.process.pid(),
            process_start_time: Some(asker.process.process_start_time()),
        };
        let say: Say<'_> = &self.say();
        for request in asker.requests.done() {
            let wanted = Some((&request).into());
            self.crashes.record(&who, wanted, None, &[], say);
        }
        self.crashes.let_go(who.pid, say);
    }
}

/// The end that minidumper calls. Its server takes the handler for itself, and the next server needs the same service.
pub struct Handler(pub Arc<Service>);

impl ServerHandler for Handler {
    fn create_minidump_file(&self) -> io::Result<(File, PathBuf)> {
        self.0.begin()
    }

    fn on_minidump_created(&self, result: Result<MinidumpBinary, minidumper::Error>) -> LoopAction {
        self.0.end(result);
        LoopAction::Continue
    }

    fn on_message(&self, kind: u32, buffer: Vec<u8>) {
        self.0.announced(kind, &buffer);
    }
}

#[cfg(test)]
mod tests;
