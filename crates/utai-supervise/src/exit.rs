// SPDX-License-Identifier: GPL-3.0-or-later
use utai_protocol::{
    constants::{HANG_TERMINATED_EXIT, SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT},
    types::EndClass,
};
/// The end of a fast-fail, which runs no code in the process any more.
pub const FAST_FAIL: u32 = 0xC0000409;
/// The end of a Rust program whose panic nothing caught.
pub const RUST_PANIC_EXIT: u32 = 101;
const CONTROL_C: u32 = 0xC000013A;
/// The end of a process whose debugger ended (`STATUS_DEBUGGER_INACTIVE`).
const DEBUGGER_INACTIVE: u32 = 0xC0000354;
/// The end of a process that was ended while it was being started (`STATUS_PROCESS_IS_TERMINATING`), for example because
/// the process that started it was ended meanwhile.
const PROCESS_IS_TERMINATING: u32 = 0xC000010A;
/// The exception that Chromium, and so a web engine, raises when it gets no memory (`kOomExceptionCode`).
const CHROMIUM_NO_MEMORY: u32 = 0xE0000008;
/// The end of a process whose crash Crashpad, the crash reporter of Chromium and so of a web engine, could not write: the
/// handler did not answer and the process ended itself (`kTerminationCodeCrashNoDump`), the handler could not take its
/// snapshot (`kTerminationCodeSnapshotFailed`), or the process asked for a dump and a crash with no handler connected
/// (`kTerminationCodeNotConnectedToHandler`, which `CrashpadClient::DumpAndCrash` ends with).
const CRASHPAD_NO_DUMP: u32 = 0xFFFF7001;
const CRASHPAD_SNAPSHOT_FAILED: u32 = 0xFFFF7002;
const CRASHPAD_NOT_CONNECTED: u32 = 0xFFFF7003;
pub fn exit_code_text(code: u32) -> String {
    format!("0x{code:08X}")
}
pub fn exit_code_name(code: u32) -> &'static str {
    match code {
        0 => "STATUS_SUCCESS",
        0xC0000005 => "STATUS_ACCESS_VIOLATION",
        0xC0000006 => "STATUS_IN_PAGE_ERROR",
        0xC000001D => "STATUS_ILLEGAL_INSTRUCTION",
        0xC000007B => "STATUS_INVALID_IMAGE_FORMAT",
        0xC0000094 => "STATUS_INTEGER_DIVIDE_BY_ZERO",
        0xC000012F => "STATUS_INVALID_IMAGE_NOT_MZ",
        FAST_FAIL => "STATUS_STACK_BUFFER_OVERRUN",
        0xC0000374 => "STATUS_HEAP_CORRUPTION",
        0xC00000FD => "STATUS_STACK_OVERFLOW",
        0xC0000135 => "STATUS_DLL_NOT_FOUND",
        0xC0000138 => "STATUS_ORDINAL_NOT_FOUND",
        0xC0000139 => "STATUS_ENTRYPOINT_NOT_FOUND",
        0xC0000142 => "STATUS_DLL_INIT_FAILED",
        CONTROL_C => "STATUS_CONTROL_C_EXIT",
        DEBUGGER_INACTIVE => "STATUS_DEBUGGER_INACTIVE",
        PROCESS_IS_TERMINATING => "STATUS_PROCESS_IS_TERMINATING",
        0x80000003 => "STATUS_BREAKPOINT",
        0xE06D7363 => "MSVC_CPP_EXCEPTION",
        CHROMIUM_NO_MEMORY => "CHROMIUM_OUT_OF_MEMORY",
        CRASHPAD_NO_DUMP => "CRASHPAD_CRASH_NO_DUMP",
        CRASHPAD_SNAPSHOT_FAILED => "CRASHPAD_SNAPSHOT_FAILED",
        CRASHPAD_NOT_CONNECTED => "CRASHPAD_NOT_CONNECTED_TO_HANDLER",
        RUST_PANIC_EXIT => "RUST_PANIC_EXIT",
        c if u64::from(c) == SHELL_PIN_REFUSED_EXIT => "SHELL_PIN_REFUSED_EXIT",
        c if u64::from(c) == SHELL_RUNTIME_MISSING_EXIT => "SHELL_RUNTIME_MISSING_EXIT",
        c if u64::from(c) == HANG_TERMINATED_EXIT => "HANG_TERMINATED_EXIT",
        _ => "unknown",
    }
}
/// Whether the process ended because of an error in it. The code is then that of the exception that nothing handled, or
/// of the check that failed: an error or a warning of Windows itself, or the exception of C++, of its loader for late
/// DLLs, of .NET or of Chromium without memory; that of Crashpad after a crash that it could not write; or that of a Rust
/// panic that ended the program. A program can raise any other number too, but it can also end with it. Ctrl+C, a
/// debugger that ended and an end during the start are errors of Windows that say who ended the process, not that it
/// failed (ADR-0028 item 1).
pub fn is_crash(code: u32) -> bool {
    match code {
        CONTROL_C | DEBUGGER_INACTIVE | PROCESS_IS_TERMINATING => false,
        0xC0000000..=0xC000FFFF
        | 0x80000002..=0x80000004
        | 0xC06D0000..=0xC06DFFFF
        | 0xE06D7363
        | 0xE0434352
        | CHROMIUM_NO_MEMORY
        | CRASHPAD_NO_DUMP
        | CRASHPAD_SNAPSHOT_FAILED
        | CRASHPAD_NOT_CONNECTED
        | RUST_PANIC_EXIT => true,
        _ => false,
    }
}
/// Whether the loader ended the program before any code of its own ran: a DLL was missing, was none for this program,
/// lacked a function or refused to load. Each code was measured with a DLL of this kind.
pub fn never_started(code: u32) -> bool {
    matches!(
        code,
        0xC000007B | 0xC000012F | 0xC0000135 | 0xC0000138 | 0xC0000139 | 0xC0000142
    )
}
/// The class of an end with a code, as far as the code tells (ADR-0028 item 1). `done`: the process said that it was done.
/// Every code that is neither 0 nor a crash is an error exit, such as that of a program that gave up or that somebody
/// ended. An end without a code has no class.
pub fn classify(code: u32, done: bool) -> EndClass {
    match code {
        0 if done => EndClass::CleanExit,
        0 => EndClass::SilentExit,
        code if is_crash(code) => EndClass::NativeCrash,
        _ => EndClass::ErrorExit,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exit_names_and_classes_use_only_known_facts() {
        assert_eq!(exit_code_text(0xc0000005), "0xC0000005");
        assert_eq!(exit_code_text(7), "0x00000007");
        for (code, name) in [
            (0xC0000005, "STATUS_ACCESS_VIOLATION"),
            (0xC0000006, "STATUS_IN_PAGE_ERROR"),
            (0xC000001D, "STATUS_ILLEGAL_INSTRUCTION"),
            (0xC0000094, "STATUS_INTEGER_DIVIDE_BY_ZERO"),
            (0xC0000409, "STATUS_STACK_BUFFER_OVERRUN"),
            (0xC0000374, "STATUS_HEAP_CORRUPTION"),
            (0xC00000FD, "STATUS_STACK_OVERFLOW"),
            (0x80000003, "STATUS_BREAKPOINT"),
            (0xE06D7363, "MSVC_CPP_EXCEPTION"),
            (0xE0000008, "CHROMIUM_OUT_OF_MEMORY"),
            // Crashpad could not write the crash: its handler did not answer, its snapshot failed, or there was no handler.
            (0xFFFF7001, "CRASHPAD_CRASH_NO_DUMP"),
            (0xFFFF7002, "CRASHPAD_SNAPSHOT_FAILED"),
            (0xFFFF7003, "CRASHPAD_NOT_CONNECTED_TO_HANDLER"),
            // A panic that ended the program.
            (101, "RUST_PANIC_EXIT"),
            // Without a name here they are crashes all the same: a forbidden instruction, a wrong alignment, a single step,
            // a DLL or a function that C++ loads late and does not find, and .NET.
            (0xC0000096, "unknown"),
            (0x80000002, "unknown"),
            (0x80000004, "unknown"),
            (0xC06D007E, "unknown"),
            (0xC06D007F, "unknown"),
            (0xE0434352, "unknown"),
        ] {
            assert_eq!(exit_code_name(code), name);
            assert_eq!(classify(code, false), EndClass::NativeCrash);
            assert_eq!(classify(code, true), EndClass::NativeCrash);
            assert!(!never_started(code), "{name}");
        }
        for (code, name) in [
            (0xC000007B, "STATUS_INVALID_IMAGE_FORMAT"),
            (0xC000012F, "STATUS_INVALID_IMAGE_NOT_MZ"),
            (0xC0000135, "STATUS_DLL_NOT_FOUND"),
            (0xC0000138, "STATUS_ORDINAL_NOT_FOUND"),
            (0xC0000139, "STATUS_ENTRYPOINT_NOT_FOUND"),
            (0xC0000142, "STATUS_DLL_INIT_FAILED"),
        ] {
            assert_eq!(exit_code_name(code), name);
            assert_eq!(classify(code, false), EndClass::NativeCrash);
            assert!(never_started(code), "{name}");
        }
        assert_eq!(classify(0, true), EndClass::CleanExit);
        assert_eq!(classify(0, false), EndClass::SilentExit);
        for code in [
            // A program that gave up, and End task in the Task Manager.
            1,
            3,
            7,
            100,
            102,
            // Ctrl+C, a debugger that ended, and an end during the start.
            0xC000013A,
            0xC0000354,
            0xC000010A,
            // Not of Windows itself: a number that a program chose, -1 among them.
            0xC0010000,
            0x80000001,
            0xE0000001,
            0xE0000007,
            0xE0000009,
            0xFFFFFFFF,
            SHELL_PIN_REFUSED_EXIT as u32,
            SHELL_RUNTIME_MISSING_EXIT as u32,
            HANG_TERMINATED_EXIT as u32,
        ] {
            assert_eq!(classify(code, true), EndClass::ErrorExit, "{code:X}");
            assert_eq!(classify(code, false), EndClass::ErrorExit, "{code:X}");
            assert!(!is_crash(code) && !never_started(code), "{code:X}");
        }
        assert_eq!(exit_code_name(7), "unknown");
        assert_eq!(exit_code_name(0), "STATUS_SUCCESS");
        assert_eq!(exit_code_name(0xC000013A), "STATUS_CONTROL_C_EXIT");
        assert_eq!(exit_code_name(0xC0000354), "STATUS_DEBUGGER_INACTIVE");
        assert_eq!(exit_code_name(0xC000010A), "STATUS_PROCESS_IS_TERMINATING");
        assert_eq!(
            exit_code_name(SHELL_PIN_REFUSED_EXIT as u32),
            "SHELL_PIN_REFUSED_EXIT"
        );
        assert_eq!(
            exit_code_name(SHELL_RUNTIME_MISSING_EXIT as u32),
            "SHELL_RUNTIME_MISSING_EXIT"
        );
        assert_eq!(
            exit_code_name(HANG_TERMINATED_EXIT as u32),
            "HANG_TERMINATED_EXIT"
        );
    }
}
