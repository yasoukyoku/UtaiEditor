// SPDX-License-Identifier: GPL-3.0-or-later
//! Watches a child by its heartbeats, and writes down when it hangs and what its dump shows (docs/dev/guardian.md).
//! `utai_supervise::Watch` decides whether it hangs, and [`after_dump`] what follows.
use crate::{
    crash::{Hang, HangDump, Holding, Outside, Say},
    plan::Entry,
    restart::Restart,
    runtime::{Record, State},
};
use serde_json::{Value, json};
use std::{mem, sync::PoisonError, time::Duration};
use utai_crash_format::PANIC_DUMPS_MAX;
use utai_log::Level;
use utai_protocol::{
    constants::{HEARTBEAT_TIMEOUT_MS, WORKER_HEARTBEAT_TIMEOUT_MS},
    types::{Heartbeat, Role},
};
use utai_supervise::{Beat, LATE, Stopped, Verdict, Watch};

/// The shortest limit of a silence. A healthy child beats every second and its silence is counted in looks about half a
/// second apart, so with a shorter limit a child that is well could be found to hang.
pub const SHORTEST_LIMIT_MS: u64 = 3000;

/// How long the loader of Windows may have a child before any code of it runs. A disk that is busy or has to start up gives
/// the program and its libraries within some tens of seconds. After two minutes something else is wrong, or nobody sits in
/// front of the screen any more.
const LOADING_LIMIT: Duration = Duration::from_secs(120);
/// After this long the log names a child that is still being loaded. The user waits too long by then.
const SLOW_LOADING: Duration = Duration::from_secs(10);

/// How long a child of this entry may take until it is ready, from its first line on. A short `readyTimeoutMs` lets the next
/// child start early, but gives no verdict in the first seconds.
fn limit_of_the_start(entry: &Entry) -> Duration {
    Duration::from_millis(entry.ready_timeout_ms.max(SHORTEST_LIMIT_MS))
}

/// The watch of a child of this entry from its first line on until it is ready.
fn watch_of_the_start(entry: &Entry) -> Watch {
    let limit = limit_of_the_start(entry);
    // The start of a shell waits for the disk and for the processes of its web engine, which its own processor time does not
    // show. Any other child only has to connect.
    match entry.role.0.as_str() {
        Role::SHELL => Watch::with_fixed_start(limit),
        _ => Watch::new(limit),
    }
}

/// How long a child of this entry may be silent once it is ready.
fn limit(entry: &Entry) -> Duration {
    let of_the_role = match entry.role.0.as_str() {
        "worker" => WORKER_HEARTBEAT_TIMEOUT_MS,
        _ => HEARTBEAT_TIMEOUT_MS,
    };
    Duration::from_millis(entry.heartbeat_timeout_ms.unwrap_or(of_the_role))
}

/// What a heartbeat says. Both times of an announcement and the frequency are those of the sender, so the clocks of two
/// processes are never compared.
pub fn beat(heartbeat: &Heartbeat, frequency: i64) -> Beat {
    let busy = heartbeat
        .busy
        .as_ref()
        .and_then(|busy| between(heartbeat.sent_qpc, busy.until_qpc, frequency));
    Beat { busy }
}

/// The time between two moments of one clock, or `None` if its frequency is 0.
pub fn between(first: i64, second: i64, frequency: i64) -> Option<Duration> {
    let ticks = i128::from(second) - i128::from(first);
    let nanos = (ticks * 1_000_000_000).checked_div(i128::from(frequency))?;
    Some(Duration::from_nanos(nanos.clamp(0, u64::MAX.into()) as u64))
}

/// What is known about a child when its dump is over.
#[derive(Clone, Copy, Debug)]
struct Facts {
    exited: bool,
    /// It has said goodbye.
    done: bool,
    /// The dump server has accepted a request of its crash handler: it is stuck in its own crash.
    crashed: bool,
    /// It has beaten since it was found to hang.
    beats: bool,
    /// At its limit the dump still waited for its file, or for its turn behind another dump, or a process that asked for
    /// its own dump stopped it. The child is not to blame then: a disk that has to start up is no hang.
    waited: bool,
    /// It may have another dump.
    dumps_left: bool,
    /// Its plan entry says `onFailure`, so a hang ends it.
    ends: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// The child ends or has ended.
    Nothing,
    /// The guardian ends it, as soon as no dump of its own is written any more.
    End,
    /// It works again. The watch says so when it takes the beat.
    Recovered,
    /// It is watched for a whole limit once more, and then it gets another dump.
    Again,
    /// It stays reported until it beats.
    Wait,
}

/// The first line that fits counts.
fn after_dump(facts: Facts) -> Next {
    if facts.exited || facts.done {
        Next::Nothing
    } else if facts.crashed {
        // In every role: it has crashed, so whatever keeps a process of its role from being ended for a hang does not count.
        Next::End
    } else if facts.beats {
        Next::Recovered
    } else if facts.waited && facts.dumps_left {
        Next::Again
    } else if facts.ends {
        Next::End
    } else {
        Next::Wait
    }
}

