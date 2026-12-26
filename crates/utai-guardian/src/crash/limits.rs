// SPDX-License-Identifier: GPL-3.0-or-later
//! What keeps the dump server from holding anything up: a limit for a dump, for the end of the server's thread and for the
//! lines in the log. And what is known about the times without a server.
use std::{
    io, mem,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use utai_protocol::constants::HANG_TERMINATED_EXIT;
use utai_supervise::Process;

/// An event that repeats is logged when it starts and then at most this often, with its count.
const REPORT_EVERY: Duration = Duration::from_secs(60);

/// A process that could not reach the server ends at most this long after it gave up. Its client tries for
/// `CONNECT_WAIT_MS`, and then Windows takes the process down.
const GIVES_UP_WITHIN: Duration = Duration::from_secs(1);

/// When there was no server.
#[derive(Default)]
pub struct Uptime(Mutex<Gap>);

/// The last time without a server.
#[derive(Default)]
struct Gap {
    begun: Option<Instant>,
    /// `None` while it lasts.
    over: Option<Instant>,
    /// A new server could not start, so the gap can last.
    blocked: bool,
}

impl Uptime {
    fn lock(&self) -> MutexGuard<'_, Gap> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn lost(&self, now: Instant) {
        *self.lock() = Gap {
            begun: Some(now),
            ..Gap::default()
        };
    }

    pub fn blocked(&self) {
        self.lock().blocked = true;
    }

    pub fn back(&self, now: Instant) {
        let mut gap = self.lock();
        gap.over = Some(now);
        gap.blocked = false;
    }

    pub fn is_blocked(&self) -> bool {
        self.lock().blocked
    }

    /// Whether a process that ended at this time could reach the server when it crashed.
    pub fn served(&self, end: Instant) -> bool {
        let gap = self.lock();
        let before = gap.begun.is_none_or(|begun| end < begun);
        let after = gap
            .over
            .is_some_and(|over| end.saturating_duration_since(over) > GIVES_UP_WITHIN);
        before || after
    }
}

/// Decides which occurrences of an event get a line.
#[derive(Default)]
pub struct Repeats {
    count: u64,
    logged: Option<Instant>,
}

impl Repeats {
    /// How often the event happened since its last line, if this occurrence gets one.
    pub fn next(&mut self, now: Instant) -> Option<u64> {
        self.count += 1;
        if self
            .logged
            .is_some_and(|logged| now.duration_since(logged) < REPORT_EVERY)
        {
            return None;
        }
        self.logged = Some(now);
        Some(mem::take(&mut self.count))
    }
}

/// Watches over one dump until it is dropped. Windows stops every thread of a process while it writes its dump, and
/// nothing can call that off. So a dump that takes longer than the limit ends with its process.
pub struct Watch {
    ended: Arc<Mutex<Option<u32>>>,
    _over: Sender<()>,
}

impl Watch {
    /// minidumper does not say whose dump it writes. The first process is ended after `first`. If that does not help within
    /// `step`, the next one is ended, and so on. `report` gets the place of each one that was ended, and the time that it had.
    pub fn start(
        processes: Vec<Arc<Process>>,
        first: Duration,
        step: Duration,
        report: impl Fn(usize, Duration) + Send + 'static,
    ) -> io::Result<Self> {
        let ended = Arc::new(Mutex::new(None));
        let (over, is_over) = mpsc::channel::<()>();
        thread::Builder::new().name("dump limit".into()).spawn({
            let ended = ended.clone();
            move || {
                for (place, process) in processes.iter().enumerate() {
                    let limit = if place == 0 { first } else { step };
                    if is_over.recv_timeout(limit) != Err(RecvTimeoutError::Timeout) {
                        return;
                    }
                    // Locked before the end of the process, because the end of its dump follows at once.
                    let mut ended = ended.lock().unwrap_or_else(PoisonError::into_inner);
                    // Failing means that the process ended by itself.
                    if process.terminate(HANG_TERMINATED_EXIT as u32).is_ok() {
                        *ended = Some(process.pid());
                        report(place, limit);
                    }
                }
            }
        })?;
        Ok(Self { ended, _over: over })
    }

