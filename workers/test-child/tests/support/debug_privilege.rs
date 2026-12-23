// SPDX-License-Identifier: GPL-3.0-or-later
//! With the debug privilege Windows opens any process, whatever its access list says, so `test-third-party refuse` refuses
//! nobody who has it. PowerShell with administrator rights hands it on enabled, for example in CI.
use std::{io, ptr};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LUID},
    Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_DEBUG_NAME,
        SE_PRIVILEGE_REMOVED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

/// Takes the debug privilege away from this process, and so from every process that it starts afterwards. The process does
/// not get it back. Without the privilege this changes nothing.
pub fn give_up() {
    let mut token = ptr::null_mut();
    let mut luid = LUID::default();
    // SAFETY: The name is a constant of Windows, every other pointer is to a local variable, and the token is closed once.
    unsafe {
        let opened = OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token);
        assert_ne!(opened, 0, "{}", io::Error::last_os_error());
        let found = LookupPrivilegeValueW(ptr::null(), SE_DEBUG_NAME, &mut luid);
        assert_ne!(found, 0, "{}", io::Error::last_os_error());
        let removed = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_REMOVED,
            }],
        };
        let adjusted =
            AdjustTokenPrivileges(token, 0, &removed, 0, ptr::null_mut(), ptr::null_mut());
        assert_ne!(adjusted, 0, "{}", io::Error::last_os_error());
        CloseHandle(token);
    }
}
