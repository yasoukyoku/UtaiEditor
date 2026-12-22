// SPDX-License-Identifier: GPL-3.0-or-later
//! Why a crash has no dump. Both functions ask nobody: they decide from what is known, so tables can test them.
use super::requests::{Outcome, Refusal, Request};
use utai_crash_format::{DumpAbsence, Trigger};
use utai_supervise::{FAST_FAIL, RUST_PANIC_EXIT, is_crash, never_started};

/// Why there is no dump. `None`: there is one, or nothing crashed.
///
/// `request` is what became of the request for the dump, if the process sent one. `exit_code` is `None` while the process
/// runs, and when Windows did not tell it. `served` says whether the process could reach a dump server around its end.
pub fn absence(
    request: Option<&Outcome>,
    exit_code: Option<u32>,
    served: bool,
) -> Option<DumpAbsence> {
    match request {
        Some(Outcome::Written { .. }) => None,
        Some(
            Outcome::Accepted | Outcome::Interrupted(_) | Outcome::Refused(Refusal::ProcessEnded),
        ) => Some(DumpAbsence::Interrupted),
        Some(Outcome::Refused(_)) => Some(DumpAbsence::Refused),
        Some(Outcome::Failed(_)) => Some(DumpAbsence::WriteFailed),
        None => match exit_code? {
            code if never_started(code) => Some(DumpAbsence::NotStarted),
            code if !is_crash(code) => None,
            _ if served => Some(DumpAbsence::NotRequested),
            _ => Some(DumpAbsence::NoChannel),
        },
    }
}