/// The watch of one child that has a link to the guardian.
pub struct Watched {
    watch: Watch,
    /// The limit of its silence: that of its loader, then that of its start until it is ready.
    limit: Duration,
    /// The loader of Windows still had it at the last look.
    loads: bool,
    /// The log has said that this takes long.
    named: bool,
    ready: bool,
    /// The dump that is being written.
    dump: Option<HangDump>,
    /// Whether the thread of its newest dump is still in the call that writes it, also once that dump was left to its thread.
    holding: Option<Holding>,
    /// How many dumps it had.
    dumps: u32,
    /// A hang ends it: its plan entry says `onFailure`.
    ends: bool,
    /// The guardian is to end it, for a hang or because it is stuck in its own crash.
    end: bool,
    /// After a debugger or a suspension that kept the loop from ending it: what is left of the time in which it can beat
    /// before it is ended.
    grace: Option<Duration>,
}

impl Watched {
    pub fn new(entry: &Entry) -> Self {
        // Never less than the child has once it runs.
        let limit = LOADING_LIMIT.max(limit_of_the_start(entry));
        Self {
            // What the loader computes says nothing.
            watch: Watch::with_fixed_start(limit),
            limit,
            loads: true,
            named: false,
            ready: false,
            dump: None,
            holding: None,
            dumps: 0,
            ends: entry.restart == Restart::OnFailure,
            end: false,
            grace: None,
        }
    }

    /// Whether the loader of Windows still had it at the last look.
    pub fn is_loading(&self) -> bool {
        self.loads
    }

    /// Whether the guardian is to end the process. The loop does so once no dump of it is written any more (`docs/dev/guardian.md`).
    pub fn wants_end(&self) -> bool {
        self.end
    }

    /// Whether a dump of its own holds it: the thread of its newest dump is still in the call that writes it.
    pub fn is_held_by_its_dump(&self) -> bool {
        self.holding.as_ref().is_some_and(Holding::holds)
    }

    /// Whether the loop, which wants to end it, may do so now. `stopped` is what keeps it from running, and `elapsed` the
    /// time since the look before. A debugger, or a suspension that is not that of a dump of its own, keeps it from its
    /// end; once that is over, it has half its limit to beat, as the watch gives it. A dump of its own that holds it is no
    /// reason to wait: its end lets that dump return.
    pub fn may_end(&mut self, stopped: Option<Stopped>, elapsed: Duration) -> bool {
        let held = match stopped {
            Some(Stopped::Debugger) => true,
            Some(Stopped::Suspended) => !self.is_held_by_its_dump(),
            None => false,
        };
        if held {
            self.grace = Some(self.limit / 2);
            return false;
        }
        let Some(left) = &mut self.grace else {
            return true;
        };
        // As for every silence, only time in which the loop itself ran counts.
        if elapsed <= LATE {
            *left = left.saturating_sub(elapsed);
        }
        if !left.is_zero() {
            return false;
        }
        self.grace = None;
        true
    }

    /// Its own code runs now, so the time in which it has to become ready begins.
    fn begins_to_run(&mut self, record: &Record, say: Say<'_>) {
        self.loads = false;
        self.limit = limit_of_the_start(&record.entry);
        let mut loading = mem::replace(&mut self.watch, watch_of_the_start(&record.entry));
        if let Verdict::Recovered { silent } = loading.connected(self.limit) {
            recovered(record, silent, "The child runs after all.", say);
        }
    }

    /// Says once that the loader takes long, and what the process has done meanwhile.
    fn name_loading(&mut self, record: &Record, cpu: Option<Duration>, say: Say<'_>) {
        let elapsed = self.watch.longest();
        let is_slow = self.loads && elapsed >= SLOW_LOADING;
        // One that has just ended gives no answer.
        if self.named || !is_slow || record.process.is_loading() != Ok(true) {
            return;
        }
        self.named = true;
        let mut fields = with(record.fields(), json!({"elapsedMs": millis(elapsed)}));
        if let Some(cpu) = cpu {
            fields["cpuMs"] = millis(cpu);
        }
        if let Ok(bytes) = record.process.private_bytes() {
            fields["privateBytes"] = bytes.into();
        }
        let msg = "Windows still loads the program of the child, so none of its code has run yet.";
        say(Level::Warn, "proc.loading", msg, fields, None);
    }

