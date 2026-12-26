// SPDX-License-Identifier: MIT OR Apache-2.0
#![cfg(windows)]
mod support;
use std::{
    io,
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    pipe::*,
    transport::{DeadlineRead, DeadlineWrite},
};
// Keep independent checks running after a failed check; its original panic still fails the binary.
static SERIAL: Mutex<()> = Mutex::new(());
fn pair() -> (PipeStream, PipeStream) {
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    let server = listener.accept(None).unwrap().unwrap();
    (client, server)
}
/// The coarse case: data before, near and after a 20 ms deadline. It rarely lands in
/// the microseconds between an expired wait and the cancellation; the narrow window
/// is covered by pipe_read_race.rs.
#[test]
fn cancelled_read_racing_with_data_never_loses_bytes() {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let _watchdog = support::Watchdog::new("read deadline race", Duration::from_secs(240));
    // On a busy machine all rounds may end on the same side of the deadline, so each side has one read that cannot end on
    // the other.
    let (client, server) = pair();
    let (mut reader, _, _) = client.split();
    let (_, mut writer, _) = server.split();
    let mut bytes = [0; 4];
    let write = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        writer.write_all(b"here", None).unwrap();
        writer
    });
    let far = Some(Instant::now() + Duration::from_secs(60));
    assert_eq!(reader.read(&mut bytes, far).unwrap(), 4);
    assert_eq!(&bytes, b"here");
    let mut writer = write.join().unwrap();
    let error = reader
        .read(&mut bytes, Some(Instant::now() + Duration::from_millis(20)))
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    writer.write_all(b"late", None).unwrap();
    assert_eq!(reader.read(&mut bytes, None).unwrap(), 4);
    assert_eq!(&bytes, b"late");
    let mut completed = 0;
    let mut expired = 0;
    for delay in (0..=40).step_by(2).cycle().take(84) {
        let (client, server) = pair();
        let (mut reader, _, _) = client.split();
        let (_, mut writer, _) = server.split();
        let write = thread::spawn(move || {
            thread::sleep(Duration::from_millis(delay));
            writer.write_all(b"data", None).unwrap();
        });
        let mut bytes = [0; 4];
        let result = reader.read(&mut bytes, Some(Instant::now() + Duration::from_millis(20)));
        match result {
            Ok(n) => {
                assert_eq!(n, 4);
                assert_eq!(&bytes, b"data");
                completed += 1;
            }
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::TimedOut);
                assert_eq!(reader.read(&mut bytes, None).unwrap(), 4);
                assert_eq!(&bytes, b"data");
                expired += 1;
            }
        }
        write.join().unwrap();
    }
    println!("read deadline race: completed={completed}, expired={expired}");
    assert_eq!(completed + expired, 84);
}
#[test]
fn close_releases_blocked_operations_and_between_read_races() {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let _watchdog = support::Watchdog::new("close cancellation rounds", Duration::from_secs(240));
    let mut fast = 0;
    let mut rounds = 0;
    for _ in 0..300 {
        let (client, server) = pair();
        let (mut reader, _, closer) = client.split();
        let (_, mut writer, _) = server.split();
        let (ready, rx) = mpsc::channel();
        writer.write_all(b"x", None).unwrap();
        let operation = thread::spawn(move || {
            let mut byte = [0];
            assert_eq!(reader.read(&mut byte, None).unwrap(), 1);
            ready.send(()).unwrap();
            reader.read(&mut byte, None).unwrap_err().kind()
        });
        rx.recv().unwrap();
        let started = Instant::now();
        closer.close();
        closer.close();
        assert_eq!(operation.join().unwrap(), io::ErrorKind::Interrupted);
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(2));
        if elapsed <= Duration::from_millis(100) {
            fast += 1;
        }
        rounds += 1;
    }
    for write_case in [false, true] {
        let (client, _server) = pair();
        let (mut reader, mut writer, closer) = client.split();
        let (ready, rx) = mpsc::channel();
        let operation = thread::spawn(move || {
            ready.send(()).unwrap();
            if write_case {
                writer
                    .write_all(&vec![1; 1024 * 1024], None)
                    .unwrap_err()
                    .kind()
            } else {
                reader.read(&mut [0], None).unwrap_err().kind()
            }
        });
        rx.recv().unwrap();
        thread::sleep(Duration::from_millis(5));
        let started = Instant::now();
        closer.close();
        assert_eq!(operation.join().unwrap(), io::ErrorKind::Interrupted);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Core);
    let mut listener = PipeListener::new(name, "core", None).unwrap();
    let closer = listener.closer();
    let (ready, rx) = mpsc::channel();
    let accept = thread::spawn(move || {
        ready.send(()).unwrap();
        listener.accept(None).err().unwrap()
    });
    rx.recv().unwrap();
    thread::sleep(Duration::from_millis(5));
    let started = Instant::now();
    closer.close();
    assert_eq!(accept.join().unwrap().code, "IPC_CONNECTION_FAILED");
    assert!(started.elapsed() < Duration::from_secs(1));
    println!(
        "close/read races: rounds={rounds}, within 100 ms={fast}, blocked read/write/accept=3"
    );
    assert!(fast * 10 >= rounds * 9);
}

#[test]
fn busy_connect_deadline_is_a_distinct_numeric_timeout() {
    let _serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
    let _watchdog = support::Watchdog::new("busy pipe connect deadline", Duration::from_secs(60));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Audio);
    let _listener = PipeListener::new(name.clone(), "audio", None).unwrap();
    let _first = connect(&name, "core", Some("audio"), None).unwrap();
    let start = Instant::now();
    let error = connect(
        &name,
        "core",
        Some("audio"),
        Some(start + Duration::from_millis(20)),
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "IPC_TIMEOUT", "{error:?}");
    assert_eq!(error.params["component"], "audio");
    assert_eq!(error.params["timeout_ms"], 20);
    assert!(start.elapsed() < Duration::from_secs(1));
}
