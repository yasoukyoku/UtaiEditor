// SPDX-License-Identifier: GPL-3.0-or-later
#![deny(clippy::undocumented_unsafe_blocks)]
//! A Node-API module with which the main process of shell B opens the pipes of core, of the guardian and of audio's
//! clock.
//!
//! Why a module of our own: Node's `net.connect` opens a named pipe with `CreateFileW` and `FILE_FLAG_OVERLAPPED`
//! only. A server may then impersonate the client at the default level, and nothing looks at who created the pipe,
//! although the run id in a pipe name is no secret and another identity can create the name first. This module opens
//! the pipe with `utai_ipc::pipe::connect_handle`, with the checks that shell A has: identification level only, the
//! pipe accepted only when its owner is this process's user and its integrity label is not below this process's, and
//! the pid of the pipe's server read from the handle.
//!
//! Why the handle goes to Node: Node's own pipe stream does all reading and writing. The module gives the checked
//! handle to libuv's `uv_open_osfhandle`, and `new net.Socket({ fd, readable: true, writable: true })` takes the
//! descriptor. So the module has no threads, no thread-safe functions and no stream of its own.
//!
//! How it binds: it links no import library and uses no Node or Electron header. At registration it binds every
//! Node-API and libuv function it uses with `GetProcAddress` on the program that started the process
//! (`GetModuleHandleW(NULL)`), which exports them: Electron's program as well as `node.exe`. The descriptor thus lands
//! in the C runtime of that program, where libuv looks it up, not in this module's. When one of the functions is
//! missing, registration exports nothing.
//!
//! The exports return strings:
//! - `connect(runId, pipe)`: one attempt to open a pipe of the run, that of `"core"`, that of the `"guardian"` or that of
//!   the `"audio-clock"`, as JSON: `{"fd": <descriptor>, "serverPid": <pid>}`, or `{"error": <error object>}` with
//!   utai-ipc's error object (`code`, `params`, `englishDetail`). No other pipe has a name here.
//! - `processStartTime()`: this process's creation time, a FILETIME as a decimal string, or `"0"` when it cannot be
//!   read.
//!
//! No panic crosses into Node: `connect` turns one into an error object, whose text goes through
//! `utai_log::without_system_text` as every panic text of ours, and `processStartTime` into `"0"`.
use serde_json::json;
use std::{
    any::Any,
    ffi::{CStr, c_char, c_int, c_void},
    mem,
    os::windows::io::{AsRawHandle, IntoRawHandle, OwnedHandle},
    panic::{self, AssertUnwindSafe},
    ptr,
    sync::OnceLock,
    time::Instant,
};
use utai_ipc::{
    RunId, connection_failed, malformed,
    pipe::{PipeName, PipeSuffix, connect_handle},
};
use utai_protocol::types::ErrorObject;
use windows_sys::Win32::{
    Foundation::{ERROR_OPERATION_ABORTED, FILETIME, HANDLE},
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

const SHELL: &str = "shell";
const CORE: &str = "core";
const GUARDIAN: &str = "guardian";
const AUDIO: &str = "audio";
const AUDIO_CLOCK: &str = "audio-clock";

/// `napi_env`, `napi_value` and `napi_callback_info` of node_api.h: opaque pointers.
type Env = *mut c_void;
type Value = *mut c_void;
type CallbackInfo = *mut c_void;
/// `napi_status`, a C enum.
type Status = c_int;
const NAPI_OK: Status = 0;
/// A name that ends with NUL.
const NAPI_AUTO_LENGTH: usize = usize::MAX;
type Callback = unsafe extern "C" fn(Env, CallbackInfo) -> Value;

/// What `GetProcAddress` gives.
type Export = unsafe extern "system" fn() -> isize;
type CreateFunction =
    unsafe extern "C" fn(Env, *const c_char, usize, Callback, *mut c_void, *mut Value) -> Status;
type SetNamedProperty = unsafe extern "C" fn(Env, Value, *const c_char, Value) -> Status;
type GetCallbackInfo = unsafe extern "C" fn(
    Env,
    CallbackInfo,
    *mut usize,
    *mut Value,
    *mut Value,
    *mut *mut c_void,
) -> Status;
type GetValueStringUtf8 =
    unsafe extern "C" fn(Env, Value, *mut c_char, usize, *mut usize) -> Status;
type CreateStringUtf8 = unsafe extern "C" fn(Env, *const c_char, usize, *mut Value) -> Status;
/// libuv's `uv_open_osfhandle`: the C runtime descriptor that now owns the handle, or a negative number.
type OpenOsfHandle = unsafe extern "C" fn(HANDLE) -> c_int;

/// The functions of the host program that the module calls.
struct Api {
    create_function: CreateFunction,
    set_named_property: SetNamedProperty,
    get_cb_info: GetCallbackInfo,
    get_value_string_utf8: GetValueStringUtf8,
    create_string_utf8: CreateStringUtf8,
    uv_open_osfhandle: OpenOsfHandle,
}
static API: OnceLock<Option<Api>> = OnceLock::new();

/// Binds every function of [`Api`] on the program that started this process, or none.
fn bind() -> Option<Api> {
    // SAFETY: A null name asks for the module of the program that started this process; no memory of ours is read.
    let host = unsafe { GetModuleHandleW(ptr::null()) };
    if host.is_null() {
        return None;
    }
    let find = |name: &CStr| {
        // SAFETY: The program's module stays loaded while the process runs, and the name ends with NUL.
        unsafe { GetProcAddress(host, name.as_ptr().cast()) }
    };
    macro_rules! bound {
        ($name:literal as $kind:ty) => {{
            let export = find($name)?;
            // SAFETY: The program exports this function under this name with the C signature of the target type
            // (node_api.h, uv.h); function pointers of every signature have the same size.
            unsafe { mem::transmute::<Export, $kind>(export) }
        }};
    }
    Some(Api {
        create_function: bound!(c"napi_create_function" as CreateFunction),
        set_named_property: bound!(c"napi_set_named_property" as SetNamedProperty),
        get_cb_info: bound!(c"napi_get_cb_info" as GetCallbackInfo),
        get_value_string_utf8: bound!(c"napi_get_value_string_utf8" as GetValueStringUtf8),
        create_string_utf8: bound!(c"napi_create_string_utf8" as CreateStringUtf8),
        uv_open_osfhandle: bound!(c"uv_open_osfhandle" as OpenOsfHandle),
    })
}

/// The bound functions, once registration has bound them all.
fn api() -> Option<&'static Api> {
    API.get().and_then(Option::as_ref)
}

