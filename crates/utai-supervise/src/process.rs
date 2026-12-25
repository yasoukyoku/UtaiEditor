// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{
    Error, Result, classify,
    environment::Environment,
    exit_code_name,
    output::{DRAIN_GRACE, Output},
    quoting::command_line,
    snapshot::{self, DumpChoice, DumpError, DumpKind, DumpSource, Snapshot},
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
        NtQueryInformationProcess, PROCESSINFOCLASS, ProcessBasicInformation,
        ProcessDefaultHardErrorMode,
    },
    Win32::{
        Foundation::*,
        Security::SECURITY_ATTRIBUTES,
        Storage::FileSystem::*,
        System::{
            Diagnostics::Debug::{
                CheckRemoteDebuggerPresent, ReadProcessMemory, SEM_NOGPFAULTERRORBOX,
            },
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
    pub fn ids(&self) -> Result<Vec<u32>> {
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
        Ok(forbid_error_reports(&handle)?.then_some(handle))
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
    /// Opens the processes of this job whose pids are not `known`. One that cannot be opened is left out. While a process is
    /// held, Windows gives its pid to no other one, so a caller that holds what it got gets each one once.
    pub fn open_others(&self, known: impl Fn(u32) -> bool) -> Result<Vec<Process>> {
        let others = self.ids()?.into_iter().filter(|pid| !known(*pid));
        let open = |pid| {
            // SAFETY: One open acquires the rights for the identity, the membership and the exit code.
            let raw = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pid,
                )
            };
            let handle = owned(raw, "OpenProcess job member").ok()?;
            // Its pid can be that of a process outside by now.
            let is_member = in_job(&handle, self.handle.as_raw_handle()).ok()?;
            let creation_time = creation_time(&handle).ok()?;
            is_member.then_some(Process {
                handle,
                pid,
                creation_time,
            })
        };
        Ok(others.filter_map(open).collect())
    }
    /// Ends every process of this job, also those of a job inside it. They go a little later.
    pub fn terminate(&self, code: u32) -> Result<()> {
        // SAFETY: The held job handle has every right.
        if unsafe { TerminateJobObject(self.handle.as_raw_handle(), code) } == 0 {
            return Err(Error::last("TerminateJobObject"));
        }
        Ok(())
    }
    /// Whether the job has no process any more. It lets go of a process before that has closed its files, on a loaded machine
    /// most of a second before, so whoever waits for these has to hold the process and wait for its end.
    pub fn is_empty(&self) -> Result<bool> {
        let mut counts = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: The held job handle has every right, and the output is live and has the given size.
        if unsafe {
            QueryInformationJobObject(
                self.handle.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut counts).cast(),
                mem::size_of_val(&counts) as u32,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(Error::last("QueryInformationJobObject"));
        }
        Ok(counts.ActiveProcesses == 0)
    }
    /// Both steps of a start in one call, for tests. The guardian takes them one by one, with `create` and [`Suspended::run`].
    pub fn spawn(&self, spec: &Spawn) -> Result<Child> {
        let (child, suspended) = self.create(spec, None)?;
        suspended.run()?;
        Ok(child)
    }
    /// Creates a child that is in the job and does not run before [`Suspended::run`]. `inner` is a job without a process: the
    /// child and all that it starts are in it too, so it can end them alone. It then lies inside this one.
    ///
    /// Windows can read the whole program before this returns, which takes minutes from a slow drive. Calls on several
    /// threads do not disturb each other: each child gets only its own three handles.
    pub fn create(&self, spec: &Spawn, inner: Option<&Job>) -> Result<(Child, Suspended)> {
        let mut command = command_line(&spec.exe, &spec.args)?;
        let exe = wide(spec.exe.as_os_str())?;
        // SAFETY: Unnamed, not inheritable, reset by hand and not set: no pointer is passed.
        let give_up = owned(
            unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) },
            "CreateEventW",
        )?;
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
        // suspended outside every job if this process ended between the two calls. The
        // order counts: Windows puts each job of the list inside the one before.
        let jobs: Vec<_> = [Some(self), inner]
            .into_iter()
            .flatten()
            .map(|job| job.handle.as_raw_handle())
            .collect();
        let mut list = Attributes::new()?;
        for (attribute, value) in [
            (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles[..]),
            (PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs[..]),
        ] {
            // SAFETY: Each value points to live handles retained until CreateProcessW
            // returns: exactly the three inheritable standard handles, or the jobs.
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
                // Suspended until the caller lets it run: the guardian admits a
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
        // The child has the error mode that this process had at that moment, and while a dump
        // is written that one can lack the flag. A failure is no reason not to start it: a
        // pass over the job tries again, and says it if it fails too.
        let _ = forbid_error_reports(&process_handle);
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
        let suspended = Suspended {
            process: process.clone(),
            thread: thread_handle,
            runs: false,
        };
        let child = Child {
            process,
            output,
            role: spec.role.clone(),
            instance: spec.instance.clone(),
            give_up,
        };
        Ok((child, suspended))
    }
}
/// A process that has been created and has not run yet. If this is dropped, the process ends without having run.
pub struct Suspended {
    process: Arc<Process>,
    /// Its only thread.
    thread: OwnedHandle,
    runs: bool,
}
impl Suspended {
    /// Lets the process run. If that fails, the process ends.
    pub fn run(mut self) -> Result<()> {
        // SAFETY: This is the primary thread returned by our suspended creation.
        if unsafe { ResumeThread(self.thread.as_raw_handle()) } == u32::MAX {
            return Err(Error::last("ResumeThread"));
        }
        self.runs = true;
        Ok(())
    }
}
impl Drop for Suspended {
    fn drop(&mut self) {
        if !self.runs {
            // It fails only for a process that has ended already.
            let _ = self.process.terminate(1);
        }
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
/// The bytes that the machine can still commit before it reaches its commit limit.
fn commit_headroom() -> Result<u64> {
    let mut performance = PERFORMANCE_INFORMATION {
        cb: mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    // SAFETY: The buffer is live and its size is the one given.
    if unsafe { K32GetPerformanceInfo(&mut performance, performance.cb) } == 0 {
        return Err(Error::last("K32GetPerformanceInfo"));
    }
    // In pages.
    let free = performance
        .CommitLimit
        .saturating_sub(performance.CommitTotal);
    Ok((free as u64).saturating_mul(performance.PageSize as u64))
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
    /// The last part of the path of its program. Windows no longer knows it when the process has ended.
    pub fn image_name(&self) -> Result<String> {
        image_name(&self.handle)
    }
    /// The code with which it ended, or `None` while it runs.
    pub fn exit_code(&self) -> Result<Option<u32>> {
        if self.is_running()? {
            return Ok(None);
        }
        exit_code(&self.handle).map(Some)
    }
    pub fn terminate(&self, code: u32) -> Result<()> {
        terminate(&self.handle, code)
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
    /// The memory that the process has for itself.
    pub fn private_bytes(&self) -> Result<u64> {
        private_bytes(&self.handle)
    }
    /// Whether the loader of Windows still has the process: it has not begun yet, or it reads the program and the libraries
    /// that this needs, for which it can wait for minutes on a slow disk. Nothing of the program itself has run then.
    ///
    /// The processor time does not tell this. A process that waits in its loader has used 0 to 16 ms, 3 to 5 ms if its cycles
    /// are counted, and one that runs and waits from its first line on has used 0 to 31 ms, or 4 to 11.
    ///
    /// The loader says it itself, in the environment block of the process: it sets `Ldr` when it begins, and a flag as long
    /// as it works. Windows documents the block and `Ldr`, but not the flag. A test of this package reads it on every
    /// Windows on which the tests run.
    pub fn is_loading(&self) -> Result<bool> {
        /// `ProcessInitializing`, a bit of `CrossProcessFlags`, which windows-sys calls `Reserved6`.
        const INITIALIZING: u32 = 2;
        let mut basic = PROCESS_BASIC_INFORMATION::default();
        // SAFETY: The held handle grants queries, and the output is live and has the given size.
        let status = unsafe {
            NtQueryInformationProcess(
                self.handle.as_raw_handle(),
                ProcessBasicInformation,
                (&raw mut basic).cast(),
                mem::size_of_val(&basic) as u32,
                ptr::null_mut(),
            )
        };
        succeeded(status, "NtQueryInformationProcess basic")?;
        let mut block = PEB::default();
        // SAFETY: Windows copies from the other process or fails, and the output is live and has the given size.
        if unsafe {
            ReadProcessMemory(
                self.handle.as_raw_handle(),
                basic.PebBaseAddress.cast(),
                (&raw mut block).cast(),
                mem::size_of_val(&block),
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(Error::last("ReadProcessMemory"));
        }
        Ok(block.Ldr.is_null() || block.Reserved6 & INITIALIZING != 0)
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
    /// Writes a dump into the file: the stacks and registers of the process, its modules and its handles. Of
    /// [`DumpKind::Snapshot`] the process does nothing for it and runs on meanwhile, because Windows writes what a snapshot
    /// has. As long as that exists, a clone of the process is in its job and commits about as much memory as the process has
    /// for itself. If there can be no snapshot, and always of [`DumpKind::Live`], the dump is that of the process itself,
    /// which stands still until it is finished. The result says which it was, also when the dump failed.
    ///
    /// Windows asks `is_cancelled` again and again, but not while it waits for the file. This function must not run twice at
    /// the same time, because DbgHelp can do only one thing at a time.
    pub fn write_dump(
        &self,
        file: &File,
        kind: DumpKind,
        is_cancelled: &dyn Fn() -> bool,
    ) -> std::result::Result<DumpSource, DumpError> {
        snapshot::write_dump(&self.handle, self.pid, file, kind, is_cancelled)
    }
    /// Which dump of this process to write now, by its private bytes and the commit headroom of the machine.
    pub fn dump_choice(&self) -> DumpChoice {
        DumpChoice::new(private_bytes(&self.handle).ok(), commit_headroom().ok())
    }
}
pub struct Child {
    pub process: Arc<Process>,
    output: Arc<Output>,
    role: String,
    instance: String,
    /// Once set, [`Child::wait_exit`] no longer waits for a process that does not end.
    give_up: OwnedHandle,
}
/// The error of [`Child::wait_exit`] after [`Child::give_up`]: ERROR_CANCELLED.
pub const GIVEN_UP: Error = Error {
    call: "WaitForMultipleObjects",
    os_error: ERROR_CANCELLED,
    cleanup: vec![],
};
#[derive(Debug)]
pub struct EndReport {
    pub role: String,
    pub instance: String,
    pub pid: u32,
    pub process_start_time: String,
    pub exit_code: u32,
    pub exit_code_name: &'static str,
    pub end_class: EndClass,
    pub stdio_log_path: PathBuf,
    pub last_log_lines: Vec<String>,
    pub output_error: Option<Error>,
}
#[derive(Debug)]
pub struct EndFailure {
    pub error: Error,
    pub exit_code: Option<u32>,
    /// `None` without an exit code: such an end has no class.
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
            end_class: exit_code.map(|code| classify(code, done)),
            stdio_log_path,
            last_log_lines,
        })
    }
    /// Ends a [`Child::wait_exit`] of another thread that waits for a process that does not end, and every later one.
    pub fn give_up(&self) -> Result<()> {
        // SAFETY: The event is held by this child.
        if unsafe { SetEvent(self.give_up.as_raw_handle()) } == 0 {
            return Err(Error::last("SetEvent"));
        }
        Ok(())
    }
    /// Both steps of the end in one call. The guardian takes them one by one, with `wait_exit` and `report`.
    pub fn wait(self, session: impl FnOnce(Instant) -> bool) -> Result<EndReport> {
        self.report(self.wait_exit(), session)
            .map_err(|failure| failure.error)
    }
    /// Waits for the process alone and gives its exit code. What it wrote last can still be on its way, and a grandchild can
    /// keep its output open. After [`Child::give_up`] it gives [`GIVEN_UP`] instead, unless the process has ended by then.
    pub fn wait_exit(&self) -> Result<u32> {
        // The process comes first, so that an end wins over a give-up that comes at the same time.
        let handles = [
            self.process.handle.as_raw_handle(),
            self.give_up.as_raw_handle(),
        ];
        // SAFETY: Both handles are held by this child and grant synchronization.
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) } {
            WAIT_OBJECT_0 => {}
            given_up if given_up == WAIT_OBJECT_0 + 1 => return Err(GIVEN_UP),
            _ => return Err(Error::last("WaitForMultipleObjects")),
        }
        exit_code(&self.process.handle)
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
/// Of a process that has ended.
fn exit_code(handle: &OwnedHandle) -> Result<u32> {
    let mut code = 0;
    // SAFETY: The held handle grants the query and the output points to a live DWORD.
    if unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut code) } == 0 {
        return Err(Error::last("GetExitCodeProcess"));
    }
    Ok(code)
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
/// Adds `SEM_NOGPFAULTERRORBOX` to the error mode if it is missing, and gives whether it was.
fn forbid_error_reports(handle: &OwnedHandle) -> Result<bool> {
    let mode = error_mode(handle)?;
    let is_missing = mode & SEM_NOGPFAULTERRORBOX == 0;
    if is_missing {
        set_error_mode(handle, mode | SEM_NOGPFAULTERRORBOX)?;
    }
    Ok(is_missing)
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
    use windows_sys::Win32::System::Diagnostics::Debug::{
        MiniDumpWithPrivateReadWriteMemory, MiniDumpWriteDump,
    };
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
    #[ignore = "the program that the next test starts"]
    fn waits_as_a_child() {
        std::thread::sleep(Duration::from_secs(60));
    }
    /// `write_dump` must not run twice at the same time, and the tests of this program run side by side.
    static DUMPS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    /// Runs a dump on a thread of its own once no other dump of these tests runs, so that the test can give up waiting for
    /// it. What it gives comes on the receiver.
    fn aside<T: Send + 'static>(
        dump: impl FnOnce() -> T + Send + 'static,
    ) -> std::sync::mpsc::Receiver<T> {
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _alone = DUMPS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = tell.send(dump());
        });
        told
    }
    /// The process through a handle that lacks the right that a snapshot needs, so its dump is that of the process itself.
    fn without_a_snapshot(process: &Process) -> Process {
        // SAFETY: The caller holds the process, so the pid is its own.
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_INFORMATION
                    | PROCESS_VM_READ
                    | PROCESS_DUP_HANDLE
                    | PROCESS_SUSPEND_RESUME,
                0,
                process.pid,
            )
        };
        Process {
            handle: owned(raw, "OpenProcess").unwrap(),
            pid: process.pid,
            creation_time: process.creation_time,
        }
    }
    #[test]
    fn a_process_runs_on_during_its_dump_unless_there_can_be_no_snapshot() {
        let folder = std::env::temp_dir().join(format!("supervise dump {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let job = Arc::new(Job::new().expect("CreateJobObjectW and SetInformationJobObject"));
        let child = job
            .spawn(&Spawn {
                exe: std::env::current_exe().unwrap(),
                args: [
                    "--exact",
                    "process::tests::waits_as_a_child",
                    "--ignored",
                    "--nocapture",
                ]
                .map(Into::into)
                .into(),
                current_dir: folder.clone(),
                environment: Environment::default(),
                log_dir: folder.clone(),
                role: "test".into(),
                instance: "child".into(),
                run: "0123456789abcdef0123456789abcdef".into(),
                events_on_stdout: false,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        while child.last_log_lines().is_empty() {
            assert!(Instant::now() < deadline, "the child does not run");
            std::thread::sleep(Duration::from_millis(10));
        }
        let members = job.ids().unwrap().len();
        // Writes one dump and tells what the child did meanwhile, and how many processes were in the job.
        let dump_as = |process: &Arc<Process>, kind: DumpKind, cancel: bool| {
            let (process, watched, job) = (process.clone(), child.process.clone(), job.clone());
            let path = folder.join("child.dmp");
            let told = aside(move || {
                let seen = std::cell::Cell::new(None);
                let file = File::create(&path).unwrap();
                let written = process.write_dump(&file, kind, &|| {
                    seen.set(Some((watched.stopped(), job.ids().unwrap().len())));
                    cancel
                });
                drop(file);
                let bytes = std::fs::read(&path).unwrap();
                (written, seen.into_inner().unwrap(), bytes)
            });
            told.recv_timeout(Duration::from_secs(20)).unwrap()
        };
        let dump =
            |process: &Arc<Process>, cancel: bool| dump_as(process, DumpKind::Snapshot, cancel);
        let (written, seen, bytes) = dump(&child.process, false);
        assert_eq!(
            (written, seen),
            (Ok(DumpSource::Snapshot), (Ok(None), members + 1))
        );
        assert!(bytes.starts_with(b"MDMP") && bytes.len() > 10_000);
        // The snapshot goes with the dump. Windows ends its process by itself, which can take a moment.
        let without_a_clone = || {
            let deadline = Instant::now() + Duration::from_secs(20);
            while job.ids().unwrap().len() != members {
                assert!(Instant::now() < deadline, "the snapshot stays");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        without_a_clone();

        // A child without the flag that keeps its crashes away from Windows Error Reporting, as a web engine can be. Its
        // clone has its mode, and a pass over the job meanwhile gives both the flag without a failure.
        let handle = &child.process.handle;
        let mode = error_mode(handle).unwrap();
        set_error_mode(handle, mode & !SEM_NOGPFAULTERRORBOX).unwrap();
        let (process, all, path) = (child.process.clone(), job.clone(), folder.join("child.dmp"));
        let told = aside(move || {
            let pass = std::cell::RefCell::new(None);
            let file = File::create(&path).unwrap();
            let written = process.write_dump(&file, DumpKind::Snapshot, &|| {
                pass.borrow_mut()
                    .get_or_insert_with(|| all.repair_error_modes().unwrap());
                false
            });
            (written, pass.into_inner())
        });
        let (written, pass) = told.recv_timeout(Duration::from_secs(20)).unwrap();
        assert_eq!(written, Ok(DumpSource::Snapshot));
        let pass = pass.unwrap();
        assert!(pass.failed.is_empty(), "{pass:?}");
        // The child and its clone, which has the same name. A console host that Windows gave the child is in the job as well,
        // and it may get the flag too.
        let of_the_child = pass
            .repaired
            .iter()
            .find(|process| process.pid == child.process.pid);
        let name = of_the_child.map(|process| &process.image_name);
        let same = pass
            .repaired
            .iter()
            .filter(|process| Some(&process.image_name) == name);
        let repaired: Vec<_> = same.map(|process| process.pid).collect();
        assert_eq!(repaired.len(), 2, "{pass:?}");
        assert!(repaired.contains(&child.process.pid), "{pass:?}");
        assert_ne!(error_mode(handle).unwrap() & SEM_NOGPFAULTERRORBOX, 0);
        without_a_clone();

        let limited = Arc::new(without_a_snapshot(&child.process));
        let (written, seen, bytes) = dump(&limited, false);
        let suspended = Ok(Some(Stopped::Suspended));
        assert_eq!(seen, (suspended, members));
        let Ok(DumpSource::Process(error)) = written else {
            panic!("{written:?}");
        };
        assert_eq!(
            (error.call, error.os_error),
            ("PssCaptureSnapshot dump", ERROR_ACCESS_DENIED)
        );
        assert!(bytes.starts_with(b"MDMP") && bytes.len() > 10_000);
        assert_eq!(child.process.stopped(), Ok(None));

        // The dump of the process itself, as it was asked for: no clone in the job.
        let (written, seen, bytes) = dump_as(&child.process, DumpKind::Live, false);
        let suspended = Ok(Some(Stopped::Suspended));
        assert_eq!(written, Ok(DumpSource::Live));
        assert_eq!(seen, (suspended, members));
        assert!(bytes.starts_with(b"MDMP") && bytes.len() > 10_000);
        assert_eq!(child.process.stopped(), Ok(None));

        // A dump that fails still says why there was no snapshot.
        let without = Some(("PssCaptureSnapshot dump", ERROR_ACCESS_DENIED));
        for (process, without) in [(&child.process, None), (&limited, without)] {
            let (written, ..) = dump(process, true);
            let DumpError {
                error,
                without_snapshot,
            } = written.unwrap_err();
            // As an HRESULT: ERROR_CANCELLED.
            assert_eq!(
                (error.call, error.os_error),
                ("MiniDumpWriteDump", 0x8007_04C7)
            );
            let without_snapshot = without_snapshot.map(|error| (error.call, error.os_error));
            assert_eq!(without_snapshot, without);
        }
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(child.process.wait_until(deadline).unwrap());
        drop(child);
        let _ = std::fs::remove_dir_all(&folder);
    }
    /// Starts a test of this program as a child. It runs until `line` is in its output.
    fn test_as_a_child(
        job: &Job,
        folder: &Path,
        test: &str,
        more: &[&str],
        environment: Environment,
        line: &str,
    ) -> Child {
        let mut args: Vec<OsString> = ["--exact", test, "--ignored", "--nocapture"]
            .map(Into::into)
            .into();
        args.extend(more.iter().map(Into::into));
        let child = job
            .spawn(&Spawn {
                exe: std::env::current_exe().unwrap(),
                args,
                current_dir: folder.into(),
                environment,
                log_dir: folder.into(),
                role: "test".into(),
                instance: "child".into(),
                run: "0123456789abcdef0123456789abcdef".into(),
                events_on_stdout: false,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let has_said = |lines: Vec<String>| lines.iter().any(|seen| seen.contains(line));
        while !has_said(child.last_log_lines()) {
            assert!(Instant::now() < deadline, "the child does not say {line}");
            std::thread::sleep(Duration::from_millis(10));
        }
        child
    }
    /// Where the text is in the bytes, as UTF-8 and as UTF-16.
    fn places(bytes: &[u8], text: &str) -> [Vec<usize>; 2] {
        let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        [text.as_bytes(), &utf16].map(|needle| {
            let windows = bytes.windows(needle.len()).enumerate();
            windows
                .filter(|(_, window)| *window == needle)
                .map(|(at, _)| at)
                .collect()
        })
    }
    #[test]
    fn a_dump_holds_neither_the_environment_nor_the_command_line_of_the_process() {
        let folder =
            std::env::temp_dir().join(format!("supervise dump text {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let [in_environment, on_command_line] =
            ["environment", "commandline"].map(|what| format!("{what}{nanos:x}x"));
        let environment = Environment {
            set: vec![("UTAI_TEST_MARKER".into(), in_environment.clone().into())],
            ..Environment::default()
        };
        // A filter that matches no test, only so that the text is on the command line.
        let more = ["--skip", on_command_line.as_str()];
        let test = "process::tests::waits_as_a_child";
        let child = test_as_a_child(&job, &folder, test, &more, environment, "running");
        // The dump of a snapshot and that of the process itself, and as a control a dump of the process itself with all the
        // memory that it has for itself, where both texts lie.
        let (process, itself) = (child.process.clone(), without_a_snapshot(&child.process));
        let dumps = folder.clone();
        let told = aside(move || {
            let create = |name: &str| File::create(dumps.join(name)).unwrap();
            let read = |name: &str| std::fs::read(dumps.join(name)).unwrap();
            let kind = DumpKind::Snapshot;
            let snapshot = process.write_dump(&create("snapshot.dmp"), kind, &|| false);
            let of_itself = itself.write_dump(&create("itself.dmp"), kind, &|| false);
            let file = create("memory.dmp");
            // SAFETY: The process and the file are held, and nothing else is passed.
            let memory = unsafe {
                MiniDumpWriteDump(
                    itself.handle.as_raw_handle(),
                    itself.pid,
                    file.as_raw_handle(),
                    MiniDumpWithPrivateReadWriteMemory,
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                )
            };
            let memory = match memory {
                0 => Err(Error::last("MiniDumpWriteDump")),
                _ => Ok(()),
            };
            drop(file);
            (
                (snapshot, read("snapshot.dmp")),
                (of_itself, read("itself.dmp")),
                (memory, read("memory.dmp")),
            )
        });
        let written = told.recv_timeout(Duration::from_secs(20));
        // Its end also ends a dump that waits.
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(20);
        let _ = child.process.wait_until(deadline);
        let _ = told.recv_timeout(Duration::from_secs(20));
        drop(child);
        let _ = std::fs::remove_dir_all(&folder);
        let ((snapshot, in_snapshot), (of_itself, of_itself_bytes), (memory, in_memory)) =
            written.unwrap();
        assert_eq!(snapshot, Ok(DumpSource::Snapshot));
        let Ok(DumpSource::Process(error)) = of_itself else {
            panic!("{of_itself:?}");
        };
        assert_eq!(
            (error.call, error.os_error),
            ("PssCaptureSnapshot dump", ERROR_ACCESS_DENIED)
        );
        assert_eq!(memory, Ok(()));
        // The search finds what is there: the name of the program among the modules, and both texts in the memory.
        let program = std::env::current_exe().unwrap();
        let program = program.file_name().unwrap().to_str().unwrap();
        let texts = [in_environment, on_command_line];
        for (dump, bytes) in [("snapshot", &in_snapshot), ("itself", &of_itself_bytes)] {
            assert!(!places(bytes, program)[1].is_empty(), "{program} in {dump}");
        }
        for text in &texts {
            assert!(!places(&in_memory, text)[1].is_empty(), "{text}");
        }
        let nowhere: [Vec<usize>; 2] = Default::default();
        for (dump, bytes) in [("snapshot", &in_snapshot), ("itself", &of_itself_bytes)] {
            for text in &texts {
                assert_eq!(places(bytes, text), nowhere, "{text} in {dump}");
            }
        }
    }
    #[test]
    #[ignore = "the program that the next test starts"]
    fn reads_what_never_comes_as_a_child() {
        let name = format!(r"\\.\pipe\utai-supervise-test-{}", std::process::id());
        let name = wide(OsStr::new(&name)).unwrap();
        // SAFETY: The name is a live NUL-terminated string.
        let server = unsafe {
            windows_sys::Win32::System::Pipes::CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                0,
                1,
                0,
                0,
                0,
                ptr::null(),
            )
        };
        let _server = owned(server, "CreateNamedPipeW").unwrap();
        // SAFETY: As above. Without FILE_FLAG_OVERLAPPED each read of it waits until it is over.
        let client = unsafe {
            CreateFileW(
                name.as_ptr(),
                FILE_GENERIC_READ,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        let client = owned(client, "CreateFileW").unwrap();
        let (mut read, mut write) = (ptr::null_mut(), ptr::null_mut());
        // SAFETY: Both outputs are live.
        let created = unsafe { CreatePipe(&mut read, &mut write, ptr::null(), 0) };
        assert_ne!(created, 0);
        // The end to write stays open and unused.
        let read = owned(read, "CreatePipe").unwrap();
        let _write = owned(write, "CreatePipe").unwrap();
        let readers = [read, client].map(|handle| {
            std::thread::spawn(move || {
                let (mut byte, mut got) = (0u8, 0);
                // SAFETY: The handle is owned by this thread, and the buffer is live. Nobody writes, so this never returns.
                unsafe {
                    ReadFile(
                        handle.as_raw_handle(),
                        (&raw mut byte).cast(),
                        1,
                        &mut got,
                        ptr::null_mut(),
                    )
                };
            })
        });
        // Well before the parent stops waiting for the line.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !readers
            .iter()
            .all(|reader| waits_in_a_read(reader.as_raw_handle()))
        {
            assert!(
                Instant::now() < deadline,
                "the threads do not wait in ReadFile"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("reading");
        std::thread::sleep(Duration::from_secs(60));
    }
    /// Whether the thread stands in the call of the kernel in `NtReadFile`, in which a synchronous `ReadFile` waits. Its
    /// registers say so; the thread is held for the moment in which they are read.
    #[cfg(target_arch = "x86_64")]
    fn waits_in_a_read(thread: std::os::windows::io::RawHandle) -> bool {
        use windows_sys::Win32::System::{
            Diagnostics::Debug::{CONTEXT, CONTEXT_CONTROL_AMD64, GetThreadContext},
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Threading::{ResumeThread, SuspendThread},
        };
        /// The context of x86_64 lies on 16 bytes.
        #[repr(C, align(16))]
        struct Aligned(CONTEXT);
        let ntdll = wide(OsStr::new("ntdll.dll")).unwrap();
        // SAFETY: ntdll is in every process, and both names are live and NUL-terminated.
        let read = unsafe {
            GetProcAddress(
                GetModuleHandleW(ntdll.as_ptr()),
                c"NtReadFile".as_ptr().cast(),
            )
        };
        let read = read.expect("GetProcAddress NtReadFile") as usize;
        // SAFETY: CONTEXT is plain data, for which zeros are a value.
        let mut context: Aligned = unsafe { std::mem::zeroed() };
        context.0.ContextFlags = CONTEXT_CONTROL_AMD64;
        // SAFETY: The handle of a thread that std started in this process has every right.
        assert_ne!(unsafe { SuspendThread(thread) }, u32::MAX);
        // SAFETY: As above; the context is live and aligned, and its flags ask only for the registers of control.
        let got = unsafe { GetThreadContext(thread, &mut context.0) };
        // SAFETY: As above.
        assert_ne!(unsafe { ResumeThread(thread) }, u32::MAX);
        assert_ne!(got, 0, "GetThreadContext");
        // The stub of the system call is a few bytes long, and a thread that waits in the kernel stands right after it.
        (read..read + 0x20).contains(&(context.0.Rip as usize))
    }
    /// Elsewhere the registers are not read, and the thread has time to get into the call.
    #[cfg(not(target_arch = "x86_64"))]
    fn waits_in_a_read(_: std::os::windows::io::RawHandle) -> bool {
        std::thread::sleep(Duration::from_millis(500));
        true
    }
    /// Writes a dump of this kind of a child whose threads wait in a synchronous read of a pipe that nobody writes.
    fn dump_of_one_that_reads(
        kind: DumpKind,
        name: &str,
    ) -> Option<std::result::Result<DumpSource, DumpError>> {
        let folder = std::env::temp_dir().join(format!("supervise {name} {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let test = "process::tests::reads_what_never_comes_as_a_child";
        let child = test_as_a_child(&job, &folder, test, &[], Environment::default(), "reading");
        let file = File::create(folder.join("child.dmp")).unwrap();
        let process = child.process.clone();
        let told = aside(move || process.write_dump(&file, kind, &|| false));
        let written = told.recv_timeout(Duration::from_secs(20)).ok();
        // Its end also ends a dump that waits.
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(20);
        let _ = child.process.wait_until(deadline);
        let _ = told.recv_timeout(Duration::from_secs(20));
        drop(child);
        let _ = std::fs::remove_dir_all(&folder);
        written
    }
    #[test]
    fn a_snapshot_does_not_wait_for_threads_that_wait_for_a_read() {
        let written = dump_of_one_that_reads(DumpKind::Snapshot, "dump read");
        assert_eq!(written, Some(Ok(DumpSource::Snapshot)));
    }
    #[test]
    fn a_live_dump_does_not_wait_for_threads_that_wait_for_a_read() {
        let written = dump_of_one_that_reads(DumpKind::Live, "live dump read");
        assert_eq!(written, Some(Ok(DumpSource::Live)));
    }
    #[test]
    fn a_dump_is_chosen_by_what_can_be_read_of_the_process_and_the_machine() {
        let folder = std::env::temp_dir().join(format!("supervise choice {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let test = "process::tests::waits_as_a_child";
        let child = test_as_a_child(&job, &folder, test, &[], Environment::default(), "running");
        let choice = child.process.dump_choice();
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(child.process.wait_until(deadline).unwrap());
        drop(child);
        let _ = std::fs::remove_dir_all(&folder);
        let bytes = choice.private_bytes.unwrap();
        let headroom = choice.commit_headroom.unwrap();
        assert!(bytes > 0 && headroom > 0, "{choice:?}");
        assert_eq!(choice, DumpChoice::new(Some(bytes), Some(headroom)));
    }
    #[test]
    fn a_wait_for_a_process_that_does_not_end_can_be_given_up_but_not_its_end() {
        let folder = std::env::temp_dir().join(format!("supervise give up {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let test = "process::tests::waits_as_a_child";
        let child = test_as_a_child(&job, &folder, test, &[], Environment::default(), "running");
        let child = Arc::new(child);
        let waiting = {
            let child = child.clone();
            let (tell, told) = std::sync::mpsc::channel();
            std::thread::spawn(move || tell.send(child.wait_exit()));
            told
        };
        assert!(waiting.recv_timeout(Duration::from_millis(300)).is_err());
        child.give_up().unwrap();
        assert_eq!(
            waiting.recv_timeout(Duration::from_secs(20)).unwrap(),
            Err(GIVEN_UP)
        );
        assert_eq!(child.wait_exit(), Err(GIVEN_UP));
        assert!(child.process.is_running().unwrap());
        // Once it has ended, its end counts.
        child.process.terminate(7).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(child.process.wait_until(deadline).unwrap());
        assert_eq!(child.wait_exit(), Ok(7));
        drop((child, job));
        let _ = std::fs::remove_dir_all(&folder);
    }
    /// This test program again, in a test that only waits.
    fn waiting_child(folder: &Path) -> Spawn {
        std::fs::create_dir_all(folder).unwrap();
        Spawn {
            exe: std::env::current_exe().unwrap(),
            args: [
                "--exact",
                "process::tests::waits_as_a_child",
                "--ignored",
                "--nocapture",
            ]
            .map(Into::into)
            .into(),
            current_dir: folder.into(),
            environment: Environment::default(),
            log_dir: folder.into(),
            role: "test".into(),
            instance: "child".into(),
            run: "0123456789abcdef0123456789abcdef".into(),
            events_on_stdout: false,
        }
    }
    #[test]
    fn a_child_runs_only_once_it_is_let_and_never_if_its_start_is_dropped() {
        let folder = std::env::temp_dir().join(format!("supervise create {}", std::process::id()));
        let spec = waiting_child(&folder);
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let deadline = Instant::now() + Duration::from_secs(20);
        let (child, suspended) = job.create(&spec, None).unwrap();
        assert!(job.ids().unwrap().contains(&child.process.pid));
        assert_eq!(child.process.stopped(), Ok(Some(Stopped::Suspended)));
        assert!(child.last_log_lines().is_empty());
        suspended.run().unwrap();
        while child.last_log_lines().is_empty() {
            assert!(Instant::now() < deadline, "the child does not run");
            std::thread::sleep(Duration::from_millis(10));
        }

        let (dropped, suspended) = job.create(&spec, None).unwrap();
        drop(suspended);
        assert!(dropped.process.wait_until(deadline).unwrap());
        let end = dropped.wait(|_| false).unwrap();
        assert_eq!(end.exit_code, 1);
        // Its first line comes before everything else that it does.
        assert!(end.last_log_lines.is_empty(), "{:?}", end.last_log_lines);
        assert!(child.process.is_running().unwrap());
        drop(job);
        assert!(child.process.wait_until(deadline).unwrap());
        drop(child);
        let _ = std::fs::remove_dir_all(&folder);
    }
    #[test]
    fn a_child_does_not_get_the_handles_of_another_one_that_is_being_created() {
        let folder = std::env::temp_dir().join(format!("supervise handles {}", std::process::id()));
        let spec = waiting_child(&folder);
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        // What the other creation has open: the end to write can be inherited.
        let (read, write) = pipe().unwrap();
        let child = job.spawn(&spec).unwrap();
        drop(write);
        // Nobody can write any more, so the pipe ends, unless the child has the end to write too.
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tell.send(io::Read::read(&mut File::from(read), &mut [0]).ok());
        });
        let end = told.recv_timeout(Duration::from_secs(20));
        let runs = child.process.is_running();
        drop(job);
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(child.process.wait_until(deadline).unwrap());
        drop(child);
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!((end, runs), (Ok(Some(0)), Ok(true)));
    }
    /// For a test that changes the error mode of this program, which the others see too.
    static OWN_MODE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    #[test]
    fn a_child_has_the_flag_against_error_reports_before_it_runs_also_if_its_parent_lacks_it() {
        let folder = std::env::temp_dir().join(format!("supervise flag {}", std::process::id()));
        let spec = waiting_child(&folder);
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let this = this_process();
        let alone = OWN_MODE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = error_mode(&this).unwrap();
        let without = before & !SEM_NOGPFAULTERRORBOX;
        set_error_mode(&this, without).unwrap();
        // As while a dump is written.
        let created = job.create(&spec, None);
        set_error_mode(&this, before).unwrap();
        drop(alone);
        let (child, suspended) = created.unwrap();
        let mode = error_mode(&child.process.handle);
        drop(suspended);
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(child.process.wait_until(deadline).unwrap());
        drop(child);
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(mode, Ok(without | SEM_NOGPFAULTERRORBOX));
    }
    #[test]
    fn a_process_outside_the_job_keeps_its_error_mode() {
        let job = Job::new().expect("CreateJobObjectW and SetInformationJobObject");
        let this = this_process();
        let _alone = OWN_MODE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