    /// The pid of the last process that was ended because of its dump.
    pub fn ended(&self) -> Option<u32> {
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A thread that has only a limited time to end.
pub struct Worker {
    stop: Arc<AtomicBool>,
    running: Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// `work` has to end soon after its argument became true.
    pub fn start(name: &str, work: impl FnOnce(&AtomicBool) + Send + 'static) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let (alive, running) = mpsc::channel::<()>();
        let thread = thread::Builder::new().name(name.into()).spawn({
            let stop = stop.clone();
            move || {
                // Dropped when the thread ends, also by a panic.
                let _alive = alive;
                work(&stop);
            }
        })?;
        Ok(Self {
            stop,
            running,
            thread: Some(thread),
        })
    }

    /// Asks the thread to end and says whether it did within the limit. One that did not is left to itself.
    pub fn stop(&mut self, limit: Duration) -> bool {
        self.stop.store(true, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return true;
        };
        if self.running.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            return false;
        }
        let _ = thread.join();
        true
    }
}

/// Waits, but not after `stop` became true.
pub fn pause(duration: Duration, stop: &AtomicBool) {
    let end = Instant::now() + duration;
    while !stop.load(Ordering::Acquire) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(Duration::from_millis(10)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::tests::{Folder, idle_child};
    use utai_supervise::{Child, Job};

    #[test]
    fn an_event_that_repeats_gets_a_line_a_minute_with_its_count() {
        let mut repeats = Repeats::default();
        let begin = Instant::now();
        let lines: Vec<_> = [0, 1, 59, 60, 61, 200]
            .map(|second| repeats.next(begin + Duration::from_secs(second)))
            .into();
        assert_eq!(lines, [Some(1), None, None, Some(3), None, Some(2)]);
    }

    #[test]
    fn a_process_that_ends_during_a_gap_or_just_after_it_had_no_server() {
        let uptime = Uptime::default();
        let begin = Instant::now();
        let after = |millis| begin + Duration::from_millis(millis);
        assert!(uptime.served(begin));
        uptime.lost(after(100));
        uptime.blocked();
        assert!(uptime.is_blocked());
        // It has ended before the server did.
        assert!(uptime.served(after(99)));
        assert!(!uptime.served(after(100)));
        assert!(!uptime.served(after(60_000)));
        uptime.back(after(300));
        assert!(!uptime.is_blocked());
        for (millis, served) in [
            (99, true),
            (100, false),
            (300, false),
            (1300, false),
            (1301, true),
        ] {
            assert_eq!(uptime.served(after(millis)), served, "{millis}");
        }
    }

    #[test]
    fn a_dump_that_takes_too_long_ends_with_its_process() {
        let folder = Folder::new();
        let job = Job::new().unwrap();
        let slow = idle_child(&job, &folder, "slow");
        let other = idle_child(&job, &folder, "other");
        let long = Duration::from_secs(60);
        let start = |processes: &[&Child], limit| {
            let processes = processes.iter().map(|child| child.process.clone());
            let (report, reported) = mpsc::channel();
            let watch = Watch::start(processes.collect(), limit, limit, move |place, _| {
                report.send(place).unwrap();
            });
            (watch.unwrap(), reported)
        };
        // A dump that is over in time ends nothing: the thread goes without a report.
        let (watch, reported) = start(&[&slow], 2 * long);
        assert_eq!(watch.ended(), None);
        drop(watch);
        let gone = Err(RecvTimeoutError::Disconnected);
        assert_eq!(reported.recv_timeout(long), gone);
        assert!(slow.process.is_running().unwrap());

        let (watch, reported) = start(&[&slow, &other], Duration::from_millis(200));
        // The dump goes on after the end of the first one, so it is that of the other one.
        for place in [0, 1] {
            assert_eq!(reported.recv_timeout(long), Ok(place));
        }
        assert_eq!(watch.ended(), Some(other.process.pid()));
        drop(watch);
        let report = slow.wait(|_| false).unwrap();
        assert_eq!(report.exit_code, HANG_TERMINATED_EXIT as u32);
    }

    #[test]
    fn a_thread_that_does_not_end_is_left_after_the_limit() {
        let long = Duration::from_secs(60);
        let mut willing = Worker::start("willing", move |stop| pause(2 * long, stop)).unwrap();
        assert!(willing.stop(long));
        assert!(willing.stop(Duration::ZERO));

        let (release, held) = mpsc::channel::<()>();
        let mut stuck = Worker::start("stuck", move |_| {
            let _ = held.recv_timeout(long);
        })
        .unwrap();
        assert!(!stuck.stop(Duration::from_millis(100)));
        // It is still there: nobody waited for its end.
        release.send(()).unwrap();

        let mut broken = Worker::start("broken", |_| panic!("the test panicked")).unwrap();
        assert!(broken.stop(long));
    }
}
