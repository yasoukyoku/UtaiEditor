// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    Error, Result, classify,
    environment::Environment,
    exit_code_name,
    output::{DRAIN_GRACE, Output},
    quoting::command_line,
    snapshot::Snapshot,
    watch::Stopped,
};
use std::{
    ffi::{OsStr, OsString, c_void},
    fs::File,
    io, mem,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
    sync::Arc,
    time::{Duration, Instant},
};
use utai_log::TextLog;
use utai_protocol::{constants::LOG_ROTATION_BYTES, types::EndClass};
use windows_sys::{
    Wdk::System::Threading::{
        NtQueryInformationProcess, PROCESSINFOCLASS, ProcessDefaultHardErrorMode,
    },
    Win32::{
        Foundation::*,
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::*,
        System::{
            Diagnostics::Debug::{CheckRemoteDebuggerPresent, SEM_NOGPFAULTERRORBOX},
            JobObjects::*,
            Pipes::CreatePipe,
            ProcessStatus::*,
            Threading::*,
        },
    },
};

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    /// The counterpart of `NtQueryInformationProcess`. Windows documents neither for the error mode, and windows-sys does not
    /// have this one.
    fn NtSetInformationProcess(
        process: HANDLE,
        class: PROCESSINFOCLASS,
        value: *const c_void,
        size: u32,
    ) -> NTSTATUS;
}

