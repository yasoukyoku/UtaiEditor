// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use serde_json::Value as Json;
use std::{io, os::windows::io::FromRawHandle, time::Duration};
use utai_ipc::{
    pipe::{PipeListener, PipeStream},
    transport::{DeadlineRead, DeadlineWrite},
};

fn parsed(text: &str) -> Json {
    serde_json::from_str(text).expect("the module gives JSON")
}
fn deadline() -> Option<Instant> {
    Some(Instant::now() + Duration::from_secs(5))
}
/// A fresh run id and a listener of its core pipe, as core makes it.
fn core_listener() -> (RunId, PipeListener) {
    listener(CORE, PipeSuffix::Core)
}
fn listener(server: &str, suffix: PipeSuffix) -> (RunId, PipeListener) {
    let run = RunId::generate().unwrap();
    let listener = PipeListener::new(PipeName::new(&run, suffix), server, Some(SHELL)).unwrap();
    (run, listener)
}
fn never_opened(_: HANDLE) -> c_int {
    panic!("uv_open_osfhandle was called after a refusal")
}
/// Whether the client end of the next connection of `listener` is already closed: its first read ends at once.
fn client_closed(listener: &mut PipeListener) -> bool {
    let (mut reader, _, _) = listener.accept(deadline()).unwrap().unwrap().split();
    reader.read(&mut [0], deadline()).unwrap() == 0
}

#[test]
fn success_and_error_have_their_json_shapes() {
    assert_eq!(
        parsed(&success(7, 4242)),
        json!({"fd": 7, "serverPid": 4242})
    );
    let error = connection_failed(CORE, 2, "CreateFileW: Win32 2");
    assert_eq!(
        parsed(&failure(&error)),
        json!({"error": {
            "code": "IPC_CONNECTION_FAILED",
            "params": {"component": "core", "os_error": 2},
            "englishDetail": "CreateFileW: Win32 2",
        }})
    );
    let back: ErrorObject =
        serde_json::from_value(parsed(&failure(&error))["error"].clone()).unwrap();
    assert_eq!(back, error);
}

/// What an argument gives that is not one of those that `connect` takes.
fn refused(detail: &str) -> Json {
    json!({"error": {
        "code": "IPC_FRAME_MALFORMED",
        "params": {"component": "shell"},
        "englishDetail": detail,
    }})
}

#[test]
fn a_run_id_that_does_not_parse_is_malformed_and_opens_nothing() {
    let digits = "run id must be 32 lowercase hexadecimal digits";
    for text in [
        "",
        "not a run id",
        "0123456789ABCDEF0123456789ABCDEF",
        "0123456789abcdef0123456789abcdef0",
    ] {
        assert_eq!(
            parsed(&connect_result(Some(text), Some(CORE), never_opened)),
            refused(digits),
            "{text:?}"
        );
    }
    assert_eq!(
        parsed(&connect_result(None, Some(CORE), never_opened)),
        refused("run id must be a string")
    );
}

/// Audio's pipe for commands is there, but a shell has no business on it.
#[test]
fn only_the_pipes_of_core_of_the_guardian_and_of_the_clock_have_a_name() {
    let (run, _audio) = listener(AUDIO, PipeSuffix::Audio);
    for pipe in [None, Some(""), Some("audio"), Some("Core"), Some("core ")] {
        assert_eq!(
            parsed(&connect_result(Some(run.as_str()), pipe, never_opened)),
            refused("the pipe must be core, guardian or audio-clock"),
            "{pipe:?}"
        );
    }
}

#[test]
fn a_missing_pipe_is_connection_failed_with_win32_2() {
    let run = RunId::generate().unwrap();
    for (pipe, peer) in [(CORE, CORE), (GUARDIAN, GUARDIAN), (AUDIO_CLOCK, AUDIO)] {
        assert_eq!(
            parsed(&connect_result(
                Some(run.as_str()),
                Some(pipe),
                never_opened
            )),
            json!({"error": {
                "code": "IPC_CONNECTION_FAILED",
                "params": {"component": peer, "os_error": 2},
                "englishDetail": "CreateFileW: Win32 2",
            }})
        );
    }
}

/// The only instance of the pipe is taken, so the one attempt meets a busy pipe; the deadline is the attempt's start.
#[test]
fn a_busy_pipe_is_a_timeout_at_once() {
    let (run, _listener) = core_listener();
    let name = PipeName::new(&run, PipeSuffix::Core);
    let _first = connect_handle(&name, SHELL, Some(CORE), deadline()).unwrap();
    assert_eq!(
        parsed(&connect_result(
            Some(run.as_str()),
            Some(CORE),
            never_opened
        )),
        json!({"error": {
            "code": "IPC_TIMEOUT",
            "params": {"component": "core", "timeout_ms": 0},
            "englishDetail": "pipe connect deadline exceeded",
        }})
    );
}

