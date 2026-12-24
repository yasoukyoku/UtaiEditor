// SPDX-License-Identifier: GPL-3.0-or-later
//! Launch only through CreateProcessW, with an explicit inherited stream list.
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    mem,
    os::windows::{
        ffi::OsStrExt,
        io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr,
};
use utai_harness::{
    Deadline, Result, end,
    process::{PreparedStart, Process},
};
use windows_sys::Win32::{
    Foundation::{DuplicateHandle, HANDLE},
    Storage::FileSystem::{FILE_GENERIC_READ, FILE_GENERIC_WRITE},
    System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::*,
    },
};

pub struct Started {
    pub process: Process,
    pub query: OwnedHandle,
}
pub struct Spec<'a> {
    pub program: &'a Path,
    pub command_line: &'a OsStr,
    pub environment: &'a [(OsString, OsString)],
    pub current_dir: &'a Path,
    /// The job that the process is born in, so that there is no moment at which it is outside.
    pub job: Option<BorrowedHandle<'a>>,
}
#[derive(Clone, Copy)]
pub enum Mode {
    NoConsole,
    #[cfg(feature = "machine")]
    MinimizedConsole,
    #[cfg(feature = "machine")]
    VisibleConsole,
}
fn wide(value: &OsStr, wait: &Deadline) -> Result<Vec<u16>> {
    let mut value: Vec<_> = value.encode_wide().collect();
    if value.contains(&0) {
        return Err(wait.fail("UTF-16 argument contains NUL"));
    }
    value.push(0);
    Ok(value)
}
fn duplicate(handle: HANDLE, access: u32, inherit: bool, wait: &Deadline) -> Result<OwnedHandle> {
    // SAFETY: Borrow the pseudo-handle of this process for duplication only.
    let process = unsafe { GetCurrentProcess() };
    let mut output = ptr::null_mut();
    // SAFETY: Duplicate a live borrowed handle with explicitly named access supplied by its caller.
    if unsafe {
        DuplicateHandle(
            process,
            handle,
            process,
            &mut output,
            access,
            i32::from(inherit),
            0,
        )
    } == 0
    {
        return Err(wait.os("DuplicateHandle", std::io::Error::last_os_error()));
    }
    // SAFETY: Successful duplication transferred a newly owned handle.
    Ok(unsafe { OwnedHandle::from_raw_handle(output) })
}
struct Attributes(Vec<usize>);
impl Attributes {
    /// Room for the handle list and the job.
    const COUNT: u32 = 2;
    fn new(wait: &Deadline) -> Result<Self> {
        let mut bytes = 0;
        // SAFETY: Documented sizing query.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), Self::COUNT, 0, &mut bytes) };
        if bytes == 0 {
            return Err(wait.os(
                "InitializeProcThreadAttributeList size",
                std::io::Error::last_os_error(),
            ));
        }
        let mut storage = vec![0_usize; bytes.div_ceil(mem::size_of::<usize>())];
        // SAFETY: Aligned writable storage has at least the requested size.
        if unsafe {
            InitializeProcThreadAttributeList(
                storage.as_mut_ptr().cast(),
                Self::COUNT,
                0,
                &mut bytes,
            )
        } == 0
        {
            return Err(wait.os(
                "InitializeProcThreadAttributeList",
                std::io::Error::last_os_error(),
            ));
        }
        Ok(Self(storage))
    }
    /// The handles must stay alive until the process is made: the list keeps the address of the slice.
    fn set(&mut self, attribute: u32, handles: &[HANDLE], wait: &Deadline) -> Result<()> {
        // SAFETY: The caller keeps the slice and its live handles through CreateProcessW.
        if unsafe {
            UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                attribute as usize,
                handles.as_ptr().cast(),
                mem::size_of_val(handles),
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            return Err(wait.os("UpdateProcThreadAttribute", std::io::Error::last_os_error()));
        }
        Ok(())
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: The initialized list stays live until this final release.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}
pub fn prepared(start: PreparedStart, desktop: Option<&str>, wait: &Deadline) -> Result<Started> {
    let input = File::open("NUL").map_err(|error| wait.os("CreateFileW NUL", error))?;
    let spec = Spec {
        program: &start.program,
        command_line: &start.command_line,
        environment: &start.environment,
        current_dir: &start.current_dir,
        job: None,
    };
    streams(
        &spec,
        [
            input.as_handle(),
            start.stdout.as_handle(),
            start.stderr.as_handle(),
        ],
        desktop,
        Mode::NoConsole,
        wait,
    )
}
/// Starts it as Windows does for a user: without standard streams. The files for them stay empty.
pub fn without_streams(
    start: PreparedStart,
    desktop: Option<&str>,
    wait: &Deadline,
) -> Result<Started> {
    let spec = Spec {
        program: &start.program,
        command_line: &start.command_line,
        environment: &start.environment,
        current_dir: &start.current_dir,
        job: None,
    };
    create(&spec, None, desktop, Mode::NoConsole, wait)
}
pub fn streams(
    spec: &Spec<'_>,
    streams: [BorrowedHandle<'_>; 3],
    desktop: Option<&str>,
    mode: Mode,
    wait: &Deadline,
) -> Result<Started> {
    create(spec, Some(streams), desktop, mode, wait)
}
fn create(
    spec: &Spec<'_>,
    streams: Option<[BorrowedHandle<'_>; 3]>,
    desktop: Option<&str>,
    mode: Mode,
    wait: &Deadline,
) -> Result<Started> {
    wait.check()?;
    let executable = wide(spec.program.as_os_str(), wait)?;
    let mut command = wide(spec.command_line, wait)?;
    let directory = wide(spec.current_dir.as_os_str(), wait)?;
    let mut desktop = desktop
        .map(|name| wide(OsStr::new(name), wait))
        .transpose()?;
    let mut pairs = spec.environment.to_vec();
    pairs.sort_by_key(|(key, _)| key.to_string_lossy().to_uppercase());
    let mut environment = Vec::new();
    for (key, value) in pairs {
        let mut pair = key;
        pair.push("=");
        pair.push(value);
        environment.extend(wide(&pair, wait)?);
    }
    environment.push(0);
    if environment.len() == 1 {
        environment.push(0);
    }
    let access = [FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_GENERIC_WRITE];
    let mut owned = Vec::new();
    for (stream, access) in streams.iter().flatten().zip(access) {
        owned.push(duplicate(stream.as_raw_handle(), access, true, wait)?);
    }
    let handles: Vec<_> = owned.iter().map(AsRawHandle::as_raw_handle).collect();
    let job = spec.job.map(|job| [job.as_raw_handle()]);
    let mut attributes = Attributes::new(wait)?;
    if !handles.is_empty() {
        attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles, wait)?;
    }
    if let Some(job) = &job {
        attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, job, wait)?;
    }
    // SAFETY: STARTUPINFOEXW is a plain Windows input record with zero defaults.
    let mut startup: STARTUPINFOEXW = unsafe { mem::zeroed() };
    startup.StartupInfo.cb = mem::size_of::<STARTUPINFOEXW>() as u32;
    if let [input, output, errors] = handles[..] {
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = input;
        startup.StartupInfo.hStdOutput = output;
        startup.StartupInfo.hStdError = errors;
    }
    startup.StartupInfo.lpDesktop = desktop
        .as_mut()
        .map_or(ptr::null_mut(), |name| name.as_mut_ptr());
    startup.lpAttributeList = attributes.0.as_mut_ptr().cast();
    let console = match mode {
        Mode::NoConsole => CREATE_NO_WINDOW,
        #[cfg(feature = "machine")]
        Mode::MinimizedConsole => {
            startup.StartupInfo.dwFlags |= STARTF_USESHOWWINDOW;
            startup.StartupInfo.wShowWindow =
                windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE as u16;
            CREATE_NEW_CONSOLE
        }
        #[cfg(feature = "machine")]
        Mode::VisibleConsole => CREATE_NEW_CONSOLE,
    };
    // SAFETY: Plain process output record initialized by CreateProcessW.
    let mut information: PROCESS_INFORMATION = unsafe { mem::zeroed() };
    // SAFETY: All terminated strings, attributes, environment and handles stay live through this call.
    if unsafe {
        CreateProcessW(
            executable.as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            i32::from(!handles.is_empty()),
            console | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr().cast(),
            directory.as_ptr(),
            (&startup as *const STARTUPINFOEXW).cast(),
            &mut information,
        )
    } == 0
    {
        return Err(wait.os("CreateProcessW", std::io::Error::last_os_error()));
    }
    // SAFETY: The successful start transferred an owned process handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(information.hProcess) };
    // SAFETY: The successful start transferred an owned primary thread handle.
    let thread = unsafe { OwnedHandle::from_raw_handle(information.hThread) };
    drop(thread);
    let query = duplicate(
        handle.as_raw_handle(),
        PROCESS_QUERY_LIMITED_INFORMATION,
        false,
        wait,
    );
    let process = Process::from_started(handle, information.dwProcessId);
    match query {
        Ok(query) => Ok(Started { process, query }),
        Err(error) => {
            end::through_handle(&process, 1, wait)?;
            Err(error)
        }
    }
}
pub fn private_bytes(handle: &OwnedHandle, wait: &Deadline) -> Result<u64> {
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: This limited-query copy came from the process start; the sized output buffer is live.
    if unsafe {
        K32GetProcessMemoryInfo(
            handle.as_raw_handle(),
            (&mut memory as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            memory.cb,
        )
    } == 0
    {
        return Err(wait.os("K32GetProcessMemoryInfo", std::io::Error::last_os_error()));
    }
    Ok(memory.PrivateUsage as u64)
}