fn owned(raw: HANDLE, call: &'static str) -> Result<OwnedHandle> {
    if raw.is_null() || raw == INVALID_HANDLE_VALUE {
        return Err(Error::last(call));
    }
    // SAFETY: A successful creation/open transferred one newly owned handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}
fn wide(s: &OsStr) -> Result<Vec<u16>> {
    let mut units: Vec<_> = s.encode_wide().collect();
    if units.contains(&0) {
        return Err(Error::invalid("UTF-16 argument"));
    }
    units.push(0);
    Ok(units)
}
pub struct Job {
    handle: OwnedHandle,
}
#[derive(Debug)]
pub struct Member {
    pub pid: u32,
    pub process_start_time: String,
    pub in_our_job: bool,
    pub in_any_job: bool,
    pub image_name: Option<String>,
    pub private_bytes: Option<u64>,
    pub errors: Vec<Error>,
}
#[derive(Debug)]
pub struct MemberSkip {
    pub pid: u32,
    pub error: Error,
}
#[derive(Debug)]
pub struct MemberSnapshot {
    pub members: Vec<Member>,
    pub skipped: Vec<MemberSkip>,
}
/// What one pass over the error modes of a job did.
#[derive(Debug, Default)]
pub struct ErrorModes {
    pub repaired: Vec<RepairedErrorMode>,
    pub failed: Vec<MemberSkip>,
}
#[derive(Debug)]
pub struct RepairedErrorMode {
    pub pid: u32,
    pub image_name: Option<String>,
}
#[derive(Debug)]
pub enum TargetError {
    NotInJob,
    Mismatch,
    Call(Error),
}
impl Job {
    pub fn new() -> Result<Self> {
        // SAFETY: Null attributes explicitly create a non-inheritable unnamed job.
        let handle = owned(
            unsafe { CreateJobObjectW(ptr::null(), ptr::null()) },
            "CreateJobObjectW",
        )?;
        // SAFETY: Zero initialization is valid for this input structure.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: The live job and correctly sized limit structure are valid.
        if unsafe {
            SetInformationJobObject(
                handle.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                mem::size_of_val(&limits) as u32,
            )
        } == 0
        {
            return Err(Error::last("SetInformationJobObject"));
        }
        Ok(Self { handle })
    }
    pub fn members(&self) -> Result<Vec<Member>> {
        Ok(self.members_with_skips()?.members)
    }
    /// The pids in this job. Any of these processes can end at any time, and its pid can then name another one.
    fn ids(&self) -> Result<Vec<u32>> {
        let mut capacity = 32;
        loop {
            let bytes = mem::size_of::<JOBOBJECT_BASIC_PROCESS_ID_LIST>()
                + capacity * mem::size_of::<usize>();
            let mut storage = vec![0usize; bytes.div_ceil(mem::size_of::<usize>())];
            // SAFETY: Aligned storage has room for the fixed header and id array.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.handle.as_raw_handle(),
                    JobObjectBasicProcessIdList,
                    storage.as_mut_ptr().cast(),
                    (storage.len() * mem::size_of::<usize>()) as u32,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                let error = Error::last("QueryInformationJobObject");
                if error.os_error == ERROR_MORE_DATA {
                    capacity *= 2;
                    continue;
                }
                return Err(error);
            }
            let list = storage.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>();
            // SAFETY: The query initialized the header in aligned storage. No
            // reference to the fixed-size struct bounds the variable-length array.
            let count = unsafe { ptr::addr_of!((*list).NumberOfProcessIdsInList).read() } as usize;
            let offset = mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList);
            let supplied =
                (storage.len() * mem::size_of::<usize>() - offset) / mem::size_of::<usize>();
            if count > supplied {
                return Err(Error::invalid("QueryInformationJobObject id count"));
            }
            // SAFETY: The checked count fits the supplied allocation, and the id
            // pointer derives directly from that allocation rather than a field reference.
            let ids =
                unsafe { std::slice::from_raw_parts(storage.as_ptr().byte_add(offset), count) };
            return Ok(ids.iter().map(|pid| *pid as u32).collect());
        }
    }
    pub fn members_with_skips(&self) -> Result<MemberSnapshot> {
        let mut members = Vec::new();
        let mut skipped = Vec::new();
        for pid in self.ids()? {
            // SAFETY: Opened only for a snapshot; the resulting handle binds all queries.
            let raw = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pid,
                )
            };
            let opened = owned(raw, "OpenProcess job member");
            if matches!(&opened, Err(e) if e.os_error == ERROR_INVALID_PARAMETER) {
                continue;
            }
            let Some(handle) = kept(pid, opened, &mut skipped) else {
                continue;
            };
            let Some(created) = kept(pid, creation_time(&handle), &mut skipped) else {
                continue;
            };
            let process_start_time = created.to_string();
            let mut errors = Vec::new();
            let image_name = query_value(image_name(&handle), &mut errors);
            let private_bytes = query_value(private_bytes(&handle), &mut errors);
            // SAFETY: The same handle also grants synchronization. A dead
            // process may still be openable while its original handle is held.
            match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
                WAIT_OBJECT_0 => continue,
                WAIT_TIMEOUT => {}
                _ => return Err(Error::last("WaitForSingleObject job member")),
            }
            if !in_job(&handle, self.handle.as_raw_handle())? {
                continue;
            }
            members.push(Member {
                pid,
                process_start_time,
                in_our_job: true,
                in_any_job: in_job(&handle, ptr::null_mut())?,
                image_name,
                private_bytes,
                errors,
            });
        }
        Ok(MemberSnapshot { members, skipped })
    }
    /// Looks at the error mode of each process in this job and adds `SEM_NOGPFAULTERRORBOX` where it is missing, so that a
    /// crash does not go to Windows Error Reporting. What a process changes in the instant between the two calls is lost.
    pub fn repair_error_modes(&self) -> Result<ErrorModes> {
        let mut pass = ErrorModes::default();
        for pid in self.ids()? {
            let repaired = self.repair_error_mode(pid);
            if let Some(Some(handle)) = kept(pid, repaired, &mut pass.failed) {
                // The name is only for the log; the process has its flag all the same.
                let image_name = image_name(&handle).ok();
                pass.repaired.push(RepairedErrorMode { pid, image_name });
            }
        }
        Ok(pass)
    }
    /// Gives the process if it was without the flag and has it now.
    fn repair_error_mode(&self, pid: u32) -> Result<Option<OwnedHandle>> {
        // SAFETY: One open acquires the rights for the membership, the question and the change.
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION,
                0,
                pid,
            )
        };
        let handle = match owned(raw, "OpenProcess error mode") {
            // It has ended since the list was made.
            Err(error) if error.os_error == ERROR_INVALID_PARAMETER => return Ok(None),
            opened => opened?,
        };
        // Its pid can be that of a process outside by now.
        if !in_job(&handle, self.handle.as_raw_handle())? {
            return Ok(None);
        }
        let mode = error_mode(&handle)?;
        if mode & SEM_NOGPFAULTERRORBOX != 0 {
            return Ok(None);
        }
        set_error_mode(&handle, mode | SEM_NOGPFAULTERRORBOX)?;
        Ok(Some(handle))
    }
    /// Opens a running process of this job by its pid and its creation time. While the result is held, Windows gives the
    /// pid to no other process.
    pub fn open_member(&self, pid: u32, start: &str) -> std::result::Result<Process, TargetError> {
        // SAFETY: One open acquires the rights for identity, membership and termination.
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        let handle = owned(raw, "OpenProcess member").map_err(|_| TargetError::Mismatch)?;
        let process = Process {
            creation_time: creation_time(&handle).map_err(TargetError::Call)?,
            handle,
            pid,
        };
        // An ended process can still have the matching creation time while handles remain.
        if process.process_start_time() != start
            || !process.is_running().map_err(TargetError::Call)?
        {
            return Err(TargetError::Mismatch);
        }
        if !in_job(&process.handle, self.handle.as_raw_handle()).map_err(TargetError::Call)? {
            return Err(TargetError::NotInJob);
        }
        Ok(process)
    }
    pub fn terminate_member(
        &self,
        pid: u32,
        start: &str,
        code: u32,
    ) -> std::result::Result<(), TargetError> {
        self.open_member(pid, start)?
            .terminate(code)
            .map_err(TargetError::Call)
    }
    pub fn spawn(&self, spec: &Spawn) -> Result<Child> {
        self.spawn_registered(spec, |_| {})
    }
    /// Register the held identity of a child that is in the job and has not run yet.
    pub fn spawn_registered(
        &self,
        spec: &Spawn,
        register: impl FnOnce(&Arc<Process>),
    ) -> Result<Child> {
        let mut command = command_line(&spec.exe, &spec.args)?;
        let exe = wide(spec.exe.as_os_str())?;
        if !spec.current_dir.is_absolute() {
            return Err(Error::invalid("absolute child current directory"));
        }
        let current_dir = wide(spec.current_dir.as_os_str())?;
        let environment = spec.environment.build()?;
        let log = |create: fn(&Path, &str, &str, u64) -> io::Result<TextLog>| {
            create(&spec.log_dir, &spec.instance, &spec.run, LOG_ROTATION_BYTES)
                .map_err(|e| Error::io("open child output", e))
        };
        let events = spec
            .events_on_stdout
            .then(|| log(TextLog::events))
            .transpose()?;
        let output = Output::new(log(TextLog::new)?, events);
        let (out_read, out_write) = pipe()?;
        let (err_read, err_write) = pipe()?;
        let attributes = inheritable();
        let nul = wide(OsStr::new("NUL"))?;
        // SAFETY: NUL is a terminated device name; only the child inherits this read handle.
        let input = owned(
            unsafe {
                CreateFileW(
                    nul.as_ptr(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    &attributes,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    ptr::null_mut(),
                )
            },
            "CreateFileW NUL",
        )?;
        let handles = [
            input.as_raw_handle(),
            out_write.as_raw_handle(),
            err_write.as_raw_handle(),
        ];
        // The child is created inside the job. Assigned after creation, it would stay
        // suspended outside every job if this process ended between the two calls.
        let jobs = [self.handle.as_raw_handle()];
        let mut list = Attributes::new()?;
        for (attribute, value) in [
            (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles[..]),
            (PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs[..]),
        ] {
            // SAFETY: Each value points to live handles retained until CreateProcessW
            // returns: exactly the three inheritable standard handles, or this job.
            if unsafe {
                UpdateProcThreadAttribute(
                    list.pointer(),
                    0,
                    attribute as usize,
                    value.as_ptr().cast(),
                    mem::size_of_val(value),
                    ptr::null_mut(),
                    ptr::null(),
                )
            } == 0
            {
                return Err(Error::last("UpdateProcThreadAttribute"));
            }
        }
        // SAFETY: Zero is the initial state of both startup and output structures.
        let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
        startup.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = list.pointer();
        // SAFETY: Zero is valid before CreateProcessW fills PROCESS_INFORMATION.
        let mut info: PROCESS_INFORMATION = unsafe { mem::zeroed() };
        // SAFETY: All terminated strings, the mutable command, explicit environment,
        // attribute storage and standard handles remain live for the entire call.
        let created = unsafe {
            CreateProcessW(
                exe.as_ptr(),
                command.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                // Suspended only until `register` has run: the guardian admits a
                // child's hello only for an identity it has registered.
                CREATE_SUSPENDED
                    | CREATE_NO_WINDOW
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT,
                environment.as_ptr().cast(),
                current_dir.as_ptr(),
                (&raw const startup).cast(),
                &mut info,
            )
        };
        let create_error = if created == 0 {
            Some(Error::last("CreateProcessW"))
        } else {
            None
        };
        // No guardian copy of a child's pipe ends survives this point.
        drop((input, out_write, err_write));
        if let Some(error) = create_error {
            return Err(error);
        }
        let process_handle = owned(info.hProcess, "CreateProcessW process handle")?;
        let thread_handle = owned(info.hThread, "CreateProcessW thread handle")
            .map_err(|error| cleanup_start(&process_handle, error))?;
        let started = (|| {
            let creation_time = creation_time(&process_handle)?;
            output.start(File::from(out_read), 0)?;
            output.start(File::from(err_read), 1)?;
            Ok(creation_time)
        })();
        let creation_time = match started {
            Ok(time) => time,
            Err(error) => return Err(cleanup_start(&process_handle, error)),
        };
        let process = Arc::new(Process {
            handle: process_handle,
            pid: info.dwProcessId,
            creation_time,
        });
        if let Err(payload) =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| register(&process)))
        {
            // The child is still suspended: end it before the panic goes on.
            let _ = cleanup_start(
                &process.handle,
                Error {
                    call: "registration callback",
                    os_error: 0,
                    cleanup: vec![],
                },
            );
            std::panic::resume_unwind(payload);
        }
        let resumed = (|| {
            // SAFETY: This is the primary thread returned by our suspended creation.
            if unsafe { ResumeThread(thread_handle.as_raw_handle()) } == u32::MAX {
                return Err(Error::last("ResumeThread"));
            }
            Ok(())
        })();
        if let Err(error) = resumed {
            return Err(cleanup_start(&process.handle, error));
        }
        Ok(Child {
            process,
            output,
            role: spec.role.clone(),
            instance: spec.instance.clone(),
        })
    }
}
/// A value without which a member cannot be listed; without it, the member is recorded as skipped.
fn kept<T>(pid: u32, result: Result<T>, skipped: &mut Vec<MemberSkip>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            skipped.push(MemberSkip { pid, error });
            None
        }
    }
}
fn query_value<T>(result: Result<T>, errors: &mut Vec<Error>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            errors.push(error);
            None
        }
    }
}
fn image_name(handle: &OwnedHandle) -> Result<String> {
    let mut buffer = vec![0u16; 32768];
    let mut size = buffer.len() as u32;
    // SAFETY: The held limited-query handle and writable UTF-16 buffer remain live.
    if unsafe {
        QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut size)
    } == 0
    {
        return Err(Error::last("QueryFullProcessImageNameW"));
    }
    let path = &buffer[..size as usize];
    let begin = path
        .iter()
        .rposition(|unit| *unit == u16::from(b'\\') || *unit == u16::from(b'/'))
        .map_or(0, |i| i + 1);
    // Only the final component leaves this function; no error contains the folder.
    Ok(String::from_utf16_lossy(&path[begin..]))
}
fn private_bytes(handle: &OwnedHandle) -> Result<u64> {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: The same limited-query handle is held; the EX buffer is live and correctly sized.
    if unsafe {
        K32GetProcessMemoryInfo(handle.as_raw_handle(), (&raw mut memory).cast(), memory.cb)
    } == 0
    {
        return Err(Error::last("K32GetProcessMemoryInfo"));
    }
    Ok(memory.PrivateUsage as u64)
}
fn cleanup_start(handle: &OwnedHandle, mut error: Error) -> Error {
    if let Err(cleanup) = terminate(handle, 1) {
        error.cleanup.push(cleanup);
    }
    // SAFETY: Reap only our held process, with a bounded cleanup wait.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 5000) } {
        WAIT_OBJECT_0 => {}
        WAIT_TIMEOUT => error.cleanup.push(Error {
            call: "WaitForSingleObject start cleanup",
            os_error: WAIT_TIMEOUT,
            cleanup: vec![],
        }),
        _ => error
            .cleanup
            .push(Error::last("WaitForSingleObject start cleanup")),
    }
    error
}
fn inheritable() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    }
}
fn pipe() -> Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: Null attributes create both ends non-inheritable from the start.
    if unsafe { CreatePipe(&mut read, &mut write, ptr::null(), 0) } == 0 {
        return Err(Error::last("CreatePipe"));
    }
    let read = owned(read, "CreatePipe read")?;
    let write = owned(write, "CreatePipe write")?;
    // SAFETY: Only the child's write end is made inheritable.
    if unsafe {
        SetHandleInformation(
            write.as_raw_handle(),
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        )
    } == 0
    {
        return Err(Error::last("SetHandleInformation"));
    }
    Ok((read, write))
}
struct Attributes(Vec<usize>);
impl Attributes {
    fn new() -> Result<Self> {
        let mut bytes = 0;
        // Two attributes: the handle list and the job list.
        // SAFETY: The documented sizing query writes only the required size.
        unsafe {
            InitializeProcThreadAttributeList(ptr::null_mut(), 2, 0, &mut bytes);
        }
        if bytes == 0 {
            return Err(Error::last("InitializeProcThreadAttributeList size"));
        }
        let mut storage = vec![0usize; bytes.div_ceil(mem::size_of::<usize>())];
        // SAFETY: Storage is pointer-aligned and at least the queried size.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 2, 0, &mut bytes)
        } == 0
        {
            // Do not delete an uninitialized attribute list.
            let error = Error::last("InitializeProcThreadAttributeList");
            return Err(error);
        }
        Ok(Self(storage))
    }
    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: This list was initialized once and remains live until deletion.
        unsafe {
            DeleteProcThreadAttributeList(self.pointer());
        }
    }
}
pub struct Spawn {
    pub exe: PathBuf,
    pub args: Vec<OsString>,
    pub current_dir: PathBuf,
    pub environment: Environment,
    pub log_dir: PathBuf,
    /// The child hands over finished lines of its own log on stdout.
    pub events_on_stdout: bool,
    pub role: String,
    pub instance: String,
    pub run: String,
}
pub struct Process {
    handle: OwnedHandle,
    pid: u32,
    creation_time: u64,
}
impl Process {
    pub fn pid(&self) -> u32 {
        self.pid
    }
    pub fn process_start_time(&self) -> String {
        self.creation_time.to_string()
    }
    pub fn is_running(&self) -> Result<bool> {
        // SAFETY: The handle is held since the process was created or opened, and grants synchronization.
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(true),
            WAIT_OBJECT_0 => Ok(false),
            _ => Err(Error::last("WaitForSingleObject")),
        }
    }
    pub fn terminate(&self, code: u32) -> Result<()> {
        terminate(&self.handle, code)
    }
    /// Ends the process because its start cannot be completed, and waits for that for up to five seconds. The error says why,
    /// and then also what failed here.
    pub fn undo_start(&self, error: Error) -> Error {
        cleanup_start(&self.handle, error)
    }
    pub fn wait_until(&self, deadline: Instant) -> Result<bool> {
        let millis = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min((INFINITE - 1) as u128) as u32;
        // SAFETY: A held process handle remains valid even after the process ends.
        match unsafe { WaitForSingleObject(self.handle.as_raw_handle(), millis) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(Error::last("WaitForSingleObject")),
        }
    }
    /// What all threads of the process have used of the processors since its start.
    pub fn processor_time(&self) -> Result<Duration> {
        let [_, kernel, user] = times(&self.handle)?;
        let time = kernel.saturating_add(user);
        Ok(Duration::from_nanos(time.saturating_mul(100)))
    }
    /// Whether a native debugger is attached, or somebody holds every thread of the process, as a tool that suspends it does.
    pub fn stopped(&self) -> Result<Option<Stopped>> {
        let mut debugger = 0;
        // SAFETY: The held handle grants queries, and the output is live.
        if unsafe { CheckRemoteDebuggerPresent(self.handle.as_raw_handle(), &mut debugger) } == 0 {
            return Err(Error::last("CheckRemoteDebuggerPresent"));
        }
        if debugger != 0 {
            return Ok(Some(Stopped::Debugger));
        }
        let suspended = Snapshot::of_the_threads(&self.handle)?.is_suspended()?;
        Ok(suspended.then_some(Stopped::Suspended))
    }
}
pub struct Child {
    pub process: Arc<Process>,
    output: Arc<Output>,
    role: String,
    instance: String,
}
#[derive(Debug)]
pub struct EndReport {
    pub role: String,
    pub instance: String,
    pub pid: u32,
    pub process_start_time: String,
    pub exit_code: u32,
    pub exit_code_name: &'static str,
    pub end_class: Option<EndClass>,
    pub stdio_log_path: PathBuf,
    pub last_log_lines: Vec<String>,
    pub output_error: Option<Error>,
}
#[derive(Debug)]
pub struct EndFailure {
    pub error: Error,
    pub exit_code: Option<u32>,
    pub end_class: Option<EndClass>,
    pub stdio_log_path: Option<PathBuf>,
    pub last_log_lines: Vec<String>,
}
impl Child {
    /// The last lines of output so far, which the report of the end has as well.
    pub fn last_log_lines(&self) -> Vec<String> {
        self.output.partial_snapshot().1
    }
    fn failure(&self, error: Error, exit_code: Option<u32>, done: bool) -> Box<EndFailure> {
        let (stdio_log_path, last_log_lines) = self.output.partial_snapshot();
        Box::new(EndFailure {
            error,
            exit_code,
            end_class: exit_code.and_then(|code| classify(code, done)),
            stdio_log_path,
            last_log_lines,
        })
    }
    /// Both steps of the end in one call. The guardian takes them one by one, with `wait_exit` and `report`.
    pub fn wait(self, session: impl FnOnce(Instant) -> bool) -> Result<EndReport> {
        self.report(self.wait_exit(), session)
            .map_err(|failure| failure.error)
    }
    /// Waits for the process alone and gives its exit code. What it wrote last can still be on its way, and a grandchild can
    /// keep its output open.
    pub fn wait_exit(&self) -> Result<u32> {
        // SAFETY: The child owns a reference to the original process handle.
        if unsafe { WaitForSingleObject(self.process.handle.as_raw_handle(), INFINITE) }
            != WAIT_OBJECT_0
        {
            return Err(Error::last("WaitForSingleObject"));
        }
        let mut code = 0;
        // SAFETY: The process has ended and the output points to a live DWORD.
        if unsafe { GetExitCodeProcess(self.process.handle.as_raw_handle(), &mut code) } == 0 {
            return Err(Error::last("GetExitCodeProcess"));
        }
        Ok(code)
    }
    /// Drains the output of a process that has ended, and says what is known about the end. `exit` comes from `wait_exit`.
    /// The callback shares the drain deadline and supplies facts from a session without coupling this library to IPC.
    pub fn report(
        &self,
        exit: Result<u32>,
        session: impl FnOnce(Instant) -> bool,
    ) -> std::result::Result<EndReport, Box<EndFailure>> {
        let code = exit.map_err(|error| self.failure(error, None, false))?;
        let deadline = Instant::now() + DRAIN_GRACE;
        self.output.wait(deadline);
        let done = session(deadline);
        let (stdio_log_path, last_log_lines, output_error) = self
            .output
            .snapshot()
            .map_err(|error| self.failure(error, Some(code), done))?;
        Ok(EndReport {
            role: self.role.clone(),
            instance: self.instance.clone(),
            pid: self.process.pid,
            process_start_time: self.process.process_start_time(),
            exit_code: code,
            exit_code_name: exit_code_name(code),
            end_class: classify(code, done),
            stdio_log_path,
            last_log_lines,
            output_error,
        })
    }
}
/// The creation time as Windows gives it, and the processor time in the kernel and outside it, all in units of 100 ns.
fn times(handle: &OwnedHandle) -> Result<[u64; 3]> {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: All output pointers are live and this held handle grants query rights.
    if unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut start,
            &mut end,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(Error::last("GetProcessTimes"));
    }
    Ok([start, kernel, user]
        .map(|time| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)))
}
fn creation_time(handle: &OwnedHandle) -> Result<u64> {
    times(handle).map(|[start, ..]| start)
}
fn in_job(handle: &OwnedHandle, job: HANDLE) -> Result<bool> {
    let mut result = 0;
    // SAFETY: Both handles are live (or job is null for the any-job query).
    if unsafe { IsProcessInJob(handle.as_raw_handle(), job, &mut result) } == 0 {
        return Err(Error::last("IsProcessInJob"));
    }
    Ok(result != 0)
}
/// The error mode as Windows keeps it: that of `GetErrorMode` with `SEM_FAILCRITICALERRORS` (1) the other way round. So 0x8003
/// is 0x8002 here, and only a value that was read may be written back.
fn error_mode(handle: &OwnedHandle) -> Result<u32> {
    let mut mode = 0u32;
    // SAFETY: The held handle grants limited queries, and this question has an answer of four bytes.
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw_handle(),
            ProcessDefaultHardErrorMode,
            (&raw mut mode).cast(),
            mem::size_of_val(&mode) as u32,
            ptr::null_mut(),
        )
    };
    succeeded(status, "NtQueryInformationProcess error mode")?;
    Ok(mode)
}
fn set_error_mode(handle: &OwnedHandle, mode: u32) -> Result<()> {
    // SAFETY: The held handle grants the change, and this kind of information is four bytes long.
    let status = unsafe {
        NtSetInformationProcess(
            handle.as_raw_handle(),
            ProcessDefaultHardErrorMode,
            (&raw const mode).cast(),
            mem::size_of_val(&mode) as u32,
        )
    };
    succeeded(status, "NtSetInformationProcess error mode")
}
fn succeeded(status: NTSTATUS, call: &'static str) -> Result<()> {
    if status >= 0 {
        return Ok(());
    }
    Err(Error {
        call,
        // SAFETY: The call has no conditions.
        os_error: unsafe { RtlNtStatusToDosError(status) },
        cleanup: vec![],
    })
}
fn terminate(handle: &OwnedHandle, code: u32) -> Result<()> {
    // SAFETY: The original or validated handle grants PROCESS_TERMINATE.
    if unsafe { TerminateProcess(handle.as_raw_handle(), code) } == 0 {
        return Err(Error::last("TerminateProcess"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_member_that_cannot_be_queried_is_recorded_as_skipped() {
        let refused = Error {
            call: "OpenProcess job member",
            os_error: ERROR_ACCESS_DENIED,
            cleanup: vec![],
        };
        let mut skipped = Vec::new();
        assert!(kept::<OwnedHandle>(7, Err(refused.clone()), &mut skipped).is_none());
        assert_eq!(kept(8, Ok(42_u64), &mut skipped), Some(42));
        let [only] = &skipped[..] else {
            panic!("{skipped:?}")
        };
        assert_eq!((only.pid, &only.error), (7, &refused));
    }
    #[test]
    fn failed_optional_queries_keep_one_error_and_no_value() {
        for call in ["QueryFullProcessImageNameW", "K32GetProcessMemoryInfo"] {
            let injected = Error {
                call,
                os_error: ERROR_ACCESS_DENIED,
                cleanup: vec![],
            };
            let mut errors = Vec::new();
            assert_eq!(query_value::<u64>(Err(injected.clone()), &mut errors), None);
            assert_eq!(errors, vec![injected]);
            assert_eq!(query_value(Ok(42_u64), &mut errors), Some(42));
            assert_eq!(errors.len(), 1);
        }
    }
    fn this_process() -> OwnedHandle {
        // SAFETY: The pseudo-handle of this process always works, and the copy is owned.
        unsafe {
            let mut raw = ptr::null_mut();
            let itself = GetCurrentProcess();
            let copied = DuplicateHandle(
                itself,
                itself,
                itself,
                &mut raw,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            );
            assert_ne!(copied, 0, "DuplicateHandle");
            owned(raw, "DuplicateHandle").unwrap()
        }
    }
    #[test]
    fn a_process_that_works_uses_processor_time_and_runs_without_one_of_its_threads() {
        let handle = this_process();
        let this = Process {
            creation_time: creation_time(&handle).unwrap(),
            handle,
            pid: std::process::id(),
        };
        let (runs, running) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            runs.send(()).unwrap();
            std::thread::park();
        });
        // Held only once it has started, so that it cannot hold the lock of the heap or of the loader, which the snapshot
        // needs.
        running.recv_timeout(Duration::from_secs(20)).unwrap();
        // SAFETY: The join handle keeps the thread's handle, which has every right.
        assert_eq!(unsafe { SuspendThread(thread.as_raw_handle()) }, 0);
        let stopped = this.stopped();
        // SAFETY: As above.
        assert_eq!(unsafe { ResumeThread(thread.as_raw_handle()) }, 1);
        thread.thread().unpark();
        thread.join().unwrap();
        assert_eq!(stopped, Ok(None));

        let (begun, before) = (Instant::now(), this.processor_time().unwrap());
        let used = || this.processor_time().unwrap() - before;
        while used() < Duration::from_millis(200) {
            assert!(begun.elapsed() < Duration::from_secs(60), "{:?}", used());
        }
        // Not more than all processors can give, with some room for how Windows counts.
        let threads = std::thread::available_parallelism().unwrap().get() as u32;
        let most = begun.elapsed() * threads + Duration::from_millis(100);
        assert!(used() <= most, "{:?} of {most:?}", used());
    }
    #[test]
    fn a_process_outside_the_job_keeps_its_error_mode() {
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let this = this_process();
        let before = error_mode(&this).unwrap();
        let without = before & !SEM_NOGPFAULTERRORBOX;
        set_error_mode(&this, without).unwrap();
        // As if this process had got the pid of a member that has ended.
        let repaired = job.repair_error_mode(std::process::id());
        let after = error_mode(&this);
        set_error_mode(&this, before).unwrap();
        assert!(matches!(repaired, Ok(None)), "{repaired:?}");
        assert_eq!(after, Ok(without));
    }
    #[test]
    fn a_member_that_has_ended_since_the_list_was_made_is_no_failure() {
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        // This test program again, without a test, so it ends at once.
        let mut ended = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "no test"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = ended.id();
        assert!(ended.wait().unwrap().success());
        // Its last handle is closed, so Windows has let go of it, and opening its pid fails. (Had Windows given the pid to
        // another process meanwhile, that one would be outside the job, with the same answer.)
        drop(ended);
        let repaired = job.repair_error_mode(pid);
        assert!(matches!(repaired, Ok(None)), "{repaired:?}");
    }
    #[test]
    fn a_job_that_cannot_take_the_child_fails_its_creation() {
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let mut raw = ptr::null_mut();
        // SAFETY: Both pseudo-handles and the job handle are live; the copy is owned below.
        let copied = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                job.handle.as_raw_handle(),
                GetCurrentProcess(),
                &mut raw,
                SYNCHRONIZE,
                0,
                0,
            )
        };
        assert_ne!(copied, 0, "DuplicateHandle");
        // Without the right to assign processes, this handle cannot take a child.
        let refusing = Job {
            handle: owned(raw, "DuplicateHandle").unwrap(),
        };
        let folder =
            std::env::temp_dir().join(format!("supervise refusing job {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // This test program exists, and with --list it would only print test names.
        let started = refusing.spawn(&Spawn {
            exe: std::env::current_exe().unwrap(),
            args: vec!["--list".into()],
            current_dir: folder.clone(),
            environment: Environment::default(),
            log_dir: folder.clone(),
            role: "test".into(),
            instance: "refused".into(),
            run: "0123456789abcdef0123456789abcdef".into(),
            events_on_stdout: false,
        });
        let _ = std::fs::remove_dir_all(&folder);
        let error = started.err().expect("a child was created outside its job");
        assert_eq!(
            (error.call, error.os_error),
            ("CreateProcessW", ERROR_ACCESS_DENIED)
        );
    }
}