/// Node calls this when it loads the module and uses `exports` as the module's object. It gets `connect` and
/// `processStartTime` only when every function of the host program that the module calls was found.
///
/// # Safety
///
/// Node calls it on the thread of the environment `env`, with that environment's live `exports` object.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn napi_register_module_v1(env: Env, exports: Value) -> Value {
    // A panic leaves the module without one or both functions, which the loader refuses.
    let _ = panic::catch_unwind(|| register(env, exports));
    exports
}

fn register(env: Env, exports: Value) {
    let Some(api) = API.get_or_init(bind).as_ref() else {
        return;
    };
    let functions: [(&CStr, Callback); 2] = [
        (c"connect", connect),
        (c"processStartTime", process_start_time_callback),
    ];
    let mut values = [ptr::null_mut(); 2];
    for ((name, callback), value) in functions.iter().zip(&mut values) {
        // SAFETY: The name ends with NUL, the callback has the signature of napi_callback, it needs no data, and
        // value is writable.
        let status = unsafe {
            (api.create_function)(
                env,
                name.as_ptr(),
                NAPI_AUTO_LENGTH,
                *callback,
                ptr::null_mut(),
                value,
            )
        };
        if status != NAPI_OK {
            return;
        }
    }
    for ((name, _), value) in functions.iter().zip(values) {
        // SAFETY: exports is the live object that Node passed in, the name ends with NUL, and value is a function of
        // this environment.
        let status = unsafe { (api.set_named_property)(env, exports, name.as_ptr(), value) };
        if status != NAPI_OK {
            return;
        }
    }
}

