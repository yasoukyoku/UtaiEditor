// SPDX-License-Identifier: MIT OR Apache-2.0
//! Local Windows byte pipes with overlapped, independently cancellable I/O.
use crate::{
    connection_failed, malformed, timeout,
    transport::{Close, DeadlineRead, DeadlineWrite, Transport, TransportParts},
    windows_security::{SecurityDescriptor, UserSid, below_our_integrity, wide},
};
use std::{
    io, mem,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};
use utai_protocol::{constants, types::ErrorObject};
use windows_sys::Win32::{
    Foundation::*,
    Security::Cryptography::*,
    Storage::FileSystem::*,
    System::{IO::*, Pipes::*, Threading::*},
};

pub use crate::names::RunId;
pub(crate) fn random_hex<const N: usize>() -> io::Result<String> {
    let mut bytes = [0; N];
    // SAFETY: The system RNG writes into a live, correctly sized byte array.
    let status = unsafe {
        BCryptGenRandom(
            ptr::null_mut(),
            bytes.as_mut_ptr(),
            N as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        // SAFETY: Converting an NTSTATUS requires no pointers or owned resources.
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
#[derive(Debug, Clone, Copy)]
pub enum PipeSuffix {
    Guardian,
    Core,
    Audio,
    AudioClock,
}
impl PipeSuffix {
    fn as_str(self) -> &'static str {
        match self {
            Self::Guardian => constants::PIPE_GUARDIAN_SUFFIX,
            Self::Core => constants::PIPE_CORE_SUFFIX,
            Self::Audio => constants::PIPE_AUDIO_SUFFIX,
            Self::AudioClock => constants::PIPE_AUDIO_CLOCK_SUFFIX,
        }
    }
}
#[derive(Debug, Clone)]
pub struct PipeName(Vec<u16>);
impl PipeName {
    pub fn new(run: &RunId, suffix: PipeSuffix) -> Self {
        Self(wide(&format!(
            "{}{run}-{}",
            constants::PIPE_PREFIX,
            suffix.as_str()
        )))
    }
    pub fn as_wide(&self) -> &[u16] {
        &self.0
    }
}

pub(crate) fn owned(raw: HANDLE) -> io::Result<OwnedHandle> {
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The caller supplies a newly returned handle and transfers unique ownership.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
fn event() -> io::Result<OwnedHandle> {
    // SAFETY: An unnamed, non-inheritable manual-reset event requires no pointed-to inputs.
    owned(unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) })
}
struct CloseSignal {
    closed: AtomicBool,
    event: OwnedHandle,
}
impl CloseSignal {
    fn new() -> io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            closed: AtomicBool::new(false),
            event: event()?,
        }))
    }
    fn check(&self) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            Err(io::Error::from(io::ErrorKind::Interrupted))
        } else {
            Ok(())
        }
    }
}
impl Close for CloseSignal {
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        // SAFETY: The event is live for the lifetime of this close signal.
        let result = unsafe { SetEvent(self.event.as_raw_handle()) };
        debug_assert_ne!(result, 0, "SetEvent close signal failed");
    }
}
#[derive(Clone)]
pub struct PipeCloser(Arc<CloseSignal>);
impl PipeCloser {
    pub fn close(&self) {
        self.0.close();
    }
}
impl Close for PipeCloser {
    fn close(&self) {
        self.close();
    }
}

