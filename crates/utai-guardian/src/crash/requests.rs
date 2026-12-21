// SPDX-License-Identifier: GPL-3.0-or-later
//! What became of the requests of one process for a dump. The server writes it down, and whoever waits for the end of the
//! process takes it.
use std::{
    fmt::{self, Display, Formatter},
    mem,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::Instant,
};
use utai_crash_format::{Announcement, PANIC_DUMPS_MAX, Trigger};
use windows_sys::Win32::Foundation::ERROR_INVALID_DATA;

/// The most requests that are kept for one process. One of ours asks for four panics and a crash.
const KEPT_MAX: usize = 16;

/// One request, from its announcement on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub announcement: Announcement,
    /// The text of the panic. A crash has none.
    pub text: String,
    pub outcome: Outcome,
    /// What becomes of it if nothing else does: a dump failed that may have been its own.
    suspicion: Option<Outcome>,
}

impl Request {
    fn new(announcement: Announcement, text: String, outcome: Outcome) -> Self {
        Self {
            announcement,
            text,
            outcome,
            suspicion: None,
        }
    }

    /// Whether it still waits for its dump.
    fn is_open(&self) -> bool {
        self.outcome == Outcome::Accepted
    }

    /// Nothing else will become of it.
    fn confirm(&mut self) {
        if let Some(outcome) = self.suspicion.take()
            && self.is_open()
        {
            self.outcome = outcome;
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
        // A client whose server ended sends the same bytes to the next one. That is no new request.
        if let Some(known) = find(&mut kept, &announcement) {
            if let Outcome::Refused(why @ Refusal::PanicLimit) = known.outcome {
                return Err(why);
            }
            known.outcome = Outcome::Accepted;
            known.suspicion = None;
            return Ok(());
        }
        let panics = kept
            .iter()
            .filter(|request| request.announcement.trigger == Trigger::PanicHook)
            .filter(|request| !matches!(request.outcome, Outcome::Refused(_)))
            .count();
        let verdict = match announcement.trigger {
            Trigger::PanicHook if panics >= PANIC_DUMPS_MAX as usize => Err(Refusal::PanicLimit),
            Trigger::PanicHook | Trigger::CrashHandler => Ok(()),
        };
        let outcome = verdict.map_or_else(Outcome::Refused, |()| Outcome::Accepted);
        keep(&mut kept, Request::new(announcement, text, outcome));
        verdict
    }

    /// Notes a request that was refused for another reason.
    pub fn refuse(&self, announcement: Announcement, text: String, why: Refusal) {
        let request = Request::new(announcement, text, Outcome::Refused(why));
        keep(&mut self.lock(), request);
    }

    /// Notes what came of an accepted request.
    pub fn finish(&self, announcement: &Announcement, outcome: Outcome) {
        if let Some(request) = find(&mut self.lock(), announcement) {
            request.outcome = outcome;
        }
        self.finished.notify_all();
    }

    /// Notes what came of an accepted request, unless its dump is still to come.
    pub fn suspect(&self, announcement: &Announcement, outcome: Outcome) {
        if let Some(request) = find(&mut self.lock(), announcement) {
            request.suspicion = Some(outcome);
        }
    }

    /// The dump of this request is not to come any more.
    pub fn confirm(&self, announcement: &Announcement) {
        if let Some(request) = find(&mut self.lock(), announcement) {
            request.confirm();
        }
        self.finished.notify_all();
    }

    /// Hands over the requests of a process that has ended, in the order in which they came. A dump that is still being
    /// written gets until the deadline.
    pub fn take(&self, deadline: Instant) -> Vec<Request> {
        let mut kept = self.lock();
        while kept.iter().any(Request::is_open) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            kept = self
                .finished
                .wait_timeout(kept, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        kept.iter_mut().for_each(Request::confirm);
        mem::take(&mut *kept)
    }
}

fn find<'a>(kept: &'a mut [Request], announcement: &Announcement) -> Option<&'a mut Request> {
    kept.iter_mut()
        .find(|request| request.announcement == *announcement)
}

/// A process that asks without end pushes out what was refused first.
fn keep(kept: &mut Vec<Request>, request: Request) {
    if kept.len() >= KEPT_MAX {
        let refused = kept
            .iter()
            .position(|request| matches!(request.outcome, Outcome::Refused(_)));
        kept.remove(refused.unwrap_or(0));
    }
    kept.push(request);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io, sync::Arc, thread, time::Duration};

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
        // The waiter has been here.
        requests.finish(&panic(2), written("too late"));
        assert!(requests.take(Instant::now()).is_empty());
    }

    #[test]
    fn a_suspicion_holds_when_no_dump_comes() {
        let requests = Requests::default();
        let failed = Outcome::Failed(Failure::new("test", &"it may have been this one"));
        for time in 0..4 {
            requests.accept(panic(time), String::new()).unwrap();
            requests.suspect(&panic(time), failed.clone());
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
    fn a_process_that_asks_without_end_keeps_what_was_not_refused() {
        let requests = Requests::default();
        let crash = announcement(Trigger::CrashHandler, 0);
        requests.accept(crash, String::new()).unwrap();
        for time in 1..100 {
            requests.refuse(panic(time), String::new(), Refusal::UnknownProcess);
        }
        requests.finish(&crash, written("c"));
        let taken = requests.take(Instant::now());
        assert_eq!(taken.len(), KEPT_MAX);
        assert_eq!(taken[0].outcome, written("c"));
        assert_eq!(taken[KEPT_MAX - 1].announcement.request_time, 99);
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
