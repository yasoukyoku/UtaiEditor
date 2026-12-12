// SPDX-License-Identifier: MIT OR Apache-2.0
#![cfg(windows)]
#![deny(clippy::undocumented_unsafe_blocks)]
mod support;
use std::{
    io,
    os::windows::io::AsRawHandle,
    thread,
    time::{Duration, Instant},
};
use utai_ipc::{
    pipe::*,
    transport::{DeadlineRead, DeadlineWrite},
};

fn pair() -> (PipeStream, PipeStream) {
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", Some("test")).unwrap();
    let client = connect(
        &name,
        "test",
        Some("guardian"),
        Some(Instant::now() + Duration::from_secs(5)),
    )
    .unwrap();
    let server = listener
        .accept(Some(Instant::now() + Duration::from_secs(5)))
        .unwrap()
        .unwrap();
    (client, server)
}
fn read_all(mut reader: PipeReader) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        let n = reader
            .read(&mut buffer, Some(Instant::now() + Duration::from_secs(10)))
            .unwrap();
        if n == 0 {
            return bytes;
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
}
#[test]
fn checked_names_and_random_run_isolation() {
    for bad in [
        "",
        "0123456789ABCDEF0123456789abcdef",
        "0123456789abcdef0123456789abcdeg",
        "0123456789abcdef0123456789abcdef0",
    ] {
        assert!(RunId::parse(bad).is_err());
    }
    let first = RunId::generate().unwrap();
    let second = RunId::generate().unwrap();
    assert_ne!(first, second);
    assert_eq!(RunId::parse(first.as_str()).unwrap(), first);
    for suffix in [
        PipeSuffix::Guardian,
        PipeSuffix::Core,
        PipeSuffix::Audio,
        PipeSuffix::AudioClock,
    ] {
        let name = PipeName::new(&first, suffix);
        assert_eq!(name.as_wide().last(), Some(&0));
    }
}
#[test]
fn blocked_read_does_not_block_write_and_closer_does_not_own_handle() {
    let _watchdog = support::Watchdog::new(
        "independent overlapped reads and writes",
        Duration::from_secs(20),
    );
    let (client, server) = pair();
    assert_eq!(client.peer_process_id(), std::process::id());
    assert_eq!(server.peer_process_id(), std::process::id());
    let (mut cr, mut cw, closer) = client.split();
    let (mut sr, mut sw, _) = server.split();
    let (reading, started) = std::sync::mpsc::channel();
    let reader = thread::spawn(move || {
        let mut byte = [0];
        reading.send(()).unwrap();
        assert_eq!(cr.read(&mut byte, None).unwrap(), 1);
        assert_eq!(byte, [9]);
        cr
    });
    // The client's read must already be pending when the client writes: on a handle
    // opened without FILE_FLAG_OVERLAPPED that read would hold the handle, the write
    // would never start, and the watchdog would end the test. The pause covers the
    // few microseconds between the signal and ReadFile.
    started.recv().unwrap();
    thread::sleep(Duration::from_millis(100));
    cw.write_all(&[7], Some(Instant::now() + Duration::from_secs(1)))
        .unwrap();
    let mut byte = [0];
    assert_eq!(sr.read(&mut byte, None).unwrap(), 1);
    assert_eq!(byte, [7]);
    sw.write_all(&[9], None).unwrap();
    let cr = reader.join().unwrap();
    drop((cr, cw));
    assert_eq!(
        sr.read(&mut byte, Some(Instant::now() + Duration::from_secs(1)))
            .unwrap(),
        0
    );
    closer.close();
    closer.close();
}
#[test]
fn completed_writes_survive_close_in_both_directions_and_before_accept() {
    let _watchdog = support::Watchdog::new("last pipe bytes", Duration::from_secs(30));
    let expected: Vec<_> = (0..60000).map(|i| (i % 251) as u8).collect();
    for direction in [false, true] {
        let (client, server) = pair();
        let (sender, receiver) = if direction {
            (client, server)
        } else {
            (server, client)
        };
        let (read, mut write, _) = sender.split();
        write.write_all(&expected, None).unwrap();
        drop((read, write));
        let (reader, _, _) = receiver.split();
        assert_eq!(read_all(reader), expected);
    }
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    let (reader, mut writer, _) = client.split();
    writer.write_all(&expected, None).unwrap();
    drop((reader, writer));
    let server = listener.accept(None).unwrap().unwrap();
    let (reader, _, _) = server.split();
    assert_eq!(read_all(reader), expected);
    println!("last-byte directions checked=3");
}
#[test]
fn accept_deadline_leaves_no_operation_owned_by_ended_thread() {
    let _watchdog = support::Watchdog::new("accept thread handover", Duration::from_secs(10));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let mut listener = thread::spawn(move || {
        assert!(
            listener
                .accept(Some(Instant::now() + Duration::from_millis(10)))
                .unwrap()
                .is_none()
        );
        listener
    })
    .join()
    .unwrap();
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    let server = thread::spawn(move || listener.accept(None).unwrap().unwrap())
        .join()
        .unwrap();
    drop((client, server));
}
#[test]
fn exclusive_first_instance_and_missing_pipe_errors() {
    let _watchdog = support::Watchdog::new("exclusive pipe name", Duration::from_secs(10));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Core);
    let error = connect(&name, "test", Some("core"), None).err().unwrap();
    assert_eq!(error.code, "IPC_CONNECTION_FAILED");
    assert_eq!(error.params["os_error"], 2);
    let mut listener = PipeListener::new(name.clone(), "core", None).unwrap();
    let error = PipeListener::new(name.clone(), "core", None).err().unwrap();
    assert_eq!(error.code, "IPC_CONNECTION_FAILED");
    assert_eq!(error.params["os_error"], 5);
    let client = connect(&name, "test", Some("core"), None).unwrap();
    let server = listener.accept(None).unwrap().unwrap();
    drop((client, server));
}
#[test]
fn normal_zero_byte_writes_preserve_data() {
    let _watchdog = support::Watchdog::new("empty pipe writes", Duration::from_secs(10));
    let (client, server) = pair();
    let (read, mut write, _) = client.split();
    write.write_all(b"one", None).unwrap();
    write.write_all(&[], None).unwrap();
    write.write_all(b"two", None).unwrap();
    drop((read, write));
    let (reader, _, _) = server.split();
    assert_eq!(read_all(reader), b"onetwo");
}
#[test]
fn closed_peer_write_is_broken_pipe_with_number_and_last_bytes_readable() {
    let _watchdog = support::Watchdog::new("broken write preserves reads", Duration::from_secs(10));
    let (client, server) = pair();
    let (r, mut w, _) = client.split();
    w.write_all(b"last", None).unwrap();
    drop((r, w));
    let (r, mut w, _) = server.split();
    let error = w.write_all(b"reply", None).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert!(os_error(&error).is_some());
    assert_eq!(read_all(r), b"last");
}
#[test]
fn simultaneous_mixed_size_duplex_traffic() {
    let _watchdog = support::Watchdog::new("64 MiB duplex pipe transfer", Duration::from_secs(120));
    let (client, server) = pair();
    let (cr, cw, _) = client.split();
    let (sr, sw, _) = server.split();
    fn send(mut w: PipeWriter, seed: u8) -> usize {
        let mut total = 0;
        let mut frames = 0;
        while total < 64 * 1024 * 1024 {
            let n = [31, 4093, 65521, 131071][frames % 4].min(64 * 1024 * 1024 - total);
            let bytes: Vec<_> = (0..n)
                .map(|i| (i as u8).wrapping_add(seed).wrapping_add(frames as u8))
                .collect();
            w.write_all(&bytes, None).unwrap();
            total += n;
            frames += 1;
        }
        frames
    }
    fn receive(mut r: PipeReader, seed: u8) -> usize {
        let mut total = 0;
        let mut frames = 0;
        while total < 64 * 1024 * 1024 {
            let n = [31, 4093, 65521, 131071][frames % 4].min(64 * 1024 * 1024 - total);
            let mut bytes = vec![0; n];
            let mut offset = 0;
            while offset < n {
                let read = r.read(&mut bytes[offset..], None).unwrap();
                assert_ne!(read, 0);
                offset += read;
            }
            assert!(
                bytes
                    .iter()
                    .enumerate()
                    .all(|(i, b)| *b == (i as u8).wrapping_add(seed).wrapping_add(frames as u8))
            );
            total += n;
            frames += 1;
        }
        frames
    }
    let a = thread::spawn(move || send(cw, 3));
    let b = thread::spawn(move || send(sw, 7));
    let c = thread::spawn(move || receive(cr, 7));
    let d = thread::spawn(move || receive(sr, 3));
    let sent_a = a.join().unwrap();
    let sent_b = b.join().unwrap();
    assert_eq!(c.join().unwrap(), sent_b);
    assert_eq!(d.join().unwrap(), sent_a);
    println!("duplex bytes each way=67108864, messages sent each way={sent_a},{sent_b}");
}

