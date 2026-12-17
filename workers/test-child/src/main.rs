// SPDX-License-Identifier: GPL-3.0-or-later
//! Sacrificial process used only by tests. Crash modes deliberately corrupt this process.
mod connect;
use std::{
    io::{self, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command, Stdio},
    time::Duration,
};
use utai_ipc::{ClockSection, ClockSectionName};
use windows_sys::Win32::System::{
    Console::{GetConsoleWindow, GetStdHandle, STD_OUTPUT_HANDLE},
    Diagnostics::Debug::{GetErrorMode, SEM_NOGPFAULTERRORBOX, SetErrorMode},
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    },
    Memory::{GetProcessHeap, HeapAlloc, HeapFree},
    Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW},
};
const MISSING_MODE_EXIT: i32 = 2;
const HELP: &str = "test-child <mode> [options]\nContract modes: accessViolation, fastFail, heapCorruption, stackOverflow, floodStdout <bytes>, spawnGrandchild, clockWriter --kind static|sequence --section <name>.\nTest-only modes: connect [--ask-job-members] [--done-after-ms N] [--exit-after-ms N], exitCode <n>, idle, breakaway, printEnv, printLines <text>..., zeroWrite, spawnNestedGrandchild.\nOther contract modes are not implemented.";

enum Mode {
    Connect(connect::Options),
    Exit(u32),
    Idle,
    AccessViolation,
    FastFail,
    HeapCorruption,
    StackOverflow,
    Flood(u64),
    Grandchild,
    NestedGrandchild,
    Breakaway,
    PrintEnv,
    PrintLines(Vec<String>),
    ZeroWrite,
    Clock {
        sequence: bool,
        section: ClockSectionName,
    },
    Help,
}
pub(crate) fn number(text: &str) -> Result<u32, String> {
    if let Some(hex) = text.strip_prefix("0x") {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid hexadecimal exit code".into());
        }
        u32::from_str_radix(hex, 16).map_err(|_| "exit code exceeds 32 bits".into())
    } else {
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err("invalid decimal exit code".into());
        }
        text.parse().map_err(|_| "exit code exceeds 32 bits".into())
    }
}
fn parse(args: impl IntoIterator<Item = String>) -> Result<Mode, String> {
    let mut args = args.into_iter();
    let mode = args.next().ok_or("a mode is required")?;
    let parsed = match mode.as_str() {
        "--help" | "help" => Mode::Help,
        "connect" => return connect::parse(args).map(Mode::Connect),
        "exitCode" => Mode::Exit(number(&args.next().ok_or("exitCode needs a number")?)?),
        "idle" => Mode::Idle,
        "accessViolation" => Mode::AccessViolation,
        "fastFail" => Mode::FastFail,
        "heapCorruption" => Mode::HeapCorruption,
        "stackOverflow" => Mode::StackOverflow,
        "floodStdout" => Mode::Flood(
            args.next()
                .ok_or("floodStdout needs a byte count")?
                .parse()
                .map_err(|_| "invalid byte count")?,
        ),
        "spawnGrandchild" => Mode::Grandchild,
        "spawnNestedGrandchild" => Mode::NestedGrandchild,
        "breakaway" => Mode::Breakaway,
        "printEnv" => Mode::PrintEnv,
        "printLines" => return Ok(Mode::PrintLines(args.collect())),
        "zeroWrite" => Mode::ZeroWrite,
        "clockWriter" => {
            let (mut kind, mut section) = (None, None);
            while let Some(flag) = args.next() {
                let value = args.next().ok_or("clockWriter option needs a value")?;
                match flag.as_str() {
                    "--kind" if kind.is_none() => kind = Some(value),
                    "--section" if section.is_none() => {
                        section = Some(ClockSectionName::parse(&value).map_err(str::to_string)?)
                    }
                    _ => return Err("unknown or repeated clockWriter option".into()),
                }
            }
            let sequence = match kind.as_deref() {
                Some("static") => false,
                Some("sequence") => true,
                _ => return Err("clockWriter needs --kind static|sequence".into()),
            };
            return Ok(Mode::Clock {
                sequence,
                section: section.ok_or("clockWriter needs --section")?,
            });
        }
        _ => return Err("unknown or unimplemented mode".into()),
    };
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    Ok(parsed)
}
fn main() {
    let mode = match parse(std::env::args().skip(1)) {
        Ok(mode) => mode,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(MISSING_MODE_EXIT);
        }
    };
    if matches!(
        mode,
        Mode::AccessViolation | Mode::FastFail | Mode::HeapCorruption | Mode::StackOverflow
    ) {
        // SAFETY: Test-only fault injection must not stop at a JIT debugger dialog.
        unsafe {
            SetErrorMode(GetErrorMode() | SEM_NOGPFAULTERRORBOX);
        }
    }
    let result = match mode {
        Mode::Help => {
            println!("{HELP}");
            Ok(())
        }
        Mode::Connect(options) => {
            std::process::exit(connect::run(options));
        }
        Mode::Exit(code) => {
            std::process::exit(code as i32);
        }
        Mode::Idle => {
            console();
            eprintln!("idle ready");
            idle()
        }
        Mode::AccessViolation => {
            // SAFETY: Deliberate access violation in this sacrificial process. The
            // address is non-null and aligned, avoiding Rust's dev-profile checks.
            unsafe {
                std::ptr::write_volatile(std::hint::black_box(8usize) as *mut u32, 1);
            }
            Ok(())
        }
        Mode::FastFail => std::process::abort(),
        Mode::HeapCorruption => heap_corruption(),
        Mode::StackOverflow => {
            std::hint::black_box(overflow());
            Ok(())
        }
        Mode::Flood(bytes) => flood(bytes),
        Mode::ZeroWrite => zero_write(),
        Mode::Grandchild => grandchild(false),
        Mode::NestedGrandchild => grandchild(true),
        Mode::Breakaway => breakaway(),
        Mode::PrintEnv => {
            let mut vars: Vec<_> = std::env::vars_os().collect();
            vars.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (name, value) in vars {
                println!("{}={}", name.to_string_lossy(), value.to_string_lossy());
            }
            Ok(())
        }
        Mode::PrintLines(lines) => {
            for line in lines {
                println!("{line}");
            }
            Ok(())
        }
        Mode::Clock { sequence, section } => clock(sequence, section),
    };
    if result.is_err() {
        std::process::exit(1);
    }
}
fn idle() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}
fn console() {
    // SAFETY: No pointers or owned resources; only queries this process's console.
    let present = !unsafe { GetConsoleWindow() }.is_null();
    println!(
        "console-window {}",
        if present { "present" } else { "none" }
    );
}
fn heap_corruption() -> io::Result<()> {
    // SAFETY: This queries the current process's heap, which stays live.
    let heap = unsafe { GetProcessHeap() };
    // SAFETY: The process heap is valid and the requested allocation is nonzero.
    let block = unsafe { HeapAlloc(heap, 0, 64) };
    if block.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Deliberate header corruption in this sacrificial process.
    unsafe {
        block.cast::<u8>().sub(16).write_bytes(0xAA, 16);
    }
    // SAFETY: Deliberately free the corrupted allocation to trigger the fault.
    unsafe {
        HeapFree(heap, 0, block);
    }
    // SAFETY: The second free is part of the measured fault injection.
    unsafe {
        HeapFree(heap, 0, block);
    }
    Err(io::Error::other(
        "heap corruption did not terminate the process",
    ))
}
#[inline(never)]
fn overflow() -> usize {
    let buffer = [0u8; 1024];
    std::hint::black_box(&buffer);
    let recurse: fn() -> usize = std::hint::black_box(overflow);
    std::hint::black_box(recurse()) + std::hint::black_box(buffer[0] as usize)
}
fn zero_write() -> io::Result<()> {
    let mut written = 0;
    // SAFETY: The inherited stdout handle is borrowed. A zero-byte synchronous
    // WriteFile is required here; std can short-circuit an empty write.
    if unsafe {
        windows_sys::Win32::Storage::FileSystem::WriteFile(
            GetStdHandle(STD_OUTPUT_HANDLE),
            b"".as_ptr(),
            0,
            &mut written,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    flood(70000)?;
    println!("zeroWrite done");
    Ok(())
}
fn flood(bytes: u64) -> io::Result<()> {
    let mut out = io::stdout().lock();
    let mut remaining = bytes;
    let mut line = [b'x'; 4096];
    while remaining > 0 {
        let n = remaining.min(line.len() as u64) as usize;
        line[n - 1] = b'\n';
        out.write_all(&line[..n])?;
        line[n - 1] = b'x';
        remaining -= n as u64;
    }
    writeln!(out, "floodStdout done {bytes}")
}
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn command() -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    Ok(command)
}
fn job_error(call: &str) -> io::Error {
    let error = io::Error::last_os_error();
    eprintln!("{call}: Win32 {}", error.raw_os_error().unwrap_or(0));
    error
}
fn nested_job() -> io::Result<OwnedHandle> {
    // SAFETY: Null attributes create an unnamed, non-inheritable job.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(job_error("CreateJobObjectW"));
    }
    // SAFETY: Creation transferred a new handle to this function.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: Zero initialization is valid for this input structure.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: The owned job and correctly sized limit structure are live.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(job_error("SetInformationJobObject"));
    }
    Ok(job)
}
fn grandchild(nested: bool) -> io::Result<()> {
    console();
    let job = if nested { Some(nested_job()?) } else { None };
    let child = ChildGuard(
        command()?
            .arg("idle")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?,
    );
    if let Some(job) = job.as_ref() {
        // SAFETY: Both held handles remain live; the grandchild already belongs to the outer job.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.0.as_raw_handle()) } == 0 {
            return Err(job_error("AssignProcessToJobObject"));
        }
        let mut inside = 0;
        // SAFETY: Both handles and the membership output remain live.
        if unsafe { IsProcessInJob(child.0.as_raw_handle(), job.as_raw_handle(), &mut inside) } == 0
        {
            return Err(job_error("IsProcessInJob"));
        }
        if inside == 0 {
            eprintln!("IsProcessInJob: Win32 0; grandchild is outside the nested job");
            return Err(io::Error::other(
                "The grandchild is outside the nested job.",
            ));
        }
    }
    let time = connect::creation_time(&child.0)?;
    println!("grandchild {} {time}", child.0.id());
    idle()
}
fn breakaway() -> io::Result<()> {
    // SAFETY: Zero initialization is valid for this output structure.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: Null selects our innermost job; the output is correctly sized and live.
    if unsafe {
        QueryInformationJobObject(
            std::ptr::null_mut(),
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            std::mem::size_of_val(&limits) as u32,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    println!(
        "job-limits 0x{:08X}",
        limits.BasicLimitInformation.LimitFlags
    );
    match command()?
        .args(["exitCode", "0"])
        .creation_flags(CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(child) => {
            let mut child = ChildGuard(child);
            println!("breakaway started {}", child.0.id());
            let _ = child.0.kill();
            child.0.wait()?;
        }
        Err(error) => println!("breakaway refused {}", error.raw_os_error().unwrap_or(0)),
    }
    Ok(())
}
fn clock(sequence: bool, name: ClockSectionName) -> io::Result<()> {
    let mut section = ClockSection::create_named(name, "audio")
        .map_err(|_| io::Error::other("clock section creation failed"))?;
    let name = section.name().as_str().to_owned();
    let mut publisher = section.publisher().unwrap();
    if sequence {
        publisher.publish(&utai_ipc::clock_pattern::record(1));
        println!("ready {name}");
        let mut n = 1u32;
        loop {
            n = n.wrapping_add(1);
            publisher.publish(&utai_ipc::clock_pattern::record(n));
        }
    } else {
        let vector = utai_protocol::clock::vector_record();
        for _ in 0..41 {
            publisher.prepare(&vector);
        }
        publisher.publish(&vector);
        println!("ready {name}");
        idle()
    }
}
