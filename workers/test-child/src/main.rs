// SPDX-License-Identifier: GPL-3.0-or-later
//! Sacrificial process used only by tests. The triggers in `crash` end it on purpose.
mod commands;
mod connect;
mod crash;
mod hang;
mod request;
use hang::Hang;
use std::{
    io::{self, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    process::{Child, Command, Stdio},
    time::Duration,
};
use utai_crash::{AfterPanic, ERROR_MODE, PanicEvent, Start, report_panics, start};
use utai_ipc::{ClockSection, ClockSectionName};
use windows_sys::Win32::System::{
    Console::{GetConsoleWindow, GetStdHandle, STD_OUTPUT_HANDLE},
    Diagnostics::Debug::SetErrorMode,
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    },
    Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW},
};
const MISSING_MODE_EXIT: i32 = 2;
const HELP: &str = "test-child <mode> [options]\nContract modes: accessViolation, stackOverflow [--thread], heapCorruption, fastFail [--code <n>], abort, purecall, cppException [--rethrow|--thread], busyLoop, holdLock, longNativeCall <ms> [options of connect], floodStdout <bytes>, spawnGrandchild, clockWriter --kind static|sequence --section <name>.\nTest-only modes: invalidParameter, rustAbort, panic, requestDump [--trigger crashHandler|panicHook] [--pid <n>] [--start <n>] [--count <n>] [--silent] [--exit-after-ms N] [--exit <n>], connect [--ask-job-members] [--ask-inject-after-ms N] [--commands <file>] [--done-after-ms N] [--exit-after-ms N] [--exit-code <n>] [--flood <bytes>], exitCode <n>, failFirst <count> <code> <mode> [options of the mode], idle [--exit-after-ms N], breakaway, printEnv, printLines <text>..., zeroWrite, spawnNestedGrandchild.\nEvery crash, from accessViolation to cppException and from invalidParameter to panic, takes --no-client.\nThe contract mode missingDll is the program test-missing-dll.";

enum Mode {
    Connect(connect::Options),
    Exit(u32),
    /// Ends with `code` in the first `count` starts in the same data folder, and does `then` in each later one.
    FailFirst {
        count: u32,
        code: u32,
        then: Box<Mode>,
    },
    Idle(Option<Duration>),
    Crash(crash::Crash),
    RequestDump(request::Options),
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
        "connect" => return connect::parse(None, args).map(Mode::Connect),
        "busyLoop" => Mode::Connect(connect::Options::hanging(Hang::BusyLoop)),
        "holdLock" => Mode::Connect(connect::Options::hanging(Hang::HoldLock)),
        "longNativeCall" => {
            let time = args.next().ok_or("longNativeCall needs a time")?;
            let time = time.parse().map_err(|_| "invalid time of a call")?;
            return connect::parse(Some(Hang::LongNativeCall(time)), args).map(Mode::Connect);
        }
        "exitCode" => Mode::Exit(number(&args.next().ok_or("exitCode needs a number")?)?),
        "failFirst" => {
            let count = args.next().ok_or("failFirst needs a count")?;
            let count = count.parse().map_err(|_| "invalid count of failFirst")?;
            let code = number(&args.next().ok_or("failFirst needs an exit code")?)?;
            let then = parse(args)?;
            if matches!(then, Mode::FailFirst { .. }) {
                return Err("failFirst cannot repeat".into());
            }
            return Ok(Mode::FailFirst {
                count,
                code,
                then: Box::new(then),
            });
        }
        "idle" => Mode::Idle(match args.next().as_deref() {
            Some("--exit-after-ms") => {
                Some(connect::timer(&args.next().ok_or("missing exit time")?)?)
            }
            Some(_) => return Err("unknown idle option".into()),
            None => None,
        }),
        "requestDump" => return request::parse(args).map(Mode::RequestDump),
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
        // Every other mode is a crash or unknown.
        name => return crash::parse(name, args).map(Mode::Crash),
    };
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    Ok(parsed)
}
/// Counts this start by creating `starts.<k>` in the folder for temporary files of the data folder, which only one start
/// can create. The result is `k`, from 1 on.
fn count_start() -> io::Result<u32> {
    let data = std::env::var_os("UTAI_DATA_ROOT")
        .ok_or_else(|| io::Error::other("failFirst needs UTAI_DATA_ROOT"))?;
    let folder = std::path::Path::new(&data).join("temp");
    for start in 1..=1000 {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(folder.join(format!("starts.{start}")));
        match file {
            Ok(_) => return Ok(start),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("failFirst counts 1000 starts at most"))
}
fn main() {
    let mut mode = match parse(std::env::args().skip(1)) {
        Ok(mode) => mode,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(MISSING_MODE_EXIT);
        }
    };
    if let Mode::FailFirst { count, code, then } = mode {
        let start = count_start().unwrap_or_else(|error| {
            eprintln!("{error}");
            std::process::exit(MISSING_MODE_EXIT);
        });
        println!("start {start}");
        if start <= count {
            std::process::exit(code as i32);
        }
        mode = *then;
    }
    // Only the command line can say that a test wants no client, so reading it comes first.
    if matches!(mode, Mode::Crash(crash::Crash { client: false, .. })) {
        // SAFETY: The call has no conditions.
        unsafe { SetErrorMode(ERROR_MODE) };
    } else {
        let report = start(Start::from_environment());
        // Otherwise a test could not tell why a dump is missing.
        if !report.complete() {
            log("crash.capture", &report.fields());
        }
        report_panics(log_panic, AfterPanic::PreviousHook);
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
        Mode::FailFirst { .. } => unreachable!("taken before the start of the crash client"),
        Mode::Idle(exit) => {
            console();
            eprintln!("idle ready");
            match exit {
                Some(after) => std::thread::sleep(after),
                None => idle(),
            }
            Ok(())
        }
        Mode::Crash(crash) => said(crash::run(crash.trigger)),
        Mode::RequestDump(options) => request::run(&options).or_else(said),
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
/// Writes an error that a test should see.
fn said(error: io::Error) -> io::Result<()> {
    eprintln!("{error}");
    Err(error)
}
/// Writes an event of the crash client. The panic hook must not panic, so a line that cannot be written is lost.
fn log(event: &str, fields: &serde_json::Value) {
    let _ = writeln!(io::stderr(), "{event} {fields}");
}
fn log_panic(event: PanicEvent<'_>) {
    let name = match event {
        PanicEvent::Panicked { .. } => "test.panic",
        PanicEvent::DumpEnded { .. } => "crash.panicDump",
    };
    log(name, &event.fields());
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
pub(crate) fn flood(bytes: u64) -> io::Result<()> {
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
