// SPDX-License-Identifier: GPL-3.0-or-later
//! What became of the requests of one process for a dump. The server writes it down, and whoever waits for the end of the
//! process takes it.
use std::{
    fmt::{self, Display, Formatter},
    io, mem,
    path::Path,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use utai_crash_format::{Announcement, PANIC_DUMPS_MAX, Trigger};
use windows_sys::Win32::Foundation::ERROR_INVALID_DATA;

/// The most refused requests of one process that are kept, and so the most records of them. A process can ask without end.
const REFUSED_MAX: usize = 16;
/// A process whose panic is this old lives on. One that ends because of its panic needs a moment for that.
pub const LIVES_ON: Duration = Duration::from_secs(5);
/// The longest time for which an accepted request can still get its dump: its request comes within `REQUEST_WITHIN` of the
/// announcement, and its dump then takes at most `DUMP_LIMIT` (`crash/mod.rs` checks both). A request that is open for
/// longer was forgotten by a server that ended, and a process that is stuck in its crash cannot ask again.
pub const OPEN_AT_MOST: Duration = Duration::from_secs(68);
/// A process gets the answer to its request only after the server is done with it, and then ends with a code of its own.
pub const AFTER_ITS_DUMP: Duration = Duration::from_secs(2);

/// One request, from its announcement on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub announcement: Announcement,
    /// The text of the panic. A crash has none.
    pub text: String,
    pub outcome: Outcome,
    /// What becomes of it if nothing else does: a dump failed that may have been its own.
    suspicion: Option<Outcome>,
    /// When it came.
    since: Instant,
    /// When the server was done with it.
    done: Option<Instant>,
    /// It has its record already. It did not wait for the end of the process.
    pub recorded: bool,
    /// Its dump is being given its name. Nobody takes it meanwhile.
    naming: bool,
}

impl Request {
    pub fn new(announcement: Announcement, text: String, outcome: Outcome) -> Self {
        Self {
            announcement,
            text,
            since: Instant::now(),
            done: (outcome != Outcome::Accepted).then(Instant::now),
            outcome,
            suspicion: None,
            recorded: false,
            naming: false,
        }
    }

    /// Whether it still waits for its dump.
    fn is_open(&self) -> bool {
        self.outcome == Outcome::Accepted
    }

    fn is_refused(&self) -> bool {
        matches!(self.outcome, Outcome::Refused(_))
    }

    fn finish(&mut self, outcome: Outcome) {
        self.outcome = outcome;
        self.done = Some(Instant::now());
    }

    /// Nothing else will become of it.
    fn confirm(&mut self) {
        if let Some(outcome) = self.suspicion.take()
            && self.is_open()
        {
            self.finish(outcome);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The server writes the dump or will do so. Once the process has ended this means that no dump was finished before.
    Accepted,
    Refused(Refusal),
    /// The dump has this name in the crash folder.
    Written {
        file: String,
        bytes: u64,
    },
    Failed(Failure),
    /// The dump failed because the process ended meanwhile.
    Interrupted(Failure),
}

/// Why the server wrote no dump although it could have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// The announcement cannot be read.
    Malformed,
    /// No running process has the announced pid and start time.
    UnknownProcess,
    /// The child ended before the server read its announcement.
    ProcessEnded,
    /// The process does not belong to this guardian.
    NotInJob,
    /// The process had `PANIC_DUMPS_MAX` dumps for panics.
    PanicLimit,
    /// A request came without an announcement, or for another process or thread than the announced one.
    NotAnnounced,
}

impl Refusal {
    /// The name in the log.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::UnknownProcess => "unknownProcess",
            Self::ProcessEnded => "processEnded",
            Self::NotInJob => "notInJob",
            Self::PanicLimit => "panicLimit",
            Self::NotAnnounced => "notAnnounced",
        }
    }
}

/// Why there is no dump although the server tried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub call: &'static str,
    /// An error number of Windows, never 0.
    pub os_error: u32,
    /// English, without the words of Windows, which are in the language of the user.
    pub detail: String,
}