    /// One look at the child, `elapsed` after the one before. `stopped` says what keeps its process from running. The result
    /// is whether it hangs and should be dumped now.
    pub fn look(
        &mut self,
        record: &Record,
        elapsed: Duration,
        stopped: impl FnOnce() -> Option<Stopped>,
        say: Say<'_>,
    ) -> bool {
        let (beat, ready) = {
            let mut state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
            let State {
                ready, done, beat, ..
            } = &mut *state;
            // It has said goodbye, and nothing more has to come.
            if *done {
                return false;
            }
            (beat.take(), *ready)
        };
        // One of its threads can hold it in its own crash for ever while another one goes on beating.
        let has_crashed = record.requests.has_crashed();
        let beat = beat.filter(|_| !has_crashed);
        // A process that is just ending gives no answer, and that is no sign that it runs.
        if self.loads && (ready || record.process.is_loading() == Ok(false)) {
            self.begins_to_run(record, say);
        }
        if ready && !self.ready {
            self.ready = true;
            self.limit = limit(&record.entry);
            // Its readiness shows that it runs.
            if let Verdict::Recovered { silent } = self.watch.connected(self.limit) {
                recovered(record, silent, "The child is ready after all.", say);
            }
        }
        // Without an answer the process is judged by its silence alone, and later.
        let cpu = record.process.processor_time().ok();
        // A dump of its own that holds it, which was left to its thread, does not keep it from being judged again.
        let held_by_its_dump = self.is_held_by_its_dump();
        let stopped = || stopped().filter(|why| *why == Stopped::Debugger || !held_by_its_dump);
        let verdict = self.watch.step(elapsed, beat, cpu, stopped);
        self.name_loading(record, cpu, say);
        match verdict {
            Verdict::Fine => {}
            Verdict::Unwatched(why) => {
                let reason = match why {
                    Stopped::Debugger => "debugger",
                    Stopped::Suspended => "suspended",
                };
                say(
                    Level::Info,
                    "proc.unwatched",
                    "The child cannot run, so its silence says nothing.",
                    with(record.fields(), json!({"reason": reason})),
                    None,
                );
            }
            // An end that the loop has not heard of yet is no hang.
            Verdict::Hung { .. } if !record.process.is_running().unwrap_or(true) => {}
            Verdict::Hung { silent, cpu } => {
                // A process that is stuck in its own crash is ended in every role.
                let action = if has_crashed || self.ends {
                    "end"
                } else {
                    "report"
                };
                let mut fields = with(
                    record.fields(),
                    json!({"silentMs": millis(silent), "action": action}),
                );
                if let Some(cpu) = cpu {
                    fields["cpuMs"] = millis(cpu);
                }
                let msg = if self.ready {
                    "The child no longer sends heartbeats."
                } else if self.loads {
                    "Windows did not finish loading the program of the child in time."
                } else {
                    "The child did not become ready in time."
                };
                say(Level::Error, "proc.hang", msg, fields, None);
                // The dump of its crash shows more than another one could.
                let is_due = !has_crashed && self.dump.is_none() && self.dumps < PANIC_DUMPS_MAX;
                self.dumps += u32::from(is_due);
                // Without a dump nothing more is to be learned first.
                self.end |= !is_due && self.dump.is_none() && action == "end";
                return is_due;
            }
            Verdict::Recovered { silent } => {
                recovered(record, silent, "The child sends heartbeats again.", say);
            }
        }
        // It was found hanging before, and now it is stuck in its own crash: the watch says nothing new about this silence.
        self.end |= has_crashed && self.watch.is_hung() && self.dump.is_none();
        // It beats again before the loop has ended it. The beats of one that has crashed do not count.
        self.end &= self.watch.is_hung() || has_crashed;
        if !self.end {
            self.grace = None;
        }
        false
    }

    /// Takes the dump that was begun after a look.
    pub fn dump(&mut self, dump: HangDump) {
        // A thread that was left to itself may still hold it, and no other dump can be written while it does.
        if !self.is_held_by_its_dump() {
            self.holding = Some(dump.holding());
        }
        self.dump = Some(dump);
    }

    pub fn is_being_dumped(&self) -> bool {
        self.dump.is_some()
    }

    /// Whether a clone of it for a dump can be there: also one that was left to its thread can still have it.
    pub fn may_be_cloned(&self) -> bool {
        self.is_being_dumped() || self.is_held_by_its_dump()
    }

    /// One look at its dump, `elapsed` after the one before. Once the dump is over this gives what became of it.
    pub fn dumped(
        &mut self,
        record: &Record,
        elapsed: Duration,
        outside: &Outside,
        say: Say<'_>,
    ) -> Option<Hang> {
        let dump = self.dump.as_mut()?;
        let hang = outside.look(dump, record, elapsed, say)?;
        let waited = dump.waited_for_its_file() || dump.never_began() || dump.gave_way();
        self.dump = None;
        let has_crashed = record.requests.has_crashed();
        let state = record.state.lock().unwrap_or_else(PoisonError::into_inner);
        let facts = Facts {
            exited: !record.process.is_running().unwrap_or(true),
            done: state.done,
            crashed: has_crashed,
            beats: !self.watch.is_hung() || state.beat.is_some() && !has_crashed,
            waited,
            dumps_left: self.dumps < PANIC_DUMPS_MAX,
            ends: self.ends,
        };
        drop(state);
        match after_dump(facts) {
            Next::Again => self.watch.restart_silence(),
            Next::End => self.end = true,
            Next::Nothing | Next::Recovered | Next::Wait => {}
        }
        Some(hang)
    }

    pub fn longest_silence(&self) -> Value {
        millis(self.watch.longest())
    }
}

/// A child that was reported to hang has shown that it runs. `silent` is its whole silence.
fn recovered(record: &Record, silent: Duration, msg: &str, say: Say<'_>) {
    let fields = with(record.fields(), json!({"silentMs": millis(silent)}));
    say(Level::Info, "proc.recovered", msg, fields, None);
}

fn millis(time: Duration) -> Value {
    (time.as_millis() as u64).into()
}