/// The descriptor and the server's pid come back, and the handle is left open for the descriptor's owner.
#[test]
fn an_open_pipe_gives_the_descriptor_and_the_server_pid() {
    for (pipe, peer, suffix) in [
        (CORE, CORE, PipeSuffix::Core),
        (GUARDIAN, GUARDIAN, PipeSuffix::Guardian),
        (AUDIO_CLOCK, AUDIO, PipeSuffix::AudioClock),
    ] {
        let (run, mut listener) = listener(peer, suffix);
        let mut given = None;
        let text = connect_result(Some(run.as_str()), Some(pipe), |handle| {
            // SAFETY: Like the C runtime, the stand-in for uv_open_osfhandle takes over the handle it is given.
            given = Some(unsafe { OwnedHandle::from_raw_handle(handle) });
            5
        });
        assert_eq!(
            parsed(&text),
            json!({"fd": 5, "serverPid": std::process::id()}),
            "{pipe}"
        );
        let server = listener.accept(deadline()).unwrap().unwrap();
        let (_, mut writer, _) = PipeStream::from_handle(given.unwrap(), false)
            .unwrap()
            .split();
        writer.write_all(b"x", deadline()).unwrap();
        let (mut reader, _, _) = server.split();
        assert_eq!(reader.read(&mut [0], deadline()).unwrap(), 1);
    }
}

#[test]
fn a_failed_descriptor_closes_the_handle() {
    let (run, mut listener) = listener(GUARDIAN, PipeSuffix::Guardian);
    assert_eq!(
        parsed(&connect_result(Some(run.as_str()), Some(GUARDIAN), |_| -1)),
        json!({"error": {
            "code": "IPC_CONNECTION_FAILED",
            "params": {"component": "guardian", "os_error": 995},
            "englishDetail": "uv_open_osfhandle: -1",
        }})
    );
    assert!(client_closed(&mut listener));
}

#[test]
fn a_panic_becomes_an_error_object_and_closes_the_handle() {
    let (run, mut listener) = core_listener();
    let text = guarded("connect", || {
        connect_result(Some(run.as_str()), Some(CORE), |_| panic!("a test panic"))
    });
    assert_eq!(
        parsed(&text),
        json!({"error": {
            "code": "IPC_CONNECTION_FAILED",
            "params": {"component": "shell", "os_error": 995},
            "englishDetail": "connect panicked: a test panic",
        }})
    );
    assert!(client_closed(&mut listener));
    let code = 7;
    let text = guarded("connect", || panic!("formatted {code}"));
    assert_eq!(
        parsed(&text)["error"]["englishDetail"],
        "connect panicked: formatted 7"
    );
    // The text of Windows in an error goes, as in every log of ours.
    let denied = || Err::<String, _>(io::Error::from_raw_os_error(5));
    let text = guarded("connect", || denied().unwrap());
    assert_eq!(
        parsed(&text)["error"]["englishDetail"],
        "connect panicked: called `Result::unwrap()` on an `Err` value: \
         Os { code: 5, kind: PermissionDenied }"
    );
}

#[test]
fn the_start_time_is_the_creation_time_of_this_process() {
    // SAFETY: Gives the pseudo handle of this process.
    let process = unsafe { GetCurrentProcess() };
    let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
        Default::default();
    // SAFETY: The pseudo handle is valid, and the four pointers refer to writable FILETIMEs.
    let read =
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) };
    assert_ne!(read, 0, "GetProcessTimes failed");
    let expected = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    assert_ne!(expected, 0);
    assert_eq!(process_start_time(), expected.to_string());
}

/// A program that exports no Node-API, as this test program, gets a module without functions: registration tries
/// to bind, keeps that nothing was found, and returns the exports untouched. No other test registers the module.
#[test]
fn registration_in_a_program_without_node_api_exports_nothing() {
    assert!(bind().is_none());
    let exports: Value = ptr::dangling_mut::<u8>().cast();
    // SAFETY: Neither pointer is used: the module finds no Node-API to call.
    let returned = unsafe { napi_register_module_v1(ptr::null_mut(), exports) };
    assert_eq!(returned, exports);
    assert!(
        matches!(API.get(), Some(None)),
        "registration did not try to bind"
    );
    assert!(api().is_none());
}