impl Failure {
    /// `error` is an error of the standard library or of a crate that hands one on in its text.
    pub fn new(call: &'static str, error: &impl Display) -> Self {
        let text = error.to_string();
        let system = text
            .strip_suffix(')')
            .and_then(|text| text.rsplit_once(" (os error "))
            .and_then(|(words, number)| Some((words, number.parse::<i32>().ok()?)));
        let Some((words, number)) = system else {
            // An error of our own or of a crate, such as a dump that is cut.
            return Self {
                call,
                os_error: ERROR_INVALID_DATA,
                detail: text,
            };
        };
        let number = number.cast_unsigned();
        // A crate can put words of its own before those of Windows.
        let own = words
            .split_once(": ")
            .map_or(String::new(), |(own, _)| format!("{own}: "));
        Self {
            call,
            // MiniDumpWriteDump gives its error as an HRESULT, in which 0x8007 marks a number of Windows.
            os_error: match number >> 16 {
                0 if number != 0 => number,
                0x8007 => number & 0xFFFF,
                _ => ERROR_INVALID_DATA,
            },
            detail: if number > 0xFFFF {
                format!("{own}os error 0x{number:08X}")
            } else {
                format!("{own}os error {number}")
            },
        }
    }

    /// The error of minidump-writer, which opens the process and then calls MiniDumpWriteDump. Only the error of the
    /// second is an HRESULT.
    pub fn of_a_dump(error: &impl Display) -> Self {
        let mut failure = Self::new("MiniDumpWriteDump", error);
        if failure.detail == format!("os error {}", failure.os_error) {
            failure.call = "OpenProcess";
        }
        failure
    }

    /// Adds that the dump is whole and only lacks its name.
    pub fn but_stays(mut self, part: &Path) -> Self {
        let name = part.file_name().unwrap_or_default().display();
        self.detail += &format!(", so the whole dump stays as {name}");
        self
    }
}

impl Display for Failure {
    fn fmt(&self, text: &mut Formatter<'_>) -> fmt::Result {
        write!(text, "{} failed: {}", self.call, self.detail)
    }
}

#[derive(Default)]
pub struct Requests {
    kept: Mutex<Vec<Request>>,
    finished: Condvar,
}

impl Requests {
    fn lock(&self) -> MutexGuard<'_, Vec<Request>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the request of a process that was checked, unless it had its dumps for panics. The dump of a crash is
    /// never refused for them.
    pub fn accept(&self, announcement: Announcement, text: String) -> Result<(), Refusal> {
        let mut kept = self.lock();
        // A client whose server ended sends the same bytes to the next one. That is no new request, unless this one has its
        // dump or its record: then there will be two dumps, and each gets a record.
        if let Some(known) = newest(&mut kept, &announcement) {
            if let Outcome::Refused(why @ Refusal::PanicLimit) = known.outcome {
                return Err(why);
            }
            let again = Request::new(announcement, text, Outcome::Accepted);
            if known.recorded || matches!(known.outcome, Outcome::Written { .. }) {
                kept.push(again);
            } else {
                *known = again;
            }
            return Ok(());
        }
        let panics = kept
            .iter()
            .filter(|request| request.announcement.trigger == Trigger::PanicHook)
            .filter(|request| !request.is_refused())
            .count();
        let verdict = match announcement.trigger {
            Trigger::PanicHook if panics >= PANIC_DUMPS_MAX as usize => Err(Refusal::PanicLimit),
            Trigger::PanicHook | Trigger::CrashHandler => Ok(()),
        };
        let outcome = verdict.map_or_else(Outcome::Refused, |()| Outcome::Accepted);
        keep(&mut kept, Request::new(announcement, text, outcome));
        verdict
    }

    /// Whether the process has crashed: its callback asked for a dump and passed the check. Its other threads can run on.
    pub fn has_crashed(&self) -> bool {
        self.lock().iter().any(|request| {
            request.announcement.trigger == Trigger::CrashHandler && !request.is_refused()
        })
    }

    /// Whether the server writes a dump of the process or may still do so (for at most `OPEN_AT_MOST`), or was done with
    /// one less than `AFTER_ITS_DUMP` ago. Nobody else may end the process meanwhile: the dump would be lost, or the code
    /// with which the process ends after its answer.
    pub fn is_waiting(&self, now: Instant) -> bool {
        self.lock().iter().any(|request| match request.done {
            None => {
                request.is_open() && now.saturating_duration_since(request.since) < OPEN_AT_MOST
            }
            Some(done) => {
                !request.is_refused() && now.saturating_duration_since(done) < AFTER_ITS_DUMP
            }
        })
    }

