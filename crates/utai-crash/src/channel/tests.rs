// SPDX-License-Identifier: GPL-3.0-or-later
//! The client against minidumper's server, inside this process. The server is told to write no dump here, because a
//! process that dumps itself can stop for good.
use super::*;
use crate::{
    Probe,
    support::{Answer, TestServer, socket_path, within_deadline},
};
use minidumper::{Server, SocketName};
use std::{
    env,
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use utai_crash_format::{
    ANNOUNCEMENT_TEXT_MAX, Announcement, SOCKET_PATH_MAX_BYTES, Trigger, crash_frame, panic_frame,
};
use windows_sys::Win32::{
    Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT},
    Networking::WinSock::{WSAECONNREFUSED, WSAEINVAL, WSAENAMETOOLONG},
};

fn announcement(code: u32) -> Announcement {
    Announcement {
        trigger: Trigger::CrashHandler,
        pid: 11,
        thread_id: 22,
        process_start_time: 33,
        request_time: u64::from(code),
        exception_code: code,
    }
}

fn frame(code: u32) -> Vec<u8> {
    crash_frame(&announcement(code), 44).to_vec()
}

/// The codes of the announcements that reached the server, and the number of requests.
fn seen(server: &TestServer) -> (Vec<u32>, usize) {
    let seen = server.seen();
    let codes = seen.announced.iter().map(|(a, _)| a.exception_code);
    (codes.collect(), seen.requests)
}

fn server(answers: &[Answer]) -> (TestServer, Link) {
    let server = TestServer::start(&env::temp_dir(), answers);
    let link = Link::new();
    assert_eq!(link.open(server.path.as_ref()), Channel::Connected);
    (server, link)
}

/// Runs the request with a deadline of its own and measures it.
fn timed(link: &'static Link, frame: Vec<u8>, wait_ms: u32) -> (DumpOutcome, Duration) {
    within_deadline(move || {
        let begin = Instant::now();
        let outcome = link.request(&frame, wait_ms);
        (outcome, begin.elapsed())
    })
}

/// How often a test measures a time, because the machine can hold any one round up.
const ROUNDS: usize = 3;

/// The shortest of several requests, which must all end with this outcome.
fn least(request: impl Fn() -> (DumpOutcome, Duration), expected: DumpOutcome) -> Duration {
    let time = |_| {
        let (outcome, time) = request();
        assert_eq!(outcome, expected);
        time
    };
    (0..ROUNDS).map(time).min().unwrap()
}

fn leaked(link: Link) -> &'static Link {
    Box::leak(Box::new(link))
}

#[test]
fn a_request_brings_its_announcement_and_gets_its_answer() {
    let (server, link) = server(&[Answer::NoDump]);
    let outcome = timed(leaked(link), frame(1), DUMP_WAIT_MS).0;
    assert_eq!(outcome, DumpOutcome::Acknowledged);
    let seen = server.seen();
    assert_eq!(seen.announced, [(announcement(1), String::new())]);
    assert_eq!(seen.requests, 1);
}

#[test]
fn a_request_goes_over_the_connection_of_the_start() {
    let (server, link) = server(&[Answer::NoDump]);
    // Nobody can connect to the server any more.
    let moved = server.path.clone() + "x";
    fs::rename(&server.path, &moved).unwrap();
    let outcome = timed(leaked(link), frame(1), DUMP_WAIT_MS).0;
    fs::remove_file(moved).unwrap();
    assert_eq!(outcome, DumpOutcome::Acknowledged);
}

#[test]
fn a_silent_server_holds_a_request_for_its_limit_only() {
    let text = "x".repeat(ANNOUNCEMENT_TEXT_MAX);
    for frame in [frame(1), panic_frame(&announcement(1), &text, 44)] {
        let path = socket_path(&env::temp_dir());
        // It listens and never accepts.
        let _silent = Server::with_name(SocketName::path(&path)).unwrap();
        let link = leaked(Link::new());
        assert_eq!(link.open(path.as_ref()), Channel::Connected);
        let (outcome, time) = timed(link, frame, 300);
        assert_eq!(outcome, DumpOutcome::TimedOut);
        // The clock of the limit moves in steps of 16 ms.
        let limits = Duration::from_millis(280)..Duration::from_millis(1300);
        assert!(limits.contains(&time), "{time:?}");
        assert_eq!(link.waiting.load(Ordering::Relaxed), INVALID_SOCKET);
    }
}