/// `connect(runId, pipe)` of JavaScript.
///
/// # Safety
///
/// Node calls it on the thread of `env` with the live callback information of the call.
unsafe extern "C" fn connect(env: Env, info: CallbackInfo) -> Value {
    let Some(api) = api() else {
        return ptr::null_mut();
    };
    let text = guarded("connect", || {
        let [run, pipe] = strings(api, env, info);
        connect_result(run.as_deref(), pipe.as_deref(), |handle| {
            // SAFETY: The handle is a live pipe handle of this module; when the call succeeds, the C runtime of the
            // program owns it.
            unsafe { (api.uv_open_osfhandle)(handle) }
        })
    });
    string(api, env, &text)
}

/// `processStartTime()` of JavaScript.
///
/// # Safety
///
/// Node calls it on the thread of `env`.
unsafe extern "C" fn process_start_time_callback(env: Env, _info: CallbackInfo) -> Value {
    let Some(api) = api() else {
        return ptr::null_mut();
    };
    let text = panic::catch_unwind(process_start_time).unwrap_or_else(|_| "0".into());
    string(api, env, &text)
}

/// The two arguments of the call, each when it is a string, as UTF-8.
fn strings(api: &Api, env: Env, info: CallbackInfo) -> [Option<String>; 2] {
    let mut arguments = [ptr::null_mut(); 2];
    let mut count = arguments.len();
    // SAFETY: There is room for the two arguments that count allows; the receiver and the data are not asked for. For
    // an argument that the call does not have, Node writes `undefined`.
    let status = unsafe {
        (api.get_cb_info)(
            env,
            info,
            &mut count,
            arguments.as_mut_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if status != NAPI_OK {
        return [None, None];
    }
    arguments.map(|argument| text_of(api, env, argument))
}

/// A value when it is a string, as UTF-8.
fn text_of(api: &Api, env: Env, argument: Value) -> Option<String> {
    let mut length = 0;
    // SAFETY: Without a buffer the call only writes the length of a string in bytes; another value fails the call.
    let status =
        unsafe { (api.get_value_string_utf8)(env, argument, ptr::null_mut(), 0, &mut length) };
    if status != NAPI_OK {
        return None;
    }
    let mut bytes = vec![0u8; length.checked_add(1)?];
    let mut written = 0;
    // SAFETY: The buffer has room for the string's bytes and the NUL that the call adds.
    let status = unsafe {
        (api.get_value_string_utf8)(
            env,
            argument,
            bytes.as_mut_ptr().cast(),
            bytes.len(),
            &mut written,
        )
    };
    if status != NAPI_OK {
        return None;
    }
    bytes.truncate(written);
    String::from_utf8(bytes).ok()
}

/// A JavaScript string of the text, or `undefined` when Node cannot make one.
fn string(api: &Api, env: Env, text: &str) -> Value {
    let mut value = ptr::null_mut();
    // SAFETY: The text is UTF-8 of the given length in bytes, and value is writable.
    let status =
        unsafe { (api.create_string_utf8)(env, text.as_ptr().cast(), text.len(), &mut value) };
    if status == NAPI_OK {
        value
    } else {
        ptr::null_mut()
    }
}

/// Runs the body of an export; a panic becomes an error object, so that it does not reach Node.
fn guarded(call: &str, body: impl FnOnce() -> String) -> String {
    // Nothing that the body touched is used after a panic: a handle it opened is closed while unwinding.
    panic::catch_unwind(AssertUnwindSafe(body))
        .unwrap_or_else(|payload| failure(&panicked(call, payload.as_ref())))
}

fn panicked(call: &str, payload: &(dyn Any + Send)) -> ErrorObject {
    let message = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message");
    // Shell B logs the error object. The fault is the module's own, whichever pipe it was asked for.
    let message = utai_log::without_system_text(message);
    connection_failed(
        SHELL,
        ERROR_OPERATION_ABORTED,
        format!("{call} panicked: {message}"),
    )
}

/// What `connect` gives for its two arguments. `open_descriptor` stands for `uv_open_osfhandle`, the last step that can
/// fail.
fn connect_result(
    run: Option<&str>,
    pipe: Option<&str>,
    open_descriptor: impl FnOnce(HANDLE) -> c_int,
) -> String {
    let opened = served_by(pipe).and_then(|(peer, suffix)| Ok((peer, open(run, peer, suffix)?)));
    match opened {
        Ok((peer, (handle, server))) => hand_over(handle, server, peer, open_descriptor),
        Err(error) => failure(&error),
    }
}

/// The process that serves the pipe of this name, for the three pipes of which a shell is a client.
fn served_by(pipe: Option<&str>) -> Result<(&'static str, PipeSuffix), ErrorObject> {
    match pipe {
        Some(CORE) => Ok((CORE, PipeSuffix::Core)),
        Some(GUARDIAN) => Ok((GUARDIAN, PipeSuffix::Guardian)),
        Some(AUDIO_CLOCK) => Ok((AUDIO, PipeSuffix::AudioClock)),
        _ => Err(malformed(
            SHELL,
            "the pipe must be core, guardian or audio-clock",
        )),
    }
}

/// Parses the run id and opens the pipe once, with utai-ipc's checks. The deadline is now: a busy pipe gives
/// `IPC_TIMEOUT` at once, and the pauses of the shell do the waiting.
fn open(
    run: Option<&str>,
    peer: &'static str,
    suffix: PipeSuffix,
) -> Result<(OwnedHandle, u32), ErrorObject> {
    let text = run.ok_or_else(|| malformed(SHELL, "run id must be a string"))?;
    let run = RunId::parse(text).map_err(|error| malformed(SHELL, error))?;
    connect_handle(
        &PipeName::new(&run, suffix),
        SHELL,
        Some(peer),
        Some(Instant::now()),
    )
}

/// Gives the handle to the C runtime of the program. On success the descriptor owns the handle and Node closes it
/// with its socket; on failure the handle is closed here.
fn hand_over(
    handle: OwnedHandle,
    server: u32,
    peer: &str,
    open_descriptor: impl FnOnce(HANDLE) -> c_int,
) -> String {
    let fd = open_descriptor(handle.as_raw_handle());
    if fd < 0 {
        drop(handle);
        return failure(&connection_failed(
            peer,
            ERROR_OPERATION_ABORTED,
            format!("uv_open_osfhandle: {fd}"),
        ));
    }
    let _ = handle.into_raw_handle();
    success(fd, server)
}

fn success(fd: c_int, server: u32) -> String {
    json!({"fd": fd, "serverPid": server}).to_string()
}

fn failure(error: &ErrorObject) -> String {
    json!({ "error": error }).to_string()
}

/// This process's creation time as a FILETIME, `(high << 32) | low`, in a decimal string, as shell A sends it in its
/// hello; `"0"` when it cannot be read.
fn process_start_time() -> String {
    // SAFETY: Gives the pseudo handle of this process, which needs no closing.
    let process = unsafe { GetCurrentProcess() };
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: The pseudo handle is valid in this process, and the four pointers refer to writable FILETIMEs.
    let read =
        unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) };
    if read == 0 {
        return "0".into();
    }
    let FILETIME {
        dwLowDateTime: low,
        dwHighDateTime: high,
    } = created;
    ((u64::from(high) << 32) | u64::from(low)).to_string()
}

#[cfg(test)]
mod tests;
