// SPDX-License-Identifier: GPL-3.0-or-later
//! The triggers: every kind of crash that crash capture tells apart (docs/dev/crash-capture.md).
//!
//! None needs a C++ compiler. A C++ exception is an exception of Windows with a code of its own, the standard library
//! itself throws one that has a type, and the C runtime exports the functions that compiled C++ calls for the rest.
use std::{
    arch::asm,
    ffi::c_void,
    fmt, io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    panic, process, ptr,
};
use utai_crash::ERROR_MODE;
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        Diagnostics::Debug::GetErrorMode,
        Memory::{GetProcessHeap, HeapAlloc, HeapFree},
        Threading::{GetCurrentThreadId, INFINITE, WaitForSingleObject},
    },
};

/// FAST_FAIL_STACK_COOKIE_CHECK_FAILURE: native code found that its stack is damaged.
const STACK_CHECK_FAILED: u32 = 2;
/// The exception code of every C++ exception.
const CPP_EXCEPTION: u32 = 0xE06D_7363;

unsafe extern "C" {
    fn abort() -> !;
    fn _purecall() -> i32;
    fn _invalid_parameter_noinfo_noreturn() -> !;
}

// Windows looks for a handler in the Rust frames above these two, so they are declared as functions that unwind.
unsafe extern "system-unwind" {
    fn RaiseException(code: u32, flags: u32, count: u32, arguments: *const usize);
    fn _CxxThrowException(object: *mut c_void, information: *mut c_void) -> !;
}

