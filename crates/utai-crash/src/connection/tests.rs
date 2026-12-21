// SPDX-License-Identifier: GPL-3.0-or-later
//! Servers that do what minidumper's does not, or not on request. The tests with that one are in `channel/tests.rs`.
use super::*;
use crate::{
    channel::ask,
    support::{DEADLINE, socket_path, within_deadline},
};
use std::{
    env, fs, ptr,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinSock::{accept, bind, listen};

/// The answer of a server that dealt with a request.
const ACKNOWLEDGEMENT: [u8; ACKNOWLEDGEMENT_BYTES] = [1, 0, 0, 0, 0, 0, 0, 0];

struct Listener(Connection);

impl Listener {
    fn new(address: &Address) -> Self {
        start_winsock().unwrap();
        // SAFETY: The call takes no pointer.
        let listener = Connection(unsafe { socket(AF_UNIX.into(), SOCK_STREAM, 0) });
        let size = size_of::<SOCKADDR_UN>() as i32;
        // SAFETY: The socket is open, and the address is a whole SOCKADDR_UN, whose size is passed.
        let listens = unsafe {
            bind(listener.0, (&raw const address.0).cast(), size) == 0 && listen(listener.0, 1) == 0
        };
        assert!(listens, "{}", last_error());
        Self(listener)
    }

    /// Waits for a client. It never gets to see one that is gone already.
    fn accept(&self) -> Connection {
        // SAFETY: The socket is open, and nobody asks for the address of the client.
        Connection(unsafe { accept(self.0.0, ptr::null_mut(), ptr::null_mut()) })
    }
}

fn answer(client: &Connection, part: &[u8]) {
    // The client may be gone already.
    // SAFETY: The pointer and the length are those of the slice.
    unsafe { send(client.0, part.as_ptr(), part.len() as i32, 0) };
}

/// Runs the server and the client against each other, each with a deadline. The server gets something to wait for until
/// the client is done. It must not use `recv` for that: Windows now and then does not wake a wait that began in the
/// moment in which the other end closed.
fn meet<S: Send + 'static, C: Send + 'static>(
    server: impl FnOnce(Listener, Receiver<()>) -> S + Send + 'static,
    client: impl FnOnce(&Address) -> C + Send + 'static,
) -> (S, C) {
    let path = socket_path(&env::temp_dir());
    let address = Address::new(path.as_ref()).unwrap();
    let listener = Listener::new(&address);
    let (done, client_is_done) = mpsc::channel();
    let server = thread::spawn(move || server(listener, client_is_done));
    let result = within_deadline(move || client(&address));
    drop(done);
    let served = within_deadline(move || server.join()).unwrap();
    fs::remove_file(path).unwrap();
    (served, result)
}

/// Asks a server that answers with these parts, each after a pause, and then keeps the connection open.
fn request(parts: Vec<(Duration, Vec<u8>)>, wait_ms: u32) -> (DumpOutcome, Duration) {
    let server = |listener: Listener, client_is_done: Receiver<()>| {
        let client = listener.accept();
        for (pause, part) in parts {
            thread::sleep(pause);
            answer(&client, &part);
        }
        let _ = client_is_done.recv_timeout(DEADLINE);
    };
    let client = move |address: &Address| {
        let connection = Connection::open(address).unwrap();
        let begin = Instant::now();
        let outcome = connection.request(b"frame", wait_ms);
        (outcome, begin.elapsed())
    };
    meet(server, client).1
}

#[test]
fn an_answer_may_come_in_parts() {
    let pause = Duration::from_millis(50);
    let parts = vec![
        (Duration::ZERO, ACKNOWLEDGEMENT[..3].to_vec()),
        (pause, ACKNOWLEDGEMENT[3..].to_vec()),
    ];
    assert_eq!(request(parts, 20_000).0, DumpOutcome::Acknowledged);
}

#[test]
fn the_limit_holds_for_all_parts_together() {
    let late = Duration::from_millis(1000);
    let parts = vec![(late, ACKNOWLEDGEMENT[..3].to_vec())];
    let (outcome, time) = request(parts, 1200);
    assert_eq!(outcome, DumpOutcome::TimedOut);
    // A limit that began again with each part would end after 2200 ms.
    let limits = Duration::from_millis(1180)..Duration::from_millis(2000);
    assert!(limits.contains(&time), "{time:?}");
}

#[test]
fn another_message_is_no_acknowledgement() {
    let parts = vec![(Duration::ZERO, vec![2, 0, 0, 0, 0, 0, 0, 0])];
    assert_eq!(request(parts, 20_000).0, DumpOutcome::ConnectionLost);
}

/// A server that ends closes its connections before it stops to listen. A client that connects again at once would only
/// reach the same server and lose its one new try.
#[test]
fn a_new_try_leaves_an_ending_server_time_to_go() {
    let server = |listener: Listener, client_is_done: Receiver<()>| {
        let first = listener.accept();
        // Long enough for the client to wait for its answer.
        thread::sleep(Duration::from_millis(50));
        let closed = Instant::now();
        drop(first);
        let second = listener.accept();
        let time = closed.elapsed();
        answer(&second, &ACKNOWLEDGEMENT);
        let _ = client_is_done.recv_timeout(DEADLINE);
        time
    };
    let (time, outcome) = meet(server, |address| ask(address, None, b"frame", 20_000, drop));
    assert_eq!(outcome, DumpOutcome::Acknowledged);
    assert!(time >= Duration::from_millis(5), "{time:?}");
}