#[test]
fn a_limit_of_zero_is_no_wait_without_a_limit() {
    let path = socket_path(&env::temp_dir());
    let _silent = Server::with_name(SocketName::path(&path)).unwrap();
    let link = leaked(Link::new());
    assert_eq!(link.open(path.as_ref()), Channel::Connected);
    assert_eq!(timed(link, frame(1), 0).0, DumpOutcome::TimedOut);
}

#[test]
fn an_answer_that_came_too_late_is_not_taken_for_the_next_one() {
    let hold = Duration::from_millis(1500);
    let (server, link) = server(&[Answer::NoDumpAfter(hold), Answer::NoDump]);
    let link = leaked(link);
    assert_eq!(timed(link, frame(1), 300).0, DumpOutcome::TimedOut);
    // The server still works on the first request. Its answer would reach a second one on the same connection, and the
    // server would never see that one.
    assert_eq!(
        timed(link, frame(2), DUMP_WAIT_MS).0,
        DumpOutcome::Acknowledged
    );
    assert_eq!(seen(&server), (vec![1, 2], 2));
}

#[test]
fn a_connection_that_breaks_is_replaced_once() {
    let (once, link) = server(&[Answer::Restart, Answer::NoDump]);
    assert_eq!(
        timed(leaked(link), frame(1), DUMP_WAIT_MS).0,
        DumpOutcome::Acknowledged
    );
    assert_eq!(seen(&once), (vec![1, 1], 2));

    let (twice, link) = server(&[Answer::Restart, Answer::Restart]);
    assert_eq!(
        timed(leaked(link), frame(2), DUMP_WAIT_MS).0,
        DumpOutcome::ConnectionLost
    );
    assert_eq!(seen(&twice), (vec![2, 2], 2));
}

/// The server takes 20 ms for its end, and the pause before the new try takes 10 to 16 ms.
#[test]
fn a_new_try_comes_after_a_short_pause() {
    let (server, link) = server(&[Answer::Restart, Answer::NoDump].repeat(ROUNDS));
    let link = leaked(link);
    let time = least(
        || timed(link, frame(1), DUMP_WAIT_MS),
        DumpOutcome::Acknowledged,
    );
    assert!(time < Duration::from_millis(150), "{time:?}");
    assert_eq!(seen(&server).1, 2 * ROUNDS);
}

#[test]
fn every_request_has_a_connection_of_its_own() {
    let (server, link) = server(&[Answer::NoDump; 3]);
    let link = leaked(link);
    for code in 1..=3 {
        assert_eq!(
            timed(link, frame(code), DUMP_WAIT_MS).0,
            DumpOutcome::Acknowledged
        );
    }
    assert_eq!(seen(&server), (vec![1, 2, 3], 3));
}

#[test]
fn a_server_that_is_not_there_costs_a_short_time() {
    let link = leaked(Link::new());
    let path = socket_path(&env::temp_dir());
    let refused = Channel::Refused {
        call: "connect",
        os_error: WSAECONNREFUSED,
    };
    assert_eq!(link.open(path.as_ref()), refused);
    let time = |wait_ms| {
        least(
            || timed(link, frame(1), wait_ms),
            DumpOutcome::ConnectionLost,
        )
    };
    let (whole, short) = (time(DUMP_WAIT_MS), time(50));
    let limits = Duration::from_millis(200)..Duration::from_millis(500);
    assert!(limits.contains(&whole), "{whole:?}");
    // The limit of the request is the smaller one here.
    assert!(short < Duration::from_millis(200), "{short:?}");
}

