// SPDX-License-Identifier: GPL-3.0-or-later
use utai_protocol::{
    constants::{HANG_TERMINATED_EXIT, SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT},
    types::EndClass,
};
/// The end of a fast-fail, which runs no code in the process any more.
pub const FAST_FAIL: u32 = 0xC0000409;
const CONTROL_C: u32 = 0xC000013A;
/// The exception that Chromium, and so a web engine, raises when it gets no memory (`kOomExceptionCode`).
const CHROMIUM_NO_MEMORY: u32 = 0xE0000008;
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
        0x80000003 => "STATUS_BREAKPOINT",
        0xE06D7363 => "MSVC_CPP_EXCEPTION",
        CHROMIUM_NO_MEMORY => "CHROMIUM_OUT_OF_MEMORY",
        c if u64::from(c) == SHELL_PIN_REFUSED_EXIT => "SHELL_PIN_REFUSED_EXIT",
        c if u64::from(c) == SHELL_RUNTIME_MISSING_EXIT => "SHELL_RUNTIME_MISSING_EXIT",
        c if u64::from(c) == HANG_TERMINATED_EXIT => "HANG_TERMINATED_EXIT",
        _ => "unknown",
    }
}
/// Whether Windows ended the process because of an error in it. The code is then that of the exception that nothing
/// handled, or of the check that failed: an error or a warning of Windows itself, or the exception of C++, of its loader
/// for late DLLs, of .NET or of Chromium without memory. A program can raise any other number too, but it can also end
/// with it.
pub fn is_crash(code: u32) -> bool {
    match code {
        CONTROL_C => false,
        0xC0000000..=0xC000FFFF
        | 0x80000002..=0x80000004
        | 0xC06D0000..=0xC06DFFFF
        | 0xE06D7363
        | 0xE0434352
        | CHROMIUM_NO_MEMORY => true,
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
/// The class of an end, as far as its code tells. The classes of ADR-0013 item 12 have no place for another code than 0
/// that is no crash, such as that of a program that gave up or that somebody ended.
pub fn classify(code: u32, done: bool) -> Option<EndClass> {
    match code {
        0 if done => Some(EndClass::CleanExit),
        0 => Some(EndClass::SilentExit),
        code if is_crash(code) => Some(EndClass::NativeCrash),
        _ => None,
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
            assert_eq!(classify(code, false), Some(EndClass::NativeCrash));
            assert_eq!(classify(code, true), Some(EndClass::NativeCrash));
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
            assert_eq!(classify(code, false), Some(EndClass::NativeCrash));
            assert!(never_started(code), "{name}");
        }
        assert_eq!(classify(0, true), Some(EndClass::CleanExit));
        assert_eq!(classify(0, false), Some(EndClass::SilentExit));
        for code in [
            1,
            3,
            7,
            // The end of a Rust program that panicked.
            101,
            0xC000013A,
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
            assert_eq!(classify(code, true), None);
            assert!(!is_crash(code) && !never_started(code));
        }
        assert_eq!(exit_code_name(7), "unknown");
        assert_eq!(exit_code_name(0), "STATUS_SUCCESS");
        assert_eq!(exit_code_name(0xC000013A), "STATUS_CONTROL_C_EXIT");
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