#[test]
fn successful_zero_length_system_read_is_retried() {
    use std::{os::windows::io::FromRawHandle, ptr, sync::atomic::Ordering};
    use windows_sys::Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{IO::OVERLAPPED, Pipes::*},
    };
    #[allow(
        dead_code,
        reason = "Descriptor-only helpers are exercised in the library tests"
    )]
    #[path = "../src/windows_security.rs"]
    mod security;
    let _watchdog = support::Watchdog::new("zero length system read", Duration::from_secs(20));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let descriptor = security::SecurityDescriptor::current_user().unwrap();
    let attributes = descriptor.attributes();
    // SAFETY: The checked name and live descriptor create the message-type control server.
    let raw = unsafe {
        CreateNamedPipeW(
            name.as_wide().as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_MESSAGE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            &attributes,
        )
    };
    assert_ne!(
        raw,
        INVALID_HANDLE_VALUE,
        "CreateNamedPipeW control: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    // SAFETY: A successful creation transfers unique ownership.
    let server = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(raw) };
    // SAFETY: This synchronous raw client exists only to exercise a zero-byte message write.
    let raw = unsafe {
        CreateFileW(
            name.as_wide().as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            ptr::null_mut(),
        )
    };
    assert_ne!(
        raw,
        INVALID_HANDLE_VALUE,
        "CreateFileW control: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    // SAFETY: A successful open transfers unique ownership.
    let client = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(raw) };
    // SAFETY: The zeroed operation is used only for the already-connected immediate outcome.
    let mut overlapped: OVERLAPPED = unsafe { std::mem::zeroed() };
    // SAFETY: The client is already connected; no connect remains pending on ERROR_PIPE_CONNECTED.
    assert_eq!(
        // SAFETY: This is the already-connected immediate result with live storage.
        unsafe { ConnectNamedPipe(server.as_raw_handle(), &mut overlapped) },
        0
    );
    assert_eq!(
        io::Error::last_os_error().raw_os_error(),
        Some(ERROR_PIPE_CONNECTED as i32)
    );
    let stream = PipeStream::from_handle(server, true).unwrap();
    let (mut reader, _, _) = stream.split();
    let counter = reader.zero_read_counter();
    let receive = thread::spawn(move || {
        let mut buffer = [0; 4];
        let n = reader.read(&mut buffer, None).unwrap();
        (n, buffer)
    });
    let mut written = 0;
    // SAFETY: A synchronous zero-byte message write needs no data buffer or OVERLAPPED.
    assert_ne!(
        // SAFETY: This synchronous write uses a live handle and buffer until completion.
        unsafe {
            WriteFile(
                client.as_raw_handle(),
                ptr::null(),
                0,
                &mut written,
                ptr::null_mut(),
            )
        },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while counter.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
    }
    assert!(
        counter.load(Ordering::Relaxed) >= 1,
        "no successful zero-byte system read observed"
    );
    // SAFETY: The four-byte buffer remains live until the synchronous write returns.
    assert_ne!(
        // SAFETY: This synchronous write uses a live handle and buffer until completion.
        unsafe {
            WriteFile(
                client.as_raw_handle(),
                b"data".as_ptr(),
                4,
                &mut written,
                ptr::null_mut(),
            )
        },
        0
    );
    let (n, data) = receive.join().unwrap();
    assert_eq!(n, 4);
    assert_eq!(&data, b"data");
    println!(
        "successful zero-byte system reads={}",
        counter.load(Ordering::Relaxed)
    );
}

#[test]
fn client_closed_without_writing_is_an_ordinary_empty_connection() {
    let _watchdog = support::Watchdog::new("empty pre-accept connection", Duration::from_secs(10));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    drop(connect(&name, "test", Some("guardian"), None).unwrap());
    let stream = listener.accept(None).unwrap().unwrap();
    let (mut reader, _, _) = stream.split();
    assert_eq!(reader.read(&mut [0], None).unwrap(), 0);
}