    /// Notes a request that was refused for another reason.
    pub fn refuse(&self, announcement: Announcement, text: String, why: Refusal) {
        let request = Request::new(announcement, text, Outcome::Refused(why));
        keep(&mut self.lock(), request);
    }

    /// Notes what came of an accepted request that got no dump.
    pub fn finish(&self, announcement: &Announcement, outcome: Outcome) {
        if let Some(request) = newest(&mut self.lock(), announcement) {
            request.finish(outcome);
        }
        self.finished.notify_all();
    }

    /// Notes what came of an accepted request, unless its dump is still to come. The first suspicion stays, because the
    /// process can end once it has its answer.
    pub fn suspect(&self, announcement: &Announcement, outcome: Outcome) {
        if let Some(request) = newest(&mut self.lock(), announcement) {
            request.suspicion.get_or_insert(outcome);
        }
    }

    /// The dump of this request is not to come any more.
    pub fn confirm(&self, announcement: &Announcement) {
        if let Some(request) = newest(&mut self.lock(), announcement) {
            request.confirm();
        }
        self.finished.notify_all();
    }

    /// Lets `publish` give the dump of an accepted request its name, and notes it. `None`: nobody takes the request any
    /// more, because the record of the process says already that this dump was not finished. Then the dump gets no name.
    ///
    /// `publish` runs without the lock, which the supervision loop takes at each look, so a disk that does not answer holds
    /// up only this server and whoever waits for the end of this process.
    pub fn written(
        &self,
        announcement: &Announcement,
        bytes: u64,
        publish: impl FnOnce() -> io::Result<String>,
    ) -> Option<io::Result<String>> {
        newest(&mut self.lock(), announcement)?.naming = true;
        let naming = Naming(self, announcement);
        let name = publish();
        if let Ok(file) = &name
            && let Some(request) = newest(&mut self.lock(), announcement)
        {
            let file = file.clone();
            request.finish(Outcome::Written { file, bytes });
        }
        drop(naming);
        Some(name)
    }

    /// Gives each panic once that the process has outlived. Its record cannot wait for an end that may come in days.
    pub fn outlived(&self, now: Instant) -> Vec<Request> {
        self.to_record(|request, done| {
            request.announcement.trigger == Trigger::PanicHook
                && now.saturating_duration_since(done) >= LIVES_ON
        })
    }

    /// Gives each request once with which the server is done. For the process that nobody waits for.
    pub fn done(&self) -> Vec<Request> {
        self.to_record(|_, _| true)
    }

    fn to_record(&self, is_due: impl Fn(&Request, Instant) -> bool) -> Vec<Request> {
        self.lock()
            .iter_mut()
            .filter(|request| !request.recorded)
            .filter(|request| request.done.is_some_and(|done| is_due(request, done)))
            .map(|request| {
                request.recorded = true;
                request.clone()
            })
            .collect()
    }

    /// Hands over the requests of a process that has ended, in the order in which they came. A dump that is still being
    /// written gets until the deadline. One that is being named is waited for in any case, because its name and the record
    /// of the process must agree.
    pub fn take(&self, deadline: Instant) -> Vec<Request> {
        let mut kept = self.lock();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let is_open = kept.iter().any(Request::is_open) && !left.is_zero();
            kept = if kept.iter().any(|request| request.naming) {
                self.finished
                    .wait(kept)
                    .unwrap_or_else(PoisonError::into_inner)
            } else if is_open {
                let waited = self.finished.wait_timeout(kept, left);
                waited.unwrap_or_else(PoisonError::into_inner).0
            } else {
                break;
            };
        }
        kept.iter_mut().for_each(Request::confirm);
        mem::take(&mut *kept)
    }
}

/// Ends the naming of a dump, also when `publish` panics, and wakes whoever waits for it.
struct Naming<'a>(&'a Requests, &'a Announcement);

impl Drop for Naming<'_> {
    fn drop(&mut self) {
        let Self(requests, announcement) = *self;
        if let Some(request) = newest(&mut requests.lock(), announcement) {
            request.naming = false;
        }
        requests.finished.notify_all();
    }
}

/// The last request with this announcement.
fn newest<'a>(kept: &'a mut [Request], announcement: &Announcement) -> Option<&'a mut Request> {
    kept.iter_mut()
        .rfind(|request| request.announcement == *announcement)
}