struct Handle {
    pipe: OwnedHandle,
    signal: Arc<CloseSignal>,
    zero_reads: Arc<AtomicU64>,
}
struct Operation {
    event: OwnedHandle,
    overlapped: OVERLAPPED,
}
impl Operation {
    fn new() -> io::Result<Self> {
        let event = event()?;
        // SAFETY: Zero is the documented initial state for OVERLAPPED before issuing an operation.
        let mut overlapped: OVERLAPPED = unsafe { mem::zeroed() };
        overlapped.hEvent = event.as_raw_handle();
        Ok(Self { event, overlapped })
    }
    fn wait(
        &mut self,
        pipe: &OwnedHandle,
        signal: &CloseSignal,
        deadline: Option<Instant>,
    ) -> io::Result<u32> {
        let handles = [self.event.as_raw_handle(), signal.event.as_raw_handle()];
        // SAFETY: Both manual-reset events and the two-element array remain live during this wait.
        let outcome =
            unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, wait_millis(deadline)) };
        let cancelled = outcome != WAIT_OBJECT_0;
        let wait_error = (outcome == WAIT_FAILED).then(io::Error::last_os_error);
        if cancelled {
            // SAFETY: This exact operation is still live. Cancellation may race with completion.
            unsafe {
                CancelIoEx(pipe.as_raw_handle(), &self.overlapped);
            }
        }
        let mut count = 0;
        // SAFETY: Waiting to completion keeps the caller's buffer and OVERLAPPED alive until Windows is done.
        if unsafe { GetOverlappedResult(pipe.as_raw_handle(), &self.overlapped, &mut count, 1) }
            != 0
        {
            return Ok(count);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32) && cancelled {
            if let Some(error) = wait_error {
                return Err(error);
            }
            return Err(io::Error::from(if outcome == WAIT_TIMEOUT {
                io::ErrorKind::TimedOut
            } else {
                io::ErrorKind::Interrupted
            }));
        }
        Err(error)
    }
}
fn wait_millis(deadline: Option<Instant>) -> u32 {
    deadline.map_or(INFINITE, |limit| {
        limit
            .saturating_duration_since(Instant::now())
            .as_millis()
            .saturating_add(u128::from(limit > Instant::now()))
            .min((INFINITE - 1) as u128) as u32
    })
}
/// Extract the Win32 number, including errors normalized to BrokenPipe.
pub fn os_error(error: &io::Error) -> Option<i32> {
    error.raw_os_error().or_else(|| {
        error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<io::Error>())
            .and_then(io::Error::raw_os_error)
    })
}
fn write_error(error: io::Error) -> io::Error {
    match error.raw_os_error().map(|n| n as u32) {
        Some(ERROR_NO_DATA | ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED) => {
            io::Error::new(io::ErrorKind::BrokenPipe, error)
        }
        _ => error,
    }
}
/// The pid of the process at the other end of a connected pipe: the client's on the server's handle, the
/// server's on a client's handle.
fn peer_process_id(handle: &OwnedHandle, server_side: bool) -> io::Result<u32> {
    let mut peer = 0;
    // SAFETY: The handle is a live named pipe; peer points to writable storage.
    let result = unsafe {
        if server_side {
            GetNamedPipeClientProcessId(handle.as_raw_handle(), &mut peer)
        } else {
            GetNamedPipeServerProcessId(handle.as_raw_handle(), &mut peer)
        }
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(peer)
}

pub struct PipeStream {
    handle: Arc<Handle>,
    peer: u32,
    created_at: Instant,
}
pub struct PipeReader(Arc<Handle>);
pub struct PipeWriter(Arc<Handle>);
impl PipeStream {
    /// Wrap a duplex handle opened with FILE_FLAG_OVERLAPPED in byte read mode.
    ///
    /// The caller must ensure no other code uses this handle for I/O, and that it
    /// belongs to a named pipe. Ownership transfers even if setup fails.
    pub fn from_handle(handle: OwnedHandle, server_side: bool) -> io::Result<Self> {
        let created_at = Instant::now();
        let peer = peer_process_id(&handle, server_side)?;
        Self::with_peer(handle, peer, created_at)
    }
    /// Wrap a handle whose peer's pid has already been read.
    fn with_peer(handle: OwnedHandle, peer: u32, created_at: Instant) -> io::Result<Self> {
        Ok(Self {
            handle: Arc::new(Handle {
                pipe: handle,
                signal: CloseSignal::new()?,
                zero_reads: Arc::new(AtomicU64::new(0)),
            }),
            peer,
            created_at,
        })
    }
    pub fn peer_process_id(&self) -> u32 {
        self.peer
    }
    pub fn closer(&self) -> PipeCloser {
        PipeCloser(self.handle.signal.clone())
    }
    pub fn split(self) -> (PipeReader, PipeWriter, PipeCloser) {
        let closer = self.closer();
        (
            PipeReader(self.handle.clone()),
            PipeWriter(self.handle),
            closer,
        )
    }
}
impl PipeReader {
    #[doc(hidden)]
    pub fn zero_read_counter(&self) -> Arc<AtomicU64> {
        self.0.zero_reads.clone()
    }
    /// Instrumentation for tests that construct a message-type control pipe.
    #[doc(hidden)]
    pub fn completed_zero_reads(&self) -> u64 {
        self.0.zero_reads.load(Ordering::Relaxed)
    }
}
impl DeadlineRead for PipeReader {
    fn read(&mut self, bytes: &mut [u8], deadline: Option<Instant>) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        loop {
            self.0.signal.check()?;
            let mut operation = Operation::new()?;
            // SAFETY: The writable buffer, pipe and operation remain live until completion, including cancellation.
            let result = unsafe {
                ReadFile(
                    self.0.pipe.as_raw_handle(),
                    bytes.as_mut_ptr(),
                    bytes.len().min(u32::MAX as usize) as u32,
                    ptr::null_mut(),
                    &mut operation.overlapped,
                )
            };
            let result = if result != 0 {
                operation.wait(&self.0.pipe, &self.0.signal, deadline)
            } else {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_IO_PENDING as i32) {
                    operation.wait(&self.0.pipe, &self.0.signal, deadline)
                } else {
                    Err(error)
                }
            };
            match result {
                Ok(0) => {
                    self.0.zero_reads.fetch_add(1, Ordering::Relaxed);
                    if deadline.is_some_and(|limit| Instant::now() >= limit) {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                }
                Ok(n) => return Ok(n as usize),
                Err(error)
                    if matches!(
                        error.raw_os_error().map(|n| n as u32),
                        Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                    ) =>
                {
                    return Ok(0);
                }
                Err(error) => return Err(error),
            }
        }
    }
}
impl DeadlineWrite for PipeWriter {
    fn write_all(&mut self, mut bytes: &[u8], deadline: Option<Instant>) -> io::Result<()> {
        while !bytes.is_empty() {
            self.0.signal.check()?;
            let mut operation = Operation::new()?;
            // SAFETY: The immutable buffer and OVERLAPPED stay live until completion, including cancellation.
            let result = unsafe {
                WriteFile(
                    self.0.pipe.as_raw_handle(),
                    bytes.as_ptr(),
                    bytes.len().min(u32::MAX as usize) as u32,
                    ptr::null_mut(),
                    &mut operation.overlapped,
                )
            };
            let result = if result != 0 {
                operation.wait(&self.0.pipe, &self.0.signal, deadline)
            } else {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(ERROR_IO_PENDING as i32) {
                    operation.wait(&self.0.pipe, &self.0.signal, deadline)
                } else {
                    Err(error)
                }
            };
            // A failed write may leave part of the frame in the pipe. The caller closes the
            // stream: closing it here would release a blocked read before the caller has
            // recorded why the stream ends.
            match result {
                Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
                Ok(n) => bytes = &bytes[n as usize..],
                Err(error) => return Err(write_error(error)),
            }
        }
        Ok(())
    }
}
impl Transport for PipeStream {
    fn into_parts(self) -> TransportParts {
        let peer_process_id = Some(self.peer);
        let created_at = self.created_at;
        let (reader, writer, closer) = self.split();
        TransportParts {
            reader: Box::new(reader),
            writer: Box::new(writer),
            closer: Arc::new(closer),
            peer_process_id,
            created_at,
        }
    }
}