unsafe extern "system" {
    /// Declared here, because windows-sys gives the thread a function that must not unwind.
    fn CreateThread(
        security: *const c_void,
        stack: usize,
        start: unsafe extern "system-unwind" fn(*mut c_void) -> u32,
        argument: *const c_void,
        flags: u32,
        id: *mut u32,
    ) -> HANDLE;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    AccessViolation,
    /// Endless recursion on the main thread, or on one that did not come from the standard library. Native libraries start
    /// such threads, and only the crash client keeps stack back on them for the handler of the crash.
    StackOverflow {
        native_thread: bool,
    },
    HeapCorruption,
    /// Ends the process in the kernel, as a failed check of native code does.
    FastFail {
        code: u32,
    },
    /// `abort` of the C runtime.
    Abort,
    Purecall,
    InvalidParameter,
    /// A C++ exception that nothing catches.
    CppException(Cpp),
    /// `std::process::abort`.
    RustAbort,
    Panic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cpp {
    /// Only the code. The C runtime does not take it for an exception of C++.
    Raised,
    /// `throw;` without an exception to throw again.
    Rethrown,
    /// One with a type, on a thread that did not come from the standard library. On the others a Rust frame would stop
    /// it.
    Thrown,
}

/// The words of the command line that name the trigger.
impl fmt::Display for Trigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AccessViolation => "accessViolation",
            Self::StackOverflow {
                native_thread: false,
            } => "stackOverflow",
            Self::StackOverflow {
                native_thread: true,
            } => "stackOverflow --thread",
            Self::HeapCorruption => "heapCorruption",
            Self::FastFail { code } => return write!(f, "fastFail --code {code}"),
            Self::Abort => "abort",
            Self::Purecall => "purecall",
            Self::InvalidParameter => "invalidParameter",
            Self::CppException(Cpp::Raised) => "cppException",
            Self::CppException(Cpp::Rethrown) => "cppException --rethrow",
            Self::CppException(Cpp::Thrown) => "cppException --thread",
            Self::RustAbort => "rustAbort",
            Self::Panic => "panic",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crash {
    pub trigger: Trigger,
    /// Whether the crash client runs.
    pub client: bool,
}

pub fn parse(name: &str, args: impl Iterator<Item = String>) -> Result<Crash, String> {
    let mut trigger = match name {
        "accessViolation" => Trigger::AccessViolation,
        "stackOverflow" => Trigger::StackOverflow {
            native_thread: false,
        },
        "heapCorruption" => Trigger::HeapCorruption,
        "fastFail" => Trigger::FastFail {
            code: STACK_CHECK_FAILED,
        },
        "abort" => Trigger::Abort,
        "purecall" => Trigger::Purecall,
        "invalidParameter" => Trigger::InvalidParameter,
        "cppException" => Trigger::CppException(Cpp::Raised),
        "rustAbort" => Trigger::RustAbort,
        "panic" => Trigger::Panic,
        _ => return Err("unknown or unimplemented mode".into()),
    };
    let mut client = true;
    let mut args = args;
    while let Some(option) = args.next() {
        match (&mut trigger, option.as_str()) {
            (_, "--no-client") => client = false,
            (Trigger::StackOverflow { native_thread }, "--thread") => *native_thread = true,
            (Trigger::CppException(cpp @ Cpp::Raised), "--rethrow") => *cpp = Cpp::Rethrown,
            (Trigger::CppException(cpp @ Cpp::Raised), "--thread") => *cpp = Cpp::Thrown,
            (Trigger::FastFail { code }, "--code") => {
                *code = crate::number(&args.next().ok_or("--code needs a number")?)?;
            }
            _ => return Err(format!("{name} has no option {option}")),
        }
    }
    Ok(Crash { trigger, client })
}

/// Ends the process. Returns only when that failed.
pub fn run(trigger: Trigger) -> io::Error {
    // A crash with another mode would leave a report of Windows on the machine of a developer.
    // SAFETY: The call has no conditions.
    let mode = unsafe { GetErrorMode() };
    if mode != ERROR_MODE {
        return io::Error::other(format!("the error mode is 0x{mode:X}: no crash"));
    }
    if matches!(
        trigger,
        Trigger::StackOverflow {
            native_thread: true
        } | Trigger::CppException(Cpp::Thrown)
    ) {
        if let Err(error) = fire_on_a_native_thread(&trigger) {
            return error;
        }
    } else {
        announce(&trigger);
        fire(trigger);
    }
    io::Error::other(format!("the process survived {trigger}"))
}

/// Tells the test which thread is about to do what.
pub fn announce(trigger: &impl fmt::Display) {
    println!("trigger {} {trigger}", thread_id());
}

pub fn thread_id() -> u32 {
    // SAFETY: The call has no conditions.
    unsafe { GetCurrentThreadId() }
}

fn fire(trigger: Trigger) {
    match trigger {
        // SAFETY: The write is the crash that the test wants. The address is aligned and not null, so that no check of
        // a debug build comes before Windows.
        Trigger::AccessViolation => unsafe {
            ptr::write_volatile(std::hint::black_box(8_usize) as *mut u32, 1);
        },
        Trigger::StackOverflow { .. } => {
            std::hint::black_box(overflow());
        }
        Trigger::HeapCorruption => corrupt_the_heap(),
        // SAFETY: The end of the process is what the test wants. The interrupt ends it without running a handler.
        Trigger::FastFail { code } => unsafe {
            asm!("int 0x29", in("ecx") code, options(noreturn, nostack))
        },
        // SAFETY: The end of the process is what the test wants, here and in the next four.
        Trigger::Abort => unsafe { abort() },
        Trigger::Purecall => {
            // SAFETY: See above.
            unsafe { _purecall() };
        }
        // SAFETY: See above.
        Trigger::InvalidParameter => unsafe { _invalid_parameter_noinfo_noreturn() },
        // SAFETY: See above. Without arguments it is no exception that a `catch` could take.
        Trigger::CppException(Cpp::Raised) => unsafe {
            RaiseException(CPP_EXCEPTION, 0, 0, ptr::null());
        },
        // SAFETY: See above. The compiler makes this call of `throw;`.
        Trigger::CppException(Cpp::Rethrown) => unsafe {
            _CxxThrowException(ptr::null_mut(), ptr::null_mut())
        },
        // On Windows the standard library unwinds with a C++ exception of a type of its own, made like those of compiled
        // C++. `panic!` would call the hook first.
        Trigger::CppException(Cpp::Thrown) => panic::resume_unwind(Box::new(())),
        Trigger::RustAbort => process::abort(),
        Trigger::Panic => panic!("test-child panics because a test wants it"),
    }
}

#[inline(never)]
fn overflow() -> usize {
    let buffer = [0u8; 1024];
    std::hint::black_box(&buffer);
    let recurse: fn() -> usize = std::hint::black_box(overflow);
    std::hint::black_box(recurse()) + std::hint::black_box(buffer[0] as usize)
}

fn fire_on_a_native_thread(trigger: &Trigger) -> io::Result<()> {
    // SAFETY: The start function has the signature of a thread. Its argument lives until the thread ended, because the
    // wait below has no limit. The rest are the defaults.
    let raw = unsafe {
        CreateThread(
            ptr::null(),
            0,
            native_thread,
            ptr::from_ref(trigger).cast(),
            0,
            ptr::null_mut(),
        )
    };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The new handle belongs to nobody else.
    let thread = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: The handle is open.
    unsafe { WaitForSingleObject(thread.as_raw_handle(), INFINITE) };
    Ok(())
}

unsafe extern "system-unwind" fn native_thread(trigger: *mut c_void) -> u32 {
    // SAFETY: `fire_on_a_native_thread` gives this argument.
    let trigger = unsafe { *trigger.cast::<Trigger>() };
    announce(&trigger);
    fire(trigger);
    0
}

fn corrupt_the_heap() {
    // SAFETY: The heap is that of the process. Writing before the block and freeing it are the crash that the test
    // wants.
    unsafe {
        let heap = GetProcessHeap();
        let block = HeapAlloc(heap, 0, 64);
        assert!(!block.is_null());
        block.cast::<u8>().sub(16).write_bytes(0xAA, 16);
        HeapFree(heap, 0, block);
        HeapFree(heap, 0, block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use utai_protocol::types::TestChildMode;

    fn parsed(words: &str) -> Result<Crash, String> {
        let mut words = words.split(' ').map(String::from);
        let name = words.next().unwrap();
        parse(&name, words)
    }

    #[test]
    fn a_trigger_has_the_name_that_the_command_line_gives_it() {
        for name in [
            "accessViolation",
            "stackOverflow",
            "stackOverflow --thread",
            "heapCorruption",
            "fastFail --code 7",
            "abort",
            "purecall",
            "invalidParameter",
            "cppException",
            "cppException --rethrow",
            "cppException --thread",
            "rustAbort",
            "panic",
        ] {
            let crash = parsed(name).unwrap();
            assert_eq!(crash.trigger.to_string(), name);
            assert!(crash.client);
            let bare = parsed(&format!("{name} --no-client")).unwrap();
            assert_eq!((bare.trigger, bare.client), (crash.trigger, false));
        }
        let without_a_code = parsed("fastFail").unwrap().trigger;
        assert_eq!(without_a_code, Trigger::FastFail { code: 2 });
    }

    #[test]
    fn options_of_another_trigger_are_refused() {
        for words in [
            "accessViolation --thread",
            "stackOverflow --rethrow",
            "cppException --code 7",
            "cppException --rethrow --thread",
            "fastFail --code",
            "fastFail --code x",
            "abort --client",
            "missingDll",
        ] {
            assert!(parsed(words).is_err(), "{words}");
        }
    }

    #[test]
    fn the_contract_has_these_names() {
        for name in [
            "accessViolation",
            "fastFail",
            "abort",
            "heapCorruption",
            "stackOverflow",
            "purecall",
            "cppException",
        ] {
            serde_json::from_value::<TestChildMode>(name.into()).unwrap();
            parsed(name).unwrap();
        }
    }
}
