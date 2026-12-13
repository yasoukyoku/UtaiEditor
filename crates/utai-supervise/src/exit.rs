// SPDX-License-Identifier: GPL-3.0-or-later
use utai_protocol::constants::{
    HANG_TERMINATED_EXIT, SHELL_PIN_REFUSED_EXIT, SHELL_RUNTIME_MISSING_EXIT,
};
pub fn exit_code_text(code: u32) -> String {
    format!("0x{code:08X}")
}
pub fn exit_code_name(code: u32) -> &'static str {
    match code {
        0 => "STATUS_SUCCESS",
        0xC0000005 => "STATUS_ACCESS_VIOLATION",
        0xC0000409 => "STATUS_STACK_BUFFER_OVERRUN",
        0xC0000374 => "STATUS_HEAP_CORRUPTION",
        0xC00000FD => "STATUS_STACK_OVERFLOW",
        0xC0000135 => "STATUS_DLL_NOT_FOUND",
        0xC0000142 => "STATUS_DLL_INIT_FAILED",
        0xC000013A => "STATUS_CONTROL_C_EXIT",
        0x80000003 => "STATUS_BREAKPOINT",
        0xE06D7363 => "MSVC_CPP_EXCEPTION",
        c if u64::from(c) == SHELL_PIN_REFUSED_EXIT => "SHELL_PIN_REFUSED_EXIT",
        c if u64::from(c) == SHELL_RUNTIME_MISSING_EXIT => "SHELL_RUNTIME_MISSING_EXIT",
        c if u64::from(c) == HANG_TERMINATED_EXIT => "HANG_TERMINATED_EXIT",
        _ => "unknown",
    }
}
/// ADR-0013 item 12 leaves other nonzero exits unclassified.
pub fn classify(code: u32, done: bool) -> Option<&'static str> {
    match code {
        0 => Some(if done { "cleanExit" } else { "silentExit" }),
        0xC0000005 | 0xC0000409 | 0xC0000374 | 0xC00000FD | 0xC0000135 | 0xC0000142
        | 0x80000003 | 0xE06D7363 => Some("nativeCrash"),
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
            (0xC0000409, "STATUS_STACK_BUFFER_OVERRUN"),
            (0xC0000374, "STATUS_HEAP_CORRUPTION"),
            (0xC00000FD, "STATUS_STACK_OVERFLOW"),
            (0xC0000135, "STATUS_DLL_NOT_FOUND"),
            (0xC0000142, "STATUS_DLL_INIT_FAILED"),
            (0x80000003, "STATUS_BREAKPOINT"),
            (0xE06D7363, "MSVC_CPP_EXCEPTION"),
        ] {
            assert_eq!(exit_code_name(code), name);
            assert_eq!(classify(code, false), Some("nativeCrash"));
            assert_eq!(classify(code, true), Some("nativeCrash"));
        }
        assert_eq!(classify(0, true), Some("cleanExit"));
        assert_eq!(classify(0, false), Some("silentExit"));
        for code in [
            3,
            7,
            0xC000013A,
            SHELL_PIN_REFUSED_EXIT as u32,
            SHELL_RUNTIME_MISSING_EXIT as u32,
            HANG_TERMINATED_EXIT as u32,
        ] {
            assert_eq!(classify(code, true), None);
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