/// Every 10 ms for 250 ms. `Sleep` takes up to 16 ms for that, so there are 15 to 25 tries when nothing holds the thread
/// up.
#[test]
fn a_refused_connection_is_tried_again_at_intervals() {
    let count = || {
        within_deadline(|| {
            let mut tries = 0;
            let done: Option<()> = repeat(&Deadline::new(DUMP_WAIT_MS), CONNECT_WAIT_MS, || {
                tries += 1;
                None
            });
            assert_eq!(done, None);
            tries
        })
    };
    let most = (0..ROUNDS).map(|_| count()).max().unwrap();
    assert!((10..=30).contains(&most), "{most}");
}

#[test]
fn a_connection_is_made_as_soon_as_a_server_comes_back() {
    let path = socket_path(&env::temp_dir());
    let later = thread::spawn({
        let path = path.clone();
        move || {
            thread::sleep(Duration::from_millis(100));
            TestServer::start_at(path, &env::temp_dir(), &[Answer::NoDump])
        }
    });
    let outcome = within_deadline(move || {
        start_winsock().unwrap();
        let address = Address::new(path.as_ref()).unwrap();
        let limit = Deadline::new(20_000);
        let connection = connect(&address, &limit, 20_000).unwrap();
        connection.exchange(&frame(1), &limit)
    });
    assert_eq!(outcome, DumpOutcome::Acknowledged);
    assert_eq!(seen(&later.join().unwrap()), (vec![1], 1));
}

#[test]
fn only_a_path_that_the_server_takes_as_well_is_an_address() {
    let folder = env::temp_dir().into_os_string().into_string().unwrap();
    let start = socket_path(Path::new(&folder));
    let path = |bytes: usize| start.clone() + &"x".repeat(bytes - start.len());
    let longest = path(SOCKET_PATH_MAX_BYTES);
    let _server = Server::with_name(SocketName::path(&longest)).unwrap();
    assert_eq!(Link::new().open(longest.as_ref()), Channel::Connected);
    assert_eq!(Connection::probe(longest.as_ref()), Probe::Live);

    let too_long = path(SOCKET_PATH_MAX_BYTES + 1);
    assert!(Server::with_name(SocketName::path(&too_long)).is_err());
    let half_of_a_pair = OsString::from_wide(&[0x43, 0xD800]);
    for (bad, bytes, error) in [
        (OsString::from(too_long), 108, WSAENAMETOOLONG),
        (OsString::new(), 0, WSAEINVAL),
        (OsString::from("a\0b"), 3, WSAEINVAL),
        (half_of_a_pair, 4, WSAEINVAL),
    ] {
        let link = Link::new();
        let path = bad.to_string_lossy().into_owned();
        assert_eq!(link.open(&bad), Channel::BadPath { path, bytes });
        assert_eq!(link.request(&frame(1), 1), DumpOutcome::NoChannel);
        assert_eq!(Connection::connect(&bad).unwrap_err(), error, "{bad:?}");
        assert_eq!(Connection::probe(&bad), Probe::Other(error), "{bad:?}");
    }
}

#[test]
fn a_probe_tells_a_server_from_what_one_left_behind() {
    let path = socket_path(&env::temp_dir());
    assert_eq!(Connection::probe(path.as_ref()), Probe::Refused);
    let server = Server::with_name(SocketName::path(&path)).unwrap();
    assert_eq!(Connection::probe(path.as_ref()), Probe::Live);
    // The end of the server takes the file away under its own name only.
    let left = path.clone() + "x";
    fs::rename(&path, &left).unwrap();
    assert_eq!(Connection::probe(left.as_ref()), Probe::Live);
    drop(server);
    assert_eq!(Connection::probe(left.as_ref()), Probe::Refused);
    fs::remove_file(&left).unwrap();
}

#[test]
fn a_child_does_not_inherit_the_socket() {
    let path = socket_path(&env::temp_dir());
    let _server = Server::with_name(SocketName::path(&path)).unwrap();
    let connection = Connection::connect(path.as_ref()).unwrap();
    let mut flags = HANDLE_FLAG_INHERIT;
    // SAFETY: The socket is open as long as the connection, and the number is live and writable.
    let known = unsafe {
        let raw = connection.into_raw();
        let known = GetHandleInformation(raw as _, &mut flags);
        drop(Connection::from_raw(raw));
        known
    };
    assert_ne!(known, 0);
    assert_eq!(flags & HANDLE_FLAG_INHERIT, 0);
}