/// The buffers of a pipe that carries messages, one for each direction.
const BUFFER_BYTES: u32 = 65536;

pub struct PipeListener {
    name: PipeName,
    descriptor: SecurityDescriptor,
    instance: Option<OwnedHandle>,
    connected: bool,
    signal: Arc<CloseSignal>,
    local_role: String,
    peer_role: String,
    buffer_bytes: u32,
}
impl PipeListener {
    /// Create the first instance of `name`; a name that already exists is refused with
    /// Win32 number 5. Every instance gets the same protected descriptor: the owner is
    /// the user SID of the process token, NETWORK is denied, that user is allowed, and
    /// in an AppContainer the process's own container SID is allowed too. Instance
    /// handles are not inheritable.
    pub fn new(
        name: PipeName,
        local_role: &str,
        expected_peer: Option<&str>,
    ) -> Result<Self, ErrorObject> {
        Self::with_buffers(name, local_role, expected_peer, BUFFER_BYTES)
    }
    /// As [`new`](Self::new), with pipe buffers of this size. Without a buffer (0) a write ends
    /// when the peer has read all of it, so nothing waits in the pipe for a slow peer.
    pub(crate) fn with_buffers(
        name: PipeName,
        local_role: &str,
        expected_peer: Option<&str>,
        buffer_bytes: u32,
    ) -> Result<Self, ErrorObject> {
        let peer_role = expected_peer.unwrap_or("unknown");
        let create = || -> io::Result<_> {
            let descriptor = SecurityDescriptor::current_user()?;
            let instance = create_instance(&name, &descriptor, true, buffer_bytes)?;
            Ok((descriptor, instance, CloseSignal::new()?))
        };
        let (descriptor, instance, signal) =
            create().map_err(|e| failed(peer_role, "create pipe listener", e))?;
        Ok(Self {
            name,
            descriptor,
            instance: Some(instance),
            connected: false,
            signal,
            local_role: local_role.into(),
            peer_role: peer_role.into(),
            buffer_bytes,
        })
    }
    pub fn local_role(&self) -> &str {
        &self.local_role
    }
    pub fn closer(&self) -> PipeCloser {
        PipeCloser(self.signal.clone())
    }
    /// Each call owns and completes its own connect operation, even when its thread ends.
    /// An expired deadline returns None and retains the listening instance.
    pub fn accept(&mut self, deadline: Option<Instant>) -> Result<Option<PipeStream>, ErrorObject> {
        self.signal
            .check()
            .map_err(|e| failed(&self.peer_role, "accept closed listener", e))?;
        let instance = self.instance.as_ref().expect("listener instance");
        if !self.connected {
            let mut operation =
                Operation::new().map_err(|e| failed(&self.peer_role, "create accept event", e))?;
            // SAFETY: The instance and OVERLAPPED remain live until completion or cancellation is reaped.
            let result =
                unsafe { ConnectNamedPipe(instance.as_raw_handle(), &mut operation.overlapped) };
            if result == 0 {
                let error = io::Error::last_os_error();
                match error.raw_os_error().map(|n| n as u32) {
                    Some(ERROR_PIPE_CONNECTED | ERROR_NO_DATA) => {}
                    Some(ERROR_IO_PENDING) => {
                        match operation.wait(instance, &self.signal, deadline) {
                            Ok(_) => {}
                            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Ok(None),
                            Err(e) if e.raw_os_error() == Some(ERROR_NO_DATA as i32) => {}
                            Err(e) => return Err(failed(&self.peer_role, "ConnectNamedPipe", e)),
                        }
                    }
                    _ => return Err(failed(&self.peer_role, "ConnectNamedPipe", error)),
                }
            }
            self.connected = true;
        }
        // Always create the replacement before handing out the connected instance.
        let next = create_instance(&self.name, &self.descriptor, false, self.buffer_bytes)
            .map_err(|e| failed(&self.peer_role, "CreateNamedPipeW replacement", e))?;
        let previous = self.instance.replace(next).expect("listener instance");
        self.connected = false;
        PipeStream::from_handle(previous, true)
            .map(Some)
            .map_err(|e| failed(&self.peer_role, "accepted pipe setup", e))
    }
}
fn create_instance(
    name: &PipeName,
    descriptor: &SecurityDescriptor,
    first: bool,
    buffer_bytes: u32,
) -> io::Result<OwnedHandle> {
    let attributes = descriptor.attributes();
    // SAFETY: Name and explicit descriptor are live. Zero inheritance and overlapped byte mode are intentional.
    owned(unsafe {
        CreateNamedPipeW(
            name.0.as_ptr(),
            PIPE_ACCESS_DUPLEX
                | FILE_FLAG_OVERLAPPED
                | if first {
                    FILE_FLAG_FIRST_PIPE_INSTANCE
                } else {
                    0
                },
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            buffer_bytes,
            buffer_bytes,
            0,
            &attributes,
        )
    })
}
fn failed(peer: &str, call: &str, error: io::Error) -> ErrorObject {
    let number = os_error(&error).unwrap_or(ERROR_OPERATION_ABORTED as i32) as u32;
    connection_failed(peer, number, format!("{call}: Win32 {number}"))
}
/// Open a pipe until the absolute deadline; missing, denied and timed-out names remain distinct.
///
/// The run id in a pipe name is not a secret: identities that may not open a pipe can
/// still list its name and create a missing name of the same run first. After the open,
/// the client therefore reads the pipe's owner and accepts the pipe only when the owner
/// is the user SID of this process's token, which is the owner every [`PipeListener`]
/// sets. Any other owner, or none, is refused with `IPC_CONNECTION_FAILED` and Win32
/// number 5 (access denied); the handle is closed and the name is not retried. The
/// detail says that the owner differs and carries no SID. A process of the same user
/// creates pipes owned by that same SID, so the client also reads the pipe's mandatory
/// label and refuses, in the same way, a pipe labelled below its own integrity level
/// (below medium for a client above medium, as objects of creators at medium or higher
/// carry no label): a sandbox at low integrity, also an AppContainer, cannot stand in
/// for a server of a client outside it. A process of the same user at the same level,
/// also one with a restricted token, passes both checks.
pub fn connect(
    name: &PipeName,
    local_role: &str,
    expected_peer: Option<&str>,
    deadline: Option<Instant>,
) -> Result<PipeStream, ErrorObject> {
    let peer = expected_peer.unwrap_or("unknown");
    let (handle, server) = connect_handle(name, local_role, expected_peer, deadline)?;
    PipeStream::with_peer(handle, server, Instant::now())
        .map_err(|e| failed(peer, "client pipe setup", e))
}
/// Open a pipe as [`connect`] does, with the same checks, refusals and error objects, and give
/// the checked handle and the pid of the pipe's server instead of a [`PipeStream`].
///
/// The handle is a duplex client handle opened with `FILE_FLAG_OVERLAPPED` and identification
/// level only, not inheritable, for a caller that does its own I/O on it.
pub fn connect_handle(
    name: &PipeName,
    local_role: &str,
    expected_peer: Option<&str>,
    deadline: Option<Instant>,
) -> Result<(OwnedHandle, u32), ErrorObject> {
    let peer = expected_peer.unwrap_or("unknown");
    if local_role.is_empty() {
        return Err(malformed(local_role, "local role must not be empty"));
    }
    let user = UserSid::current().map_err(|e| failed(peer, "pipe owner check", e))?;
    open_owned_by(name, peer, &user, deadline)
}
/// Open the name and keep the handle only when `owner` owns the pipe; give it with the
/// server's pid.
fn open_owned_by(
    name: &PipeName,
    peer: &str,
    owner: &UserSid,
    deadline: Option<Instant>,
) -> Result<(OwnedHandle, u32), ErrorObject> {
    let started = Instant::now();
    loop {
        // SAFETY: The name is checked at construction. Identification prevents server impersonation at higher privilege.
        let raw = unsafe {
            CreateFileW(
                name.0.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                ptr::null_mut(),
            )
        };
        if raw != INVALID_HANDLE_VALUE {
            let handle = owned(raw).map_err(|e| failed(peer, "CreateFileW", e))?;
            // GENERIC_READ includes READ_CONTROL. Returning early drops and closes the handle.
            if !owner
                .owns(&handle)
                .map_err(|e| failed(peer, "pipe owner check", e))?
            {
                return Err(connection_failed(
                    peer,
                    ERROR_ACCESS_DENIED,
                    "pipe owner is not the current user: Win32 5",
                ));
            }
            if below_our_integrity(&handle).map_err(|e| failed(peer, "pipe label check", e))? {
                return Err(connection_failed(
                    peer,
                    ERROR_ACCESS_DENIED,
                    "pipe integrity is below this process: Win32 5",
                ));
            }
            let server = peer_process_id(&handle, false)
                .map_err(|e| failed(peer, "client pipe setup", e))?;
            return Ok((handle, server));
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_PIPE_BUSY as i32) {
            return Err(failed(peer, "CreateFileW", error));
        }
        if deadline.is_some_and(|limit| Instant::now() >= limit) {
            return Err(timeout(
                peer,
                deadline
                    .unwrap()
                    .saturating_duration_since(started)
                    .as_nanos()
                    .div_ceil(1_000_000)
                    .min(u64::MAX as u128) as u64,
                "pipe connect deadline exceeded",
            ));
        }
        let wait = wait_millis(deadline).clamp(1, 50);
        // SAFETY: The name remains live and the bounded wait never exceeds 50 ms.
        if unsafe { WaitNamedPipeW(name.0.as_ptr(), wait) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_SEM_TIMEOUT as i32) {
                return Err(failed(peer, "WaitNamedPipeW", error));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/support/pipe_security.rs"
    ));
}
