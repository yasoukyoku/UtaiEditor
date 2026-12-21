// SPDX-License-Identifier: GPL-3.0-or-later
//! The second program of the package. It has a test program of its own, because the error mode set here holds for the
//! whole process and every child inherits it.
mod support;
use std::process::{Command, Stdio};
use utai_crash::ERROR_MODE;
use windows_sys::Win32::System::Diagnostics::Debug::SetErrorMode;

#[test]
fn windows_does_not_start_a_program_whose_dll_is_missing() {
    // Nothing of the program runs that could set the mode. Without it Windows can show a dialog that nobody closes.
    // SAFETY: The call has no conditions.
    unsafe { SetErrorMode(ERROR_MODE) };
    let child = support::Guard::spawn(
        Command::new(env!("CARGO_BIN_EXE_test-missing-dll"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    // STATUS_DLL_NOT_FOUND
    assert_eq!(child.wait().code(), Some(0xC000_0135_u32.cast_signed()));
}