/// The request that belongs to the end of the process, the last one with a dump if there are several. `None`: the
/// process ended without asking.
pub fn request_of_the_end(requests: &[Request], exit_code: Option<u32>) -> Option<&Request> {
    let last = |belongs: fn(&Request) -> bool| {
        let of_these = || requests.iter().filter(|request| belongs(request));
        of_these()
            .rfind(|request| matches!(request.outcome, Outcome::Written { .. }))
            .or_else(|| of_these().next_back())
    };
    // A panic can end the process with the code of a panic or another code of the program, but not with that of success, or,
    // if it cannot unwind, with a fast-fail. Every other crash is one of its own, and so is whatever comes long after a panic.
    let may_be_a_panic = exit_code.is_none_or(|code| {
        code == RUST_PANIC_EXIT || code == FAST_FAIL || code != 0 && !is_crash(code)
    });
    last(|request| request.announcement.trigger == Trigger::CrashHandler).or_else(|| {
        may_be_a_panic
            .then(|| last(|request| !request.recorded))
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::requests::{Failure, Refusal};
    use utai_crash_format::Announcement;

    const ACCESS_VIOLATION: u32 = 0xC000_0005;
    const DLL_NOT_FOUND: u32 = 0xC000_0135;

    fn written() -> Outcome {
        Outcome::Written {
            file: "a dump".into(),
            bytes: 1,
        }
    }
    fn refused() -> Outcome {
        Outcome::Refused(Refusal::UnknownProcess)
    }
    fn failure() -> Failure {
        Failure {
            call: "test",
            os_error: 5,
            detail: "os error 5".into(),
        }
    }

    /// For each reason what gives it, and next to it what is close and gives another answer.
    #[test]
    fn every_reason_has_a_case_that_gives_it_and_a_close_one_that_does_not() {
        use DumpAbsence::*;
        let crash = Some(ACCESS_VIOLATION);
        for (reason, gives, does_not, close) in [
            // The same crash, and the server listened.
            (
                NoChannel,
                (None, crash, false),
                (None, crash, true),
                Some(NotRequested),
            ),
            // The same crash without a server, and it left a dump all the same: the server ended right after it.
            (
                NoChannel,
                (None, crash, false),
                (Some(written()), crash, false),
                None,
            ),
            // The same process, and its code is no crash.
            (
                NoChannel,
                (None, crash, false),
                (None, Some(7), false),
                None,
            ),
            (
                NotRequested,
                (None, Some(FAST_FAIL), true),
                (Some(written()), Some(FAST_FAIL), true),
                None,
            ),
            (
                NotRequested,
                (None, Some(FAST_FAIL), true),
                (None, Some(0), true),
                None,
            ),
            // A panic that ended a program without a hook for dumps, and a program that gave up.
            (
                NotRequested,
                (None, Some(RUST_PANIC_EXIT), true),
                (None, Some(1), true),
                None,
            ),
            // A crash, and a process whose debugger ended.
            (
                NotRequested,
                (None, crash, true),
                (None, Some(0xC000_0354), true),
                None,
            ),
            // Crashpad could not write the crash of a web engine, and a code next to the codes with which Crashpad ends a
            // process (0xFFFF7001 to 0xFFFF7003) that is none of them.
            (
                NotRequested,
                (None, Some(0xFFFF_7001), true),
                (None, Some(0xFFFF_7000), true),
                None,
            ),
            // The loader ended a process, and it had sent a request that was refused: so it did run.
            (
                NotStarted,
                (None, Some(DLL_NOT_FOUND), true),
                (Some(refused()), Some(DLL_NOT_FOUND), true),
                Some(Refused),
            ),
            // Without a server it is the loader all the same.
            (
                NotStarted,
                (None, Some(DLL_NOT_FOUND), false),
                (None, crash, false),
                Some(NoChannel),
            ),
            (
                Refused,
                (Some(refused()), crash, true),
                (None, crash, true),
                Some(NotRequested),
            ),
            // A panic that was refused in a process that runs on, and nothing at all in such a process.
            (
                Refused,
                (Some(refused()), None, true),
                (None, None, true),
                None,
            ),
            // The process ended first, or the dump failed while it was there.
            (
                Interrupted,
                (Some(Outcome::Interrupted(failure())), crash, true),
                (Some(Outcome::Failed(failure())), crash, true),
                Some(WriteFailed),
            ),
            // The server read the request after the end, or it refused a process that was there.
            (
                Interrupted,
                (Some(Outcome::Refused(Refusal::ProcessEnded)), crash, true),
                (Some(refused()), crash, true),
                Some(Refused),
            ),
            // The dump was not finished at the end, or it was.
            (
                Interrupted,
                (Some(Outcome::Accepted), crash, true),
                (Some(written()), crash, true),
                None,
            ),
            (
                WriteFailed,
                (Some(Outcome::Failed(failure())), Some(7), true),
                (Some(Outcome::Accepted), Some(7), true),
                Some(Interrupted),
            ),
        ] {
            let of = |(request, code, served): &(Option<Outcome>, _, _)| {
                absence(request.as_ref(), *code, *served)
            };
            assert_eq!(of(&gives), Some(reason), "{gives:?}");
            assert_eq!(of(&does_not), close, "{does_not:?}");
            assert_ne!(close, Some(reason));
        }
    }

    #[test]
    fn a_crash_that_asked_has_its_own_request_and_a_panic_only_an_end_that_it_can_have_caused() {
        let request = |trigger, number, outcome, recorded| {
            let announcement = Announcement {
                trigger,
                pid: 1,
                thread_id: 2,
                process_start_time: 3,
                request_time: number,
                exception_code: 4,
            };
            let mut request = Request::new(announcement, String::new(), outcome);
            request.recorded = recorded;
            request
        };
        let crash = |number, outcome| request(Trigger::CrashHandler, number, outcome, false);
        let panic = |number, outcome| request(Trigger::PanicHook, number, outcome, false);
        let old_panic = |number| request(Trigger::PanicHook, number, written(), true);
        for (requests, code, number) in [
            (vec![], ACCESS_VIOLATION, None),
            (vec![panic(1, written())], 101, Some(1)),
            // The process caught the panic and then ended in order.
            (vec![panic(1, refused())], 0, None),
            // The panic could not unwind.
            (vec![panic(1, written())], FAST_FAIL, Some(1)),
            // The process went on after the panic and then crashed without asking.
            (vec![panic(1, written())], ACCESS_VIOLATION, None),
            (vec![old_panic(1)], FAST_FAIL, None),
            (vec![old_panic(1)], 101, None),
            (vec![old_panic(1), panic(2, refused())], 101, Some(2)),
            // The crash comes before a panic, whatever became of it.
            (
                vec![crash(1, refused()), panic(2, written())],
                ACCESS_VIOLATION,
                Some(1),
            ),
            (vec![crash(1, written()), panic(2, written())], 0, Some(1)),
            // Two threads crashed. The dump counts, and without one the last request.
            (
                vec![crash(1, written()), crash(2, Outcome::Accepted)],
                ACCESS_VIOLATION,
                Some(1),
            ),
            (
                vec![crash(1, refused()), crash(2, Outcome::Accepted)],
                ACCESS_VIOLATION,
                Some(2),
            ),
        ] {
            let found = request_of_the_end(&requests, Some(code));
            let found = found.map(|request| request.announcement.request_time);
            assert_eq!(found, number, "{code:X} {requests:?}");
        }
        let requests = [panic(1, written())];
        assert!(request_of_the_end(&requests, None).is_some());
    }
}
