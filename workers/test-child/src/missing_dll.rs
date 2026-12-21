// SPDX-License-Identifier: GPL-3.0-or-later
//! A program that Windows cannot start, because it needs a DLL that no machine has. The loader ends the process with
//! 0xC0000135 before any code of the program runs, so no option of test-child could do the same.
//!
//! `raw-dylib` makes the compiler write the import from the declaration below. So there is no import library, and a
//! build does not ask whether the DLL exists.
#[link(name = "utai_test_missing", kind = "raw-dylib")]
unsafe extern "C" {
    fn utai_test_missing();
}

fn main() {
    // SAFETY: The call keeps the import in the program. It never runs.
    unsafe { utai_test_missing() };
}
