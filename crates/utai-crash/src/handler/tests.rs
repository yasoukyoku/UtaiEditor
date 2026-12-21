// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use crate::{
    Channel,
    support::{Answer, DEADLINE, TestServer, socket_path, within_deadline},
};
use std::{
    env, ptr,
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SEM_NOGPFAULTERRORBOX};

/// For the tests that call `report_crash`, which sets the error mode of the whole process.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stands for a crash. No thread of this process has crashed.
fn crash() -> CrashContext {
    CrashContext {
        exception_pointers: ptr::null(),
        exception_code: 0xC000_0005_u32.cast_signed(),
        process_id: 1,
        thread_id: 2,
    }
}

/// A second thread that crashes while the first one waits goes straight to Windows, so the mode has to be there already
/// when the request is on its way.
#[test]
fn a_crash_sets_the_error_mode_again_before_it_asks() {
    let _turn = turn();
    let hold = Duration::from_millis(500);
    let server = TestServer::start(&env::temp_dir(), &[Answer::NoDumpAfter(hold)]);
    let link = Link::new();
    assert_eq!(link.open(server.path.as_ref()), Channel::Connected);
    // Stands for the change of a library. It keeps Windows Error Reporting off as well, so that a mistake here leaves no
    // report. 0x10 has no meaning, but Windows keeps it, so it shows whether the whole mode is replaced.
    // SAFETY: The call has no conditions.
    unsafe { SetErrorMode(SEM_NOGPFAULTERRORBOX | 0x10) };
    let crashes = thread::spawn(move || report_crash(&link, &crash()));
    let begin = Instant::now();
    while server.seen().announced.is_empty() {
        assert!(begin.elapsed() < DEADLINE, "no request came");
        thread::sleep(Duration::from_millis(1));
    }
    // The server works on the request now.
    // SAFETY: The call has no conditions.
    assert_eq!(unsafe { GetErrorMode() }, ERROR_MODE);
    let outcome = within_deadline(move || crashes.join()).unwrap();
    assert_eq!(outcome, DumpOutcome::Acknowledged);
}

/// The most stack that a request may take, with everything that Windows does below our own frames. Measured: 4.1 KB in a
/// debug build and 3 KB in a release build, both for a request that has to connect.
///
/// A thread that overflowed its stack has what its guarantee leaves, about 19 KB for the main thread and the threads of
/// the standard library. A thread that native code made has no guarantee: about 7 KB were left there in a debug build and
/// 8 KB in a release build.
const STACK_MAX: usize = if cfg!(debug_assertions) { 6 } else { 4 } * 1024;

const PAINT: u8 = 0xC5;

/// Fills a part of the stack below the caller and gives its place.
#[inline(never)]
fn paint() -> std::ops::Range<usize> {
    let mut room = [0_u8; 64 * 1024];
    for byte in &mut room {
        // SAFETY: The byte is live. The write must not be left out, although nobody reads the array.
        unsafe { ptr::write_volatile(byte, PAINT) };
    }
    let place = room.as_ptr_range();
    place.start.expose_provenance()..place.end.expose_provenance()
}

/// The bytes of stack from the caller's frame down to the lowest one that the work wrote.
#[inline(never)]
fn stack_use(work: impl FnOnce()) -> usize {
    let painted = paint();
    work();
    let untouched = |at: &usize| {
        // SAFETY: The page belongs to the stack of this thread, and `paint` made it present.
        let byte = unsafe { ptr::with_exposed_provenance::<u8>(*at).read_volatile() };
        byte == PAINT
    };
    painted.len() - painted.clone().take_while(untouched).count()
}

/// The stack that a crash takes for its request, which must end with this outcome. The least of three crashes counts,
/// because Windows now and then takes about 1 KB more for a moment.
fn request(link: impl Fn() -> Link, outcome: DumpOutcome) -> usize {
    let used = |link: Link| {
        within_deadline(move || {
            let crash = crash();
            let mut got = None;
            let used = stack_use(|| got = Some(report_crash(&link, &crash)));
            assert_eq!(got, Some(outcome));
            used
        })
    };
    (0..3).map(|_| used(link())).min().unwrap()
}

#[test]
fn a_request_needs_little_stack() {
    let _turn = turn();
    let mut answers = vec![Answer::NoDump; 3];
    answers.extend([Answer::Restart, Answer::NoDump].repeat(3));
    let server = TestServer::start(&env::temp_dir(), &answers);
    let connected = || {
        let link = Link::new();
        assert_eq!(link.open(server.path.as_ref()), Channel::Connected);
        link
    };
    let answered = request(connected, DumpOutcome::Acknowledged);
    let connected_again = request(connected, DumpOutcome::Acknowledged);
    let path = socket_path(&env::temp_dir());
    let alone = || {
        let link = Link::new();
        link.open(path.as_ref());
        link
    };
    let nobody_listens = request(alone, DumpOutcome::ConnectionLost);
    let without_channel = request(Link::new, DumpOutcome::NoChannel);
    let used = [answered, connected_again, nobody_listens, without_channel];
    println!("bytes of stack: {used:?}");
    assert!(used.iter().all(|bytes| *bytes < STACK_MAX), "{used:?}");
}
