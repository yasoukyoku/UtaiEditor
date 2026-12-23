// SPDX-License-Identifier: GPL-3.0-or-later
//! Stands in for a program that is not ours, such as a resampler or a process of a web engine: it has no crash client and no
//! link to the guardian, and it sets its error mode as it likes. So it uses no crate of ours.
use std::{
    env,
    fs::OpenOptions,
    io,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    process::{self, Command, Stdio},
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Security::{
        ACL, ACL_REVISION, DACL_SECURITY_INFORMATION, InitializeAcl, InitializeSecurityDescriptor,
        SECURITY_DESCRIPTOR, SetKernelObjectSecurity, SetSecurityDescriptorDacl,
    },
    System::{
        Diagnostics::Debug::{GetErrorMode, SEM_NOGPFAULTERRORBOX, SetErrorMode},
        Threading::{CREATE_NO_WINDOW, GetCurrentProcess},
    },
};

const HELP: &str = "test-third-party idle | exit <n> | clearMode [0x<mode>] | refuse | hold <file> | tree <depth> [<mode of the last process>]";
const BAD_ARGUMENTS_EXIT: i32 = 2;
/// The only revision of a security descriptor.
const SECURITY_DESCRIPTOR_REVISION: u32 = 1;

fn main() {
    let words: Vec<String> = env::args().skip(1).collect();
    if let Err(error) = run(&words.iter().map(String::as_str).collect::<Vec<_>>()) {
        eprintln!("{error}");
        process::exit(1);
    }
}

fn run(words: &[&str]) -> io::Result<()> {
    match words {
        ["idle"] => idle(),
        ["exit", code] => process::exit(number(code.parse().ok()).cast_signed()),
        ["clearMode"] => clear_mode(error_mode() & !SEM_NOGPFAULTERRORBOX),
        ["clearMode", mode] => {
            let digits = mode.strip_prefix("0x").unwrap_or_default();
            clear_mode(number(u32::from_str_radix(digits, 16).ok()))
        }
        ["refuse"] => refuse(),
        ["hold", path] => hold(path),
        ["tree", depth, last @ ..] => tree(number(depth.parse().ok()), last),
        _ => bad_arguments(),
    }
}

fn number(number: Option<u32>) -> u32 {
    number.unwrap_or_else(|| bad_arguments())
}

fn bad_arguments() -> ! {
    eprintln!("{HELP}");
    process::exit(BAD_ARGUMENTS_EXIT)
}

fn idle() -> ! {
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

fn error_mode() -> u32 {
    // SAFETY: The call has no conditions.
    unsafe { GetErrorMode() }
}

/// Sets this error mode, waits until somebody else has changed it, and then does both once more, because a web engine was
/// seen to take away a flag that it had been given.
fn clear_mode(own: u32) -> ! {
    for _ in 0..2 {
        // SAFETY: The call has no conditions.
        unsafe { SetErrorMode(own) };
        let set = say_error_mode();
        while error_mode() == set {
            thread::sleep(Duration::from_millis(10));
        }
        say_error_mode();
    }
    idle()
}

fn say_error_mode() -> u32 {
    let mode = error_mode();
    println!("error-mode 0x{mode:04X}");
    mode
}

/// Refuses everybody who opens it from now on, the guardian too, with an empty access list. A handle that exists already
/// keeps its rights, and a job still ends the process.
fn refuse() -> io::Result<()> {
    let mut list = ACL::default();
    let mut descriptor = SECURITY_DESCRIPTOR::default();
    let raw = (&raw mut descriptor).cast();
    // SAFETY: Both structures live until the last call, which copies the list into the process object, and the size of the
    // list is its own. The pseudo-handle of this process needs no closing.
    let refused = unsafe {
        InitializeAcl(&mut list, size_of::<ACL>() as u32, ACL_REVISION) != 0
            && InitializeSecurityDescriptor(raw, SECURITY_DESCRIPTOR_REVISION) != 0
            && SetSecurityDescriptorDacl(raw, 1, &list, 0) != 0
            && SetKernelObjectSecurity(GetCurrentProcess(), DACL_SECURITY_INFORMATION, raw) != 0
    };
    if !refused {
        return Err(io::Error::last_os_error());
    }
    println!("refuse {}", process::id());
    idle()
}

/// Opens a file so that nobody else can while this process runs, as a web engine does in its data folder.
fn hold(path: &str) -> io::Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(path);
    match file {
        Ok(_held) => {
            println!("holds {}", process::id());
            idle()
        }
        Err(error) => {
            println!("held-by-another {}", error.raw_os_error().unwrap_or(0));
            Ok(())
        }
    }
}

/// Has as many processes below it as `depth` says, one below the other. The last one does what `last` says. Nothing here
/// ends them: whoever starts a tree needs a job.
fn tree(depth: u32, last: &[&str]) -> io::Result<()> {
    println!("tree {depth} {}", process::id());
    if depth > 0 {
        Command::new(env::current_exe()?)
            .args(["tree", &(depth - 1).to_string()])
            .args(last)
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
    } else if !last.is_empty() {
        return run(last);
    }
    idle()
}