/// Keeps a new request. What was accepted always stays, because its dump gets a record.
fn keep(kept: &mut Vec<Request>, request: Request) {
    let refused = kept.iter().filter(|kept| kept.is_refused()).count();
    if !request.is_refused() || refused < REFUSED_MAX {
        kept.push(request);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Arc, mpsc},
        thread,
    };

    fn announcement(trigger: Trigger, request_time: u64) -> Announcement {
        Announcement {
            trigger,
            pid: 7,
            thread_id: 8,
            process_start_time: 9,
            request_time,
            exception_code: 10,
        }
    }
    fn panic(time: u64) -> Announcement {
        announcement(Trigger::PanicHook, time)
    }
    fn written(file: &str) -> Outcome {
        Outcome::Written {
            file: file.into(),
            bytes: 1,
        }
    }

    #[test]
    fn a_process_gets_four_dumps_for_panics_and_always_one_for_a_crash() {
        let requests = Requests::default();
        for time in 0..u64::from(PANIC_DUMPS_MAX) {
            assert_eq!(
                requests.accept(panic(time), format!("panic {time}")),
                Ok(())
            );
        }
        // The same bytes again are the same request.
        assert_eq!(requests.accept(panic(3), "panic 3".into()), Ok(()));
        for time in [4, 5, 4] {
            assert_eq!(
                requests.accept(panic(time), String::new()),
                Err(Refusal::PanicLimit)
            );
        }
        let crash = announcement(Trigger::CrashHandler, 6);
        assert_eq!(requests.accept(crash, String::new()), Ok(()));
        for time in 0..4 {
            requests.finish(&panic(time), written("p"));
        }
        requests.finish(&crash, written("c"));
        let taken = requests.take(Instant::now());
        let seen: Vec<_> = taken
            .iter()
            .map(|request| (request.announcement.request_time, &request.outcome))
            .collect();
        let refused = Outcome::Refused(Refusal::PanicLimit);
        assert_eq!(
            seen,
            [
                (0, &written("p")),
                (1, &written("p")),
                (2, &written("p")),
                (3, &written("p")),
                (4, &refused),
                (5, &refused),
                (6, &written("c")),
            ]
        );
        assert_eq!(taken[1].text, "panic 1");
        assert!(requests.take(Instant::now()).is_empty());
    }

    #[test]
    fn nobody_ends_a_process_while_its_dump_may_come_and_shortly_after_it_but_not_for_ever() {
        let requests = Requests::default();
        assert!(!requests.is_waiting(Instant::now()));
        let crash = announcement(Trigger::CrashHandler, 1);
        requests.accept(crash, String::new()).unwrap();
        let accepted = Instant::now();
        assert!(requests.is_waiting(accepted));
        assert!(requests.is_waiting(accepted + OPEN_AT_MOST - Duration::from_secs(1)));
        // The server that accepted it ended and forgot it, and a process that is stuck in its crash does not ask again.
        assert!(!requests.is_waiting(accepted + OPEN_AT_MOST + Duration::from_secs(1)));
        // Once the dump is there, the process gets its answer and ends with its own code.
        requests.finish(&crash, written("c"));
        let done = Instant::now();
        assert!(requests.is_waiting(done));
        assert!(!requests.is_waiting(done + AFTER_ITS_DUMP));
        // So does one whose dump failed.
        let other = announcement(Trigger::CrashHandler, 2);
        requests.accept(other, String::new()).unwrap();
        let failure = Failure::new("test", &"no dump");
        requests.finish(&other, Outcome::Failed(failure));
        assert!(requests.is_waiting(Instant::now()));
        // A refused request is no reason to wait.
        let refused = Requests::default();
        refused.refuse(panic(3), String::new(), Refusal::NotAnnounced);
        assert!(!refused.is_waiting(Instant::now()));
    }

    #[test]
    fn the_end_of_the_process_waits_for_a_dump_that_is_being_written_but_not_for_ever() {
        let requests = Arc::new(Requests::default());
        requests.accept(panic(1), String::new()).unwrap();
        let begun = Instant::now();
        let taken = requests.take(begun + Duration::from_millis(100));
        assert!(begun.elapsed() >= Duration::from_millis(100));
        assert_eq!(taken[0].outcome, Outcome::Accepted);

        requests.accept(panic(2), String::new()).unwrap();
        let writer = thread::spawn({
            let requests = requests.clone();
            move || {
                thread::sleep(Duration::from_millis(50));
                requests.finish(&panic(2), written("late"));
            }
        });
        let taken = requests.take(Instant::now() + Duration::from_secs(20));
        writer.join().unwrap();
        assert_eq!(taken[0].outcome, written("late"));
        // The waiter has been here, and the record is written. So the dump gets no name.
        let name = requests.written(&panic(2), 1, || panic!("nobody asks for its name"));
        assert!(name.is_none());
        assert!(requests.take(Instant::now()).is_empty());
    }

    #[test]
    fn a_suspicion_holds_when_no_dump_comes() {
        let requests = Requests::default();
        let failure = Failure::new("test", &"it may have been this one");
        let failed = Outcome::Failed(failure.clone());
        for time in 0..4 {
            requests.accept(panic(time), String::new()).unwrap();
            requests.suspect(&panic(time), failed.clone());
            // The process had its answer and ended, and then the dump of another one failed.
            requests.suspect(&panic(time), Outcome::Interrupted(failure.clone()));
        }
        requests.confirm(&panic(0));
        requests.finish(&panic(1), written("p"));
        // The client asks again, because its server ended.
        requests.accept(panic(2), String::new()).unwrap();
        let taken = requests.take(Instant::now());
        let outcomes: Vec<_> = taken.iter().map(|request| &request.outcome).collect();
        assert_eq!(
            outcomes,
            [&failed, &written("p"), &Outcome::Accepted, &failed]
        );
    }

    #[test]
    fn a_dump_is_named_without_the_lock_and_the_end_of_its_process_waits_for_the_name() {
        let long = Duration::from_secs(60);
        let requests = Arc::new(Requests::default());
        requests.accept(panic(1), String::new()).unwrap();
        let (begins, begun) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let server = thread::spawn({
            let requests = requests.clone();
            move || {
                requests.written(&panic(1), 1, || {
                    begins.send(()).unwrap();
                    // A disk that does not answer for a while.
                    let _ = released.recv_timeout(long);
                    Ok("late".into())
                })
            }
        });
        begun.recv_timeout(long).unwrap();
        // The supervision loop looks meanwhile.
        let (looked, looks) = mpsc::channel();
        thread::spawn({
            let requests = requests.clone();
            move || looked.send(requests.outlived(Instant::now()).len())
        });
        let looked = looks.recv_timeout(Duration::from_secs(10));
        // The end of the process waits for the name, also when its own deadline is over.
        let (took, taken) = mpsc::channel();
        thread::spawn({
            let requests = requests.clone();
            move || took.send(requests.take(Instant::now()))
        });
        let early = taken.recv_timeout(Duration::from_millis(200));
        drop(release);
        assert_eq!(looked, Ok(0));
        assert!(early.is_err(), "{early:?}");
        let taken = taken.recv_timeout(long).unwrap();
        assert_eq!(taken[0].outcome, written("late"));
        assert_eq!(server.join().unwrap().unwrap().unwrap(), "late");
    }

    #[test]
    fn a_dump_has_its_name_before_anyone_can_take_the_request() {
        let requests = Requests::default();
        for time in [1, 2] {
            requests.accept(panic(time), String::new()).unwrap();
        }
        let name = requests.written(&panic(1), 1, || Ok("a dump".into()));
        assert_eq!(name.unwrap().unwrap(), "a dump");
        let name = requests.written(&panic(2), 1, || Err(io::ErrorKind::NotFound.into()));
        assert!(name.unwrap().is_err());
        let taken = requests.take(Instant::now());
        assert_eq!(taken[0].outcome, written("a dump"));
        assert_eq!(taken[1].outcome, Outcome::Accepted);
    }

    #[test]
    fn a_panic_that_the_process_outlived_is_given_out_once_and_stays_for_the_end() {
        let requests = Requests::default();
        let crash = announcement(Trigger::CrashHandler, 0);
        for asked in [crash, panic(1), panic(2)] {
            requests.accept(asked, String::new()).unwrap();
        }
        requests.finish(&crash, written("c"));
        requests.finish(&panic(1), written("p"));
        requests.refuse(panic(3), String::new(), Refusal::NotInJob);
        let now = Instant::now();
        assert!(requests.outlived(now).is_empty());
        let times = |requests: Vec<Request>| -> Vec<u64> {
            let times = requests
                .iter()
                .map(|request| request.announcement.request_time);
            times.collect()
        };
        // The end belongs to the crash, and the dump of the second panic is not finished.
        assert_eq!(times(requests.outlived(now + LIVES_ON)), [1, 3]);
        assert!(requests.outlived(now + 2 * LIVES_ON).is_empty());
        let taken = requests.take(now);
        let recorded: Vec<_> = taken.iter().map(|request| request.recorded).collect();
        assert_eq!(recorded, [false, true, false, true]);
    }

    #[test]
    fn a_request_that_comes_again_is_the_same_one_and_no_second_try() {
        let requests = Requests::default();
        for time in 0..4 {
            requests.accept(panic(time), String::new()).unwrap();
        }
        for _ in 0..2 {
            assert_eq!(
                requests.accept(panic(4), String::new()),
                Err(Refusal::PanicLimit)
            );
        }
        // The first server failed with this one and finished that one, and both come to the next server.
        let failure = Failure::new("test", &io::Error::from_raw_os_error(5));
        let failed = Outcome::Failed(failure);
        requests.finish(&panic(0), failed.clone());
        requests.finish(&panic(1), written("first"));
        for time in [0, 1] {
            assert_eq!(requests.accept(panic(time), String::new()), Ok(()));
        }
        requests.finish(&panic(1), written("second"));
        assert_eq!(requests.done().len(), 3);
        // This one has a record of its failure when it comes again, and the dump needs one too.
        requests.finish(&panic(0), failed.clone());
        assert_eq!(requests.done().len(), 1);
        requests.accept(panic(0), String::new()).unwrap();
        requests.finish(&panic(0), written("third"));
        assert_eq!(requests.done().len(), 1);
        assert!(requests.done().is_empty());
        let taken = requests.take(Instant::now());
        let seen: Vec<_> = taken
            .iter()
            .map(|request| (request.announcement.request_time, &request.outcome))
            .collect();
        assert_eq!(
            seen,
            [
                (0, &failed),
                (1, &written("first")),
                (2, &Outcome::Accepted),
                (3, &Outcome::Accepted),
                (4, &Outcome::Refused(Refusal::PanicLimit)),
                (1, &written("second")),
                (0, &written("third")),
            ]
        );
    }

    #[test]
    fn a_process_that_asks_without_end_gets_a_limited_number_of_records_for_refusals_only() {
        let requests = Requests::default();
        let mut records = 0;
        for time in 0..100 {
            requests.refuse(panic(time), String::new(), Refusal::NotInJob);
            records += requests.done().len();
        }
        assert_eq!(records, REFUSED_MAX);
        // Each of these leaves a dump.
        for time in 100..200 {
            let crash = announcement(Trigger::CrashHandler, time);
            requests.accept(crash, String::new()).unwrap();
            requests.finish(&crash, written("c"));
        }
        assert_eq!(requests.done().len(), 100);
        assert_eq!(requests.take(Instant::now()).len(), REFUSED_MAX + 100);
    }

    #[test]
    fn a_failure_has_the_number_of_windows_and_none_of_its_words() {
        for (error, os_error, detail) in [
            (io::Error::from_raw_os_error(112), 112, "os error 112"),
            // HRESULT_FROM_WIN32(ERROR_PARTIAL_COPY), as MiniDumpWriteDump gives it.
            (
                io::Error::from_raw_os_error(0x8007_012B_u32.cast_signed()),
                299,
                "os error 0x8007012B",
            ),
            (
                io::Error::from_raw_os_error(0x8000_4005_u32.cast_signed()),
                ERROR_INVALID_DATA,
                "os error 0x80004005",
            ),
            (
                io::Error::from_raw_os_error(0),
                ERROR_INVALID_DATA,
                "os error 0",
            ),
            (
                io::Error::other("the dump is cut"),
                ERROR_INVALID_DATA,
                "the dump is cut",
            ),
        ] {
            assert_eq!(
                Failure::new("test", &error),
                Failure {
                    call: "test",
                    os_error,
                    detail: detail.into(),
                }
            );
        }
        let call = |number: u32| {
            let error = io::Error::from_raw_os_error(number.cast_signed());
            Failure::of_a_dump(&error).call
        };
        assert_eq!(call(0x8007_0005), "MiniDumpWriteDump");
        assert_eq!(call(5), "OpenProcess");
        let wrapped = format!("failed to send: {}", io::Error::from_raw_os_error(10054));
        assert_eq!(
            Failure::new("test", &wrapped).detail,
            "failed to send: os error 10054"
        );
    }
}