fn with(mut fields: Value, more: Value) -> Value {
    if let (Some(fields), Value::Object(more)) = (fields.as_object_mut(), more) {
        fields.extend(more);
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::{
        Crashes,
        tests::{Folder, suspended_child, whole_dump},
    };
    use std::{
        fs::{self, File},
        io::Write,
        sync::{
            Arc, Mutex,
            atomic::{AtomicU32, Ordering::Relaxed},
            mpsc::{self, Receiver},
        },
        time::Instant,
    };
    use utai_crash::DUMP_WAIT_MS;
    use utai_crash_format::{Announcement, Trigger};
    use utai_protocol::types::Busy;
    use utai_supervise::{Child, DumpError, DumpKind, DumpSource, Job, Process, Suspended};

    const LOOK: Duration = Duration::from_millis(500);

    /// What keeps its process from running, as the loop asks it. `waits`: it has not run yet, and stands for one that waits for
    /// the disk. Nobody holds the threads of such a process, so this does not say so either.
    fn stopped(record: &Record, waits: bool) -> impl FnOnce() -> Option<Stopped> + '_ {
        move || match waits {
            true => None,
            false => record.process.stopped().ok().flatten(),
        }
    }

    /// A child that does nothing, and the watch of it. What it would tell stands in its record.
    struct Bench {
        /// As long as it is here the process has not run.
        suspended: Option<Suspended>,
        _job: Job,
        _child: Child,
        record: Record,
        watched: Watched,
        // Dropped after the job, whose process works in it and has its output open.
        folder: Folder,
    }
    impl Bench {
        /// `more` are fields of its plan entry.
        fn new(more: Value) -> Self {
            let mut bench = Self::before_it_runs(more);
            bench.let_run();
            bench
        }
        fn before_it_runs(more: Value) -> Self {
            let folder = Folder::new();
            let job = Job::new().unwrap();
            let (child, suspended) = suspended_child(&job, &folder, "idle");
            let entry = json!({"role": "core", "instance": "idle", "exe": "idle.exe", "readyTimeoutMs": 3000});
            let entry: Entry = serde_json::from_value(with(entry, more)).unwrap();
            Self {
                suspended: Some(suspended),
                watched: Watched::new(&entry),
                record: Record::new(entry, child.process.clone(), None),
                _child: child,
                _job: job,
                folder,
            }
        }
        /// Returns once its own code runs.
        fn let_run(&mut self) {
            self.suspended.take().unwrap().run().unwrap();
            let deadline = Instant::now() + Duration::from_secs(60);
            while self.record.process.is_loading().unwrap() {
                assert!(Instant::now() < deadline, "the child is not loaded");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        /// Looks until something is said, for `seconds` at most, and gives the time that this took and what was said.
        fn look(&mut self, seconds: u64) -> Option<(f64, Value)> {
            for look in 1..=seconds * 2 {
                let before = self.folder.own_lines().len();
                let say = self.folder.say();
                let stopped = stopped(&self.record, self.suspended.is_some());
                self.watched.look(&self.record, LOOK, stopped, &say);
                if let Some(line) = self.folder.own_lines().get(before) {
                    let line = json!({"lvl": line["lvl"], "evt": line["evt"], "f": line["f"]});
                    return Some((look as f64 / 2.0, line));
                }
            }
            None
        }
        fn tell(&self, change: impl FnOnce(&mut State)) {
            change(&mut self.record.state.lock().unwrap());
        }
        /// A line about the child. Its processor time is not known, so it is left out.
        fn line(&self, level: &str, evt: &str, more: Value) -> Value {
            json!({"lvl": level, "evt": evt, "f": with(self.record.fields(), more)})
        }
    }
    #[test]
    fn only_the_loader_and_the_start_of_a_shell_hang_at_their_limit_although_they_computed_a_little()
     {
        let entry = |role: &str| -> Entry {
            let entry =
                json!({"role": role, "instance": "x", "exe": "x.exe", "readyTimeoutMs": 3000});
            serde_json::from_value(entry).unwrap()
        };
        let loader = Watched::new(&entry("core")).watch;
        for (what, mut watch, seconds, hangs) in [
            ("the loader", loader, 120, true),
            ("a shell", watch_of_the_start(&entry("shell")), 3, true),
            ("core", watch_of_the_start(&entry("core")), 3, false),
        ] {
            // A tenth of the time, up to the limit. The first look only begins to count.
            let hung = (1..=2 * seconds + 1).any(|look| {
                let cpu = Some(look * LOOK / 10);
                let verdict = watch.step(LOOK, None, cpu, || None);
                matches!(verdict, Verdict::Hung { .. })
            });
            assert_eq!(hung, hangs, "{what}");
        }
    }

    #[test]
    fn a_child_that_is_ready_is_loaded_whatever_its_loader_says() {
        let mut bench = Bench::before_it_runs(json!({}));
        assert_eq!(bench.look(1), None);
        assert!(bench.watched.is_loading());
        bench.tell(|state| state.ready = true);
        assert_eq!(bench.look(1), None);
        assert!(!bench.watched.is_loading());
    }

    /// How the looks of [`Bench::run`] go.
    #[derive(Clone, Copy, Default)]
    struct How<'a> {
        /// A dump is over without its limit, so each look waits for it.
        finishes: bool,
        /// The child beats before each look.
        beating: bool,
        /// Said by the writer when it begins. Then the looks wait for it, and each one takes a little real time, so that
        /// the writer is inside its call when its limit is over.
        begun: Option<&'a Receiver<()>>,
    }
    impl Bench {
        /// Looks for `seconds`, also after the dumps that `outside` writes, and gives the events that were logged meanwhile.
        fn run(&mut self, seconds: u64, outside: &Outside, how: How<'_>) -> Vec<String> {
            let before = self.folder.own_lines().len();
            let say = self.folder.say();
            let looks_of_a_dump = u128::from(DUMP_WAIT_MS) / LOOK.as_millis();
            let mut looks = 0;
            let mut started = false;
            for _ in 0..seconds * 2 {
                if how.beating {
                    self.tell(|state| state.beat = Some(Beat::default()));
                }
                if let Some(begun) = how.begun
                    && self.watched.is_being_dumped()
                {
                    if std::mem::take(&mut started) {
                        let long = Duration::from_secs(60);
                        begun.recv_timeout(long).expect("the dump did not begin");
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                if how.finishes {
                    self.until_dumped(outside, &say);
                }
                self.watched.dumped(&self.record, LOOK, outside, &say);
                looks = if self.watched.is_being_dumped() {
                    looks + 1
                } else {
                    0
                };
                // It was stopped at its limit, and ends however late its threads run.
                if how.begun.is_some() && looks >= looks_of_a_dump {
                    self.until_dumped(outside, &say);
                }
                let stopped = stopped(&self.record, self.suspended.is_some());
                if self.watched.look(&self.record, LOOK, stopped, &say) {
                    self.watched.dump(outside.start(&self.record, || {}));
                    started = true;
                }
            }
            let lines = self.folder.own_lines().into_iter().skip(before);
            lines
                .map(|line| line["evt"].as_str().unwrap().into())
                .collect()
        }
        /// Waits for the end of the dump, in real time only.
        fn until_dumped(&mut self, outside: &Outside, say: Say<'_>) {
            let deadline = Instant::now() + Duration::from_secs(60);
            while self.watched.is_being_dumped() {
                assert!(Instant::now() < deadline, "the dump goes on");
                self.watched
                    .dumped(&self.record, Duration::ZERO, outside, say);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn outside(
            &self,
            write: impl Fn(
                &Process,
                &File,
                DumpKind,
                &dyn Fn() -> bool,
            ) -> Result<DumpSource, DumpError>
            + Send
            + Sync
            + 'static,
        ) -> Outside {
            let crashes = Arc::new(Crashes::new(self.folder.path.join("crash"), true));
            self.outside_with(crashes, write)
        }
        fn outside_with(
            &self,
            crashes: Arc<Crashes>,
            write: impl Fn(
                &Process,
                &File,
                DumpKind,
                &dyn Fn() -> bool,
            ) -> Result<DumpSource, DumpError>
            + Send
            + Sync
            + 'static,
        ) -> Outside {
            let limit = Duration::from_millis(DUMP_WAIT_MS.into());
            Outside::new(crashes, Arc::new(write), limit)
        }
    }
    const FINISHES: How<'static> = How {
        finishes: true,
        beating: false,
        begun: None,
    };
    fn count(events: &[String], event: &str) -> usize {
        events.iter().filter(|seen| *seen == event).count()
    }

    #[test]
    fn what_follows_a_dump_is_the_first_answer_that_fits() {
        let all = Facts {
            exited: true,
            done: true,
            crashed: true,
            beats: true,
            waited: true,
            dumps_left: true,
            ends: true,
        };
        let alive = Facts {
            exited: false,
            done: false,
            ..all
        };
        // Neither crashed nor beating.
        let silent = Facts {
            crashed: false,
            beats: false,
            ..alive
        };
        let computes = Facts {
            waited: false,
            ..silent
        };
        let never = |facts| Facts {
            ends: false,
            ..facts
        };
        let rows = [
            (all, Next::Nothing),
            (
                Facts {
                    exited: false,
                    ..all
                },
                Next::Nothing,
            ),
            (Facts { done: false, ..all }, Next::Nothing),
            // Stuck in its own crash: also under `never`, and although it beats and dumps are left.
            (alive, Next::End),
            (never(alive), Next::End),
            // Its crash stopped the dump.
            (
                never(Facts {
                    crashed: true,
                    ..silent
                }),
                Next::End,
            ),
            (
                Facts {
                    crashed: false,
                    ..alive
                },
                Next::Recovered,
            ),
            (silent, Next::Again),
            (never(silent), Next::Again),
            // Another limit would end in a hang without a dump.
            (
                Facts {
                    dumps_left: false,
                    ..silent
                },
                Next::End,
            ),
            (
                never(Facts {
                    dumps_left: false,
                    ..silent
                }),
                Next::Wait,
            ),
            // It computes, and the dump with it.
            (computes, Next::End),
            (never(computes), Next::Wait),
        ];
        for (facts, next) in rows {
            assert_eq!(after_dump(facts), next, "{facts:?}");
        }
    }

    #[test]
    fn a_hang_has_a_dump_and_a_process_has_four_at_most() {
        let mut bench = Bench::new(json!({}));
        let outside = bench.outside(|process, mut file, _, _| {
            file.write_all(&whole_dump(process.pid())).unwrap();
            Ok(DumpSource::Snapshot)
        });
        for round in 0..5 {
            let events = bench.run(6, &outside, FINISHES);
            let dumps = if round < PANIC_DUMPS_MAX { 1 } else { 0 };
            assert_eq!(count(&events, "proc.hang"), 1, "{events:?}");
            assert_eq!(count(&events, "crash.dumpWritten"), dumps, "{events:?}");
            bench.tell(|state| state.beat = Some(Beat::default()));
            assert_eq!(bench.run(1, &outside, FINISHES), ["proc.recovered"]);
        }
        let files = fs::read_dir(bench.folder.path.join("crash")).unwrap();
        assert_eq!(files.count(), PANIC_DUMPS_MAX as usize);
    }

    #[test]
    fn a_process_in_its_crash_has_no_beat_and_no_other_dump() {
        let mut bench = Bench::new(json!({}));
        let outside = bench.outside(|_, _, _, _| panic!("there was a dump"));
        let start = bench.record.process.process_start_time().parse().unwrap();
        let pid = bench.record.process.pid();
        let crash = |trigger| Announcement {
            trigger,
            pid,
            thread_id: 1,
            process_start_time: start,
            request_time: 1,
            exception_code: 0xC000_0005,
        };
        // A panic is no crash.
        let requests = bench.record.requests.clone();
        let beating = How {
            beating: true,
            ..FINISHES
        };
        requests
            .accept(crash(Trigger::PanicHook), "a panic".into())
            .unwrap();
        assert_eq!(bench.run(20, &outside, beating), [""; 0]);
        assert!(!bench.watched.wants_end());
        requests
            .accept(crash(Trigger::CrashHandler), String::new())
            .unwrap();
        assert_eq!(bench.run(6, &outside, beating), ["proc.hang"]);
        // Its plan entry says `never`, and still it is to be ended.
        let lines = bench.folder.own_lines();
        let hang = lines
            .iter()
            .find(|line| line["evt"] == "proc.hang")
            .unwrap();
        assert_eq!(hang["f"]["action"], "end");
        assert!(bench.watched.wants_end());
    }

    #[test]
    fn a_child_has_half_its_limit_to_beat_once_a_debugger_has_let_it_go() {
        let entry = json!({"role": "core", "instance": "one", "exe": "one.exe"});
        let mut watched = Watched::new(&serde_json::from_value(entry).unwrap());
        assert!(watched.may_end(None, LOOK));
        for _ in 0..2 {
            assert!(!watched.may_end(Some(Stopped::Debugger), LOOK));
            // The loop did not run meanwhile.
            assert!(!watched.may_end(None, LATE + LOOK));
            let mut looks = 1;
            while !watched.may_end(None, LOOK) {
                looks += 1;
            }
            assert_eq!(LOOK * looks, watched.limit / 2);
        }
    }

    #[test]
    fn a_hang_ends_the_child_after_its_dump_only_under_on_failure() {
        for (restart, action, ends) in [("never", "report", false), ("onFailure", "end", true)] {
            let mut bench = Bench::new(json!({"restart": restart}));
            let outside = bench.outside(|process, mut file, _, _| {
                file.write_all(&whole_dump(process.pid())).unwrap();
                Ok(DumpSource::Snapshot)
            });
            let events = bench.run(6, &outside, FINISHES);
            assert_eq!(count(&events, "crash.dumpWritten"), 1, "{events:?}");
            let lines = bench.folder.own_lines();
            let hang = lines
                .iter()
                .find(|line| line["evt"] == "proc.hang")
                .unwrap();
            assert_eq!(hang["f"]["action"], action, "{restart}");
            assert_eq!(bench.watched.wants_end(), ends, "{restart}");
            // It beats again before the loop has ended it: then it is not ended.
            bench.tell(|state| state.beat = Some(Beat::default()));
            assert_eq!(bench.run(1, &outside, FINISHES), ["proc.recovered"]);
            assert!(!bench.watched.wants_end(), "{restart}");
        }
    }

    /// A writer whose file is the pipe after the first `whole` dumps, which are whole. It tells `begins` when it writes into
    /// the pipe. If nobody reads that, the writer waits, as for a disk that does not answer.
    fn waits_for_its_file(
        whole: u32,
        begins: mpsc::Sender<()>,
        pipe: std::io::PipeWriter,
    ) -> impl Fn(&Process, &File, DumpKind, &dyn Fn() -> bool) -> Result<DumpSource, DumpError>
    {
        let (begins, pipe) = (Mutex::new(begins), Mutex::new(pipe));
        let calls = AtomicU32::new(0);
        move |process: &Process, mut file: &File, _: DumpKind, _: &dyn Fn() -> bool| {
            if calls.fetch_add(1, Relaxed) < whole {
                file.write_all(&whole_dump(process.pid())).unwrap();
                return Ok(DumpSource::Snapshot);
            }
            begins.lock().unwrap().send(()).unwrap();
            let written = pipe.lock().unwrap().write_all(&[0; 1 << 20]);
            Err(utai_supervise::Error {
                call: "WriteFile",
                os_error: written.unwrap_err().raw_os_error().unwrap() as u32,
                cleanup: vec![],
            }
            .into())
        }
    }

    #[test]
    fn a_dump_that_waits_for_its_file_gives_the_child_another_limit_while_dumps_are_left() {
        let mut bench = Bench::new(json!({}));
        let (begins, begun) = mpsc::channel();
        let (reader, pipe) = std::io::pipe().unwrap();
        let outside = bench.outside(waits_for_its_file(0, begins, pipe));
        let how = How {
            begun: Some(&begun),
            ..How::default()
        };
        let events = bench.run(120, &outside, how);
        let hangs = PANIC_DUMPS_MAX as usize;
        assert_eq!(count(&events, "proc.hang"), hangs, "{events:?}");
        assert_eq!(count(&events, "crash.dumpFailed"), hangs);
        drop(reader);

        // The dumps of the silences before count as well: after the last one there is no other limit.
        let mut bench = Bench::new(json!({}));
        let (begins, begun) = mpsc::channel();
        let (reader, pipe) = std::io::pipe().unwrap();
        let outside = bench.outside(waits_for_its_file(PANIC_DUMPS_MAX - 1, begins, pipe));
        for _ in 1..PANIC_DUMPS_MAX {
            let events = bench.run(6, &outside, FINISHES);
            let told = ["proc.hang", "crash.dumpWritten"].map(|event| count(&events, event));
            assert_eq!(told, [1, 1], "{events:?}");
            bench.tell(|state| state.beat = Some(Beat::default()));
            assert_eq!(bench.run(1, &outside, FINISHES), ["proc.recovered"]);
        }
        let how = How {
            begun: Some(&begun),
            ..How::default()
        };
        let events = bench.run(60, &outside, how);
        assert_eq!(count(&events, "proc.hang"), 1, "{events:?}");
        assert_eq!(count(&events, "crash.dumpFailed"), 1);
        drop(reader);

        // Neither is a dump that waits behind that of another process until its limit.
        let mut bench = Bench::new(json!({}));
        let crashes = Arc::new(Crashes::new(bench.folder.path.join("crash"), true));
        let turn = crashes.turns.urgent(Duration::ZERO).unwrap();
        let outside = bench.outside_with(crashes, |_, _, _, _| panic!("it had its turn"));
        let events = bench.run(120, &outside, How::default());
        assert_eq!(count(&events, "proc.hang"), hangs, "{events:?}");
        assert_eq!(count(&events, "crash.dumpFailed"), hangs);
        drop(turn);

        // A dump that computes is no reason to wait.
        let mut bench = Bench::new(json!({}));
        let (begins, begun) = mpsc::channel();
        let begins = Mutex::new(begins);
        let outside = bench.outside(move |_, _, _, is_stopped| {
            begins.lock().unwrap().send(()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(60);
            while !is_stopped() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(cancelled())
        });
        let how = How {
            begun: Some(&begun),
            ..How::default()
        };
        let events = bench.run(120, &outside, how);
        assert_eq!(count(&events, "proc.hang"), 1, "{events:?}");
        assert_eq!(count(&events, "crash.dumpFailed"), 1);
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

    #[test]
    fn a_dump_that_gives_way_to_that_of_a_process_that_asked_gives_the_child_another_limit() {
        let mut bench = Bench::new(json!({}));
        let crashes = Arc::new(Crashes::new(bench.folder.path.join("crash"), true));
        let turns = crashes.turns.clone();
        let outside = bench.outside_with(crashes, move |_, _, _, is_stopped| {
            // Another process asks for its own dump meanwhile, and has it at once.
            let turns = turns.clone();
            std::thread::spawn(move || drop(turns.urgent(Duration::from_secs(60))));
            let deadline = Instant::now() + Duration::from_secs(60);
            while !is_stopped() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(cancelled())
        });
        let events = bench.run(60, &outside, FINISHES);
        let hangs = PANIC_DUMPS_MAX as usize;
        assert_eq!(count(&events, "proc.hang"), hangs, "{events:?}");
        assert_eq!(count(&events, "crash.dumpFailed"), hangs);
    }

    /// Takes the processor time out of the fields, which must be there.
    fn without_cpu((at, mut line): (f64, Value)) -> (f64, Value) {
        let cpu = line["f"].as_object_mut().unwrap().remove("cpuMs");
        assert!(cpu.is_some_and(|cpu| cpu.is_u64()), "{line}");
        (at, line)
    }

    #[test]
    fn a_child_has_the_limit_of_its_start_and_then_that_of_its_role() {
        let mut bench = Bench::new(json!({}));
        // The first look only begins to count.
        let hung = json!({"silentMs": 3000, "action": "report"});
        assert_eq!(
            bench.look(60).map(without_cpu),
            Some((3.5, bench.line("error", "proc.hang", hung)))
        );
        assert_eq!(bench.look(60), None);

        // The handshake ends the hang without a beat, and the limit of the role begins.
        bench.tell(|state| state.ready = true);
        let (at, line) = bench.look(1).unwrap();
        assert_eq!((at, &line["evt"]), (0.5, &json!("proc.recovered")));
        assert_eq!(line["f"]["silentMs"], 63_000);
        let hung = json!({"silentMs": 10_000, "action": "report"});
        assert_eq!(
            bench.look(60).map(without_cpu),
            Some((10.0, bench.line("error", "proc.hang", hung)))
        );
        bench.tell(|state| state.beat = Some(Beat::default()));
        let recovered = json!({"silentMs": 10_000});
        let recovered = bench.line("info", "proc.recovered", recovered);
        assert_eq!(bench.look(60), Some((0.5, recovered)));
        assert_eq!(bench.watched.longest_silence(), 10_000);
    }

    #[test]
    fn a_short_limit_of_the_start_gives_no_verdict_in_the_first_seconds() {
        for ready_timeout_ms in [0, 100, 2999] {
            let mut bench = Bench::new(json!({"readyTimeoutMs": ready_timeout_ms}));
            let hung = json!({"silentMs": 3000, "action": "report"});
            let line = bench.line("error", "proc.hang", hung);
            assert_eq!(
                bench.look(60).map(without_cpu),
                Some((3.5, line)),
                "{ready_timeout_ms}"
            );
        }
    }

    #[test]
    fn a_child_that_has_not_run_yet_does_not_hang_and_then_has_the_whole_time_of_its_start() {
        let mut bench = Bench::before_it_runs(json!({}));
        let (at, line) = bench.look(60).unwrap();
        // The first look only begins to count.
        assert_eq!((at, &line["evt"]), (10.5, &json!("proc.loading")));
        assert_eq!(
            (&line["lvl"], &line["f"]["elapsedMs"]),
            (&json!("warn"), &json!(10_000))
        );
        assert_eq!(line["f"]["cpuMs"], 0);
        assert!(line["f"]["privateBytes"].as_u64().unwrap() > 0, "{line}");
        // It is said once.
        assert_eq!(bench.look(100), None);
        bench.let_run();
        let hung = json!({"silentMs": 3000, "action": "report"});
        let hung = bench.line("error", "proc.hang", hung);
        assert_eq!(bench.look(60).map(without_cpu), Some((3.5, hung)));

        // One that is ready in this time is well.
        let mut bench = Bench::before_it_runs(json!({}));
        bench.look(60).unwrap();
        bench.let_run();
        assert_eq!(bench.look(3), None);
        bench.tell(|state| state.ready = true);
        assert_eq!(bench.look(9), None);
        assert_eq!(bench.watched.longest_silence(), 8500);
    }

    #[test]
    fn a_child_that_never_runs_hangs_after_the_limit_of_its_loader() {
        let rows = [
            (json!({}), 120, false),
            (json!({"role": "audio", "restart": "onFailure"}), 120, true),
            (
                json!({"role": "report", "restart": "onFailure", "readyTimeoutMs": 10_000}),
                120,
                true,
            ),
            // Never less than it has once it runs.
            (
                json!({"role": "shell", "restart": "onFailure", "readyTimeoutMs": 300_000}),
                300,
                true,
            ),
        ];
        for (more, seconds, ends) in rows {
            let mut bench = Bench::before_it_runs(more.clone());
            let outside = bench.outside(|process, mut file, _, _| {
                file.write_all(&whole_dump(process.pid())).unwrap();
                Ok(DumpSource::Snapshot)
            });
            // The first look only begins to count, so one look is missing.
            assert_eq!(
                bench.run(seconds, &outside, FINISHES),
                ["proc.loading"],
                "{more}"
            );
            let events = bench.run(100, &outside, FINISHES);
            assert_eq!(events, ["proc.hang", "crash.dumpWritten"], "{more}");
            assert_eq!(bench.watched.wants_end(), ends, "{more}");
            // It runs before the loop has ended it. That is no hang any more, and its own time begins.
            bench.let_run();
            assert_eq!(
                bench.run(1, &outside, FINISHES),
                ["proc.recovered"],
                "{more}"
            );
            assert!(!bench.watched.wants_end(), "{more}");
        }
    }

    #[test]
    fn nothing_is_expected_after_the_end_of_the_session_or_of_the_process() {
        let mut bench = Bench::new(json!({}));
        bench.tell(|state| state.ready = true);
        assert_eq!(bench.look(9), None);
        bench.tell(|state| state.done = true);
        assert_eq!(bench.look(60), None);
        assert_eq!(bench.watched.longest_silence(), 8500);

        let mut bench = Bench::new(json!({}));
        bench.record.process.terminate(1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        assert!(bench.record.process.wait_until(deadline).unwrap());
        assert_eq!(bench.look(60), None);
    }

    #[test]
    fn each_role_has_its_limit_and_a_plan_can_give_another() {
        let of = |entry: Value| {
            let mut whole = json!({"instance": "one", "exe": "one.exe"});
            whole = with(whole, entry);
            limit(&serde_json::from_value(whole).unwrap()).as_secs()
        };
        for role in ["core", "audio", "shell", "test"] {
            assert_eq!(of(json!({"role": role})), 10, "{role}");
        }
        assert_eq!(of(json!({"role": "worker"})), 30);
        for role in ["core", "worker"] {
            let entry = json!({"role": role, "heartbeatTimeoutMs": 3000});
            assert_eq!(of(entry), 3, "{role}");
        }
    }

    #[test]
    fn an_announcement_has_the_length_that_the_clock_of_its_sender_gives() {
        let of = |sent_qpc, until_qpc, frequency| {
            let reason = "a long step".into();
            let busy = Some(Busy { reason, until_qpc });
            let heartbeat = Heartbeat {
                seq: 1,
                sent_qpc,
                busy,
            };
            beat(&heartbeat, frequency).busy
        };
        let ms = Duration::from_millis;
        assert_eq!(of(5_000, 5_000 + 25_000_000, 10_000_000), Some(ms(2500)));
        assert_eq!(of(5_000, 5_000 + 25_000_000, 1_000_000), Some(ms(25_000)));
        // It is over already, or it cannot be true.
        assert_eq!(of(5_000, 4_000, 10_000_000), Some(ms(0)));
        assert_eq!(of(5_000, 6_000, -1), Some(ms(0)));
        assert_eq!(of(5_000, 6_000, 0), None);
        assert_eq!(
            of(i64::MIN, i64::MAX, 1),
            Some(Duration::from_nanos(u64::MAX))
        );
        let plain = Heartbeat {
            seq: 1,
            sent_qpc: 5,
            busy: None,
        };
        assert_eq!(beat(&plain, 10_000_000), Beat::default());
    }
}
