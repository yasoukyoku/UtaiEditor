// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use crate::windows_security::{LocalMemory, token_information};
use windows_sys::Win32::{
    Security::{Authorization::*, *},
    System::Memory::SECTION_ALL_ACCESS,
};
mod support {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/mod.rs"));
}
fn app_container() -> bool {
    let mut raw = ptr::null_mut();
    // SAFETY: The process pseudo-handle is live and raw is writable.
    assert_ne!(
        // SAFETY: The pseudo-handle is live and the token output is writable.
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) },
        0
    );
    token_information(&owned(raw).unwrap(), TokenIsAppContainer).unwrap()[0] as u32 != 0
}
pub(crate) fn assert_descriptor(
    handle: &OwnedHandle,
    expected: &SecurityDescriptor,
    full_access: u32,
) {
    let mut owner = ptr::null_mut();
    let mut acl = ptr::null_mut();
    let mut raw = ptr::null_mut();
    // SAFETY: The live handle grants READ_CONTROL; all output pointers refer to writable storage.
    let result = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut acl,
            ptr::null_mut(),
            &mut raw,
        )
    };
    assert_eq!(result, 0, "GetSecurityInfo: Win32 {result}");
    let _storage = LocalMemory(raw);
    let mut expected_owner = ptr::null_mut();
    let mut defaulted = 0;
    // SAFETY: expected owns a valid descriptor, and the output pointers are writable.
    let result =
        unsafe { GetSecurityDescriptorOwner(expected.raw(), &mut expected_owner, &mut defaulted) };
    assert_ne!(result, 0);
    // SAFETY: Both owner pointers belong to live descriptors.
    assert_ne!(
        // SAFETY: Both owner SIDs are backed by live descriptors.
        unsafe { EqualSid(owner, expected_owner) },
        0,
        "owner differs"
    );
    let mut control = 0;
    let mut revision = 0;
    // SAFETY: raw is a live descriptor from GetSecurityInfo; outputs are writable.
    let result = unsafe { GetSecurityDescriptorControl(raw, &mut control, &mut revision) };
    assert_ne!(result, 0);
    assert_ne!(control & SE_DACL_PROTECTED, 0);
    let mut expected_acl = ptr::null_mut();
    let mut present = 0;
    // SAFETY: expected is live and output pointers are writable.
    let result = unsafe {
        GetSecurityDescriptorDacl(
            expected.raw(),
            &mut present,
            &mut expected_acl,
            &mut defaulted,
        )
    };
    assert_ne!(result, 0);
    assert_ne!(present, 0);
    // SAFETY: Both ACL pointers come from descriptors with a present DACL.
    let count = unsafe { (*acl).AceCount };
    // SAFETY: expected_acl is present and live.
    assert_eq!(count, unsafe { (*expected_acl).AceCount });
    assert_eq!(count, if app_container() { 3 } else { 2 });
    for i in 0..count as u32 {
        let mut actual = ptr::null_mut();
        let mut expected = ptr::null_mut();
        // SAFETY: i is below both ACLs' verified ACE count.
        let result = unsafe { GetAce(acl, i, &mut actual) };
        assert_ne!(result, 0);
        // SAFETY: i is below expected_acl's verified ACE count.
        let result = unsafe { GetAce(expected_acl, i, &mut expected) };
        assert_ne!(result, 0);
        // SAFETY: The descriptor builder uses only access-denied and access-allowed ACEs, which share this layout.
        let (actual, expected) = unsafe {
            (
                &*actual.cast::<ACCESS_ALLOWED_ACE>(),
                &*expected.cast::<ACCESS_ALLOWED_ACE>(),
            )
        };
        assert_eq!(actual.Header.AceType, if i == 0 { 1 } else { 0 });
        assert_eq!(actual.Header.AceFlags, 0);
        assert_eq!(actual.Header.AceSize, expected.Header.AceSize);
        assert_eq!(actual.Mask, full_access);
        // SAFETY: SidStart marks the beginning of each variable-length SID within its live ACE.
        let equal = unsafe {
            EqualSid(
                (&actual.SidStart as *const u32).cast_mut().cast(),
                (&expected.SidStart as *const u32).cast_mut().cast(),
            )
        };
        assert_ne!(equal, 0, "ACE identity differs");
    }
}
#[test]
fn first_and_later_instance_creation_apply_exact_descriptor() {
    let _watchdog = support::Watchdog::new("pipe descriptors", std::time::Duration::from_secs(10));
    let descriptor = SecurityDescriptor::current_user().unwrap();
    for first in [false, true] {
        // A fresh name is essential: Windows ignores the descriptor on a later instance of an existing name.
        let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
        let handle = create_instance(&name, &descriptor, first).unwrap();
        assert_descriptor(&handle, &descriptor, FILE_ALL_ACCESS);
    }
    let name = wide(&format!(
        "Local\\utai-{}-clock-{}",
        RunId::generate().unwrap(),
        random_hex::<8>().unwrap()
    ));
    // SAFETY: The fixed-size section receives the identical live descriptor.
    let handle = owned(unsafe {
        windows_sys::Win32::System::Memory::CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            &descriptor.attributes(),
            windows_sys::Win32::System::Memory::PAGE_READWRITE,
            0,
            128,
            name.as_ptr(),
        )
    })
    .unwrap();
    assert_descriptor(&handle, &descriptor, SECTION_ALL_ACCESS);
    println!(
        "exact owner and DACL checks: pipe first=1, later constructor on fresh name=1, section=1"
    );
}
struct Revert;
impl Drop for Revert {
    fn drop(&mut self) {
        // SAFETY: Reverting this thread's impersonation restores its original token.
        let result = unsafe { RevertToSelf() };
        assert_ne!(
            result,
            0,
            "RevertToSelf: Win32 {:?}",
            io::Error::last_os_error().raw_os_error()
        );
    }
}
fn restricted<T>(check: impl FnOnce() -> T) -> T {
    let mut token = ptr::null_mut();
    // SAFETY: A live process handle and writable token output are supplied.
    let result = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &mut token,
        )
    };
    assert_ne!(
        result,
        0,
        "OpenProcessToken: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    let token = owned(token).unwrap();
    let user = token_information(&token, TokenUser).unwrap();
    // SAFETY: TokenUser returns this aligned structure and the backing buffer is live.
    let user = unsafe { &*user.as_ptr().cast::<TOKEN_USER>() };
    let mut everyone = [0u64; 16];
    let mut size = mem::size_of_val(&everyone) as u32;
    // SAFETY: The aligned SID buffer is large enough for the well-known World SID.
    let result = unsafe {
        CreateWellKnownSid(
            WinWorldSid,
            ptr::null_mut(),
            everyone.as_mut_ptr().cast(),
            &mut size,
        )
    };
    assert_ne!(result, 0);
    let disable = SID_AND_ATTRIBUTES {
        Sid: user.User.Sid,
        Attributes: 0,
    };
    let restrict = SID_AND_ATTRIBUTES {
        Sid: everyone.as_mut_ptr().cast(),
        Attributes: 0,
    };
    let mut limited = ptr::null_mut();
    // SAFETY: Both SID lists remain live during token construction; all omitted lists have zero count.
    let result = unsafe {
        CreateRestrictedToken(
            token.as_raw_handle(),
            0,
            1,
            &disable,
            0,
            ptr::null(),
            1,
            &restrict,
            &mut limited,
        )
    };
    assert_ne!(
        result,
        0,
        "CreateRestrictedToken: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    let limited = owned(limited).unwrap();
    // SAFETY: This thread owns the token until after the guarded reversion.
    let result = unsafe { ImpersonateLoggedOnUser(limited.as_raw_handle()) };
    assert_ne!(
        result,
        0,
        "ImpersonateLoggedOnUser: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    let _revert = Revert;
    check()
}
#[test]
fn restricted_identity_pipe_and_section_access_controls() {
    let _watchdog = support::Watchdog::new(
        "restricted identity access",
        std::time::Duration::from_secs(10),
    );
    use windows_sys::Win32::System::Memory::*;
    let descriptor = SecurityDescriptor::current_user().unwrap();
    let control = SecurityDescriptor::test_control().unwrap();
    let mut sections = Vec::new();
    let mut handles = Vec::new();
    for sd in [&descriptor, &control] {
        let name = wide(&format!(
            "Local\\utai-{}-clock-{}",
            RunId::generate().unwrap(),
            random_hex::<8>().unwrap()
        ));
        // SAFETY: Live name and descriptor create a new fixed-size section.
        handles.push(
            owned(unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    &sd.attributes(),
                    PAGE_READWRITE,
                    0,
                    128,
                    name.as_ptr(),
                )
            })
            .unwrap(),
        );
        sections.push(name);
    }
    let missing = wide(&format!(
        "Local\\utai-{}-clock-{}",
        RunId::generate().unwrap(),
        random_hex::<8>().unwrap()
    ));
    let container = app_container();
    std::thread::spawn(move || {
        restricted(|| {
            for (name, expected) in [
                (&sections[0], Some(ERROR_ACCESS_DENIED)),
                (&sections[1], None),
                (&missing, Some(ERROR_FILE_NOT_FOUND)),
            ] {
                // SAFETY: Names are terminated and opening read-only creates no writable view.
                let raw = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
                if let Some(expected) = expected {
                    assert!(raw.is_null());
                    assert_eq!(
                        io::Error::last_os_error().raw_os_error(),
                        Some(expected as i32),
                        "OpenFileMappingW restricted"
                    );
                } else {
                    drop(owned(raw).expect("OpenFileMappingW control must succeed"));
                }
            }
        })
    })
    .join()
    .unwrap();
    if container {
        println!(
            "not checked: AppContainer: pipe::tests::restricted_identity_pipe_and_section_access_controls pipe identity checks; restricted threads cannot find pipe names"
        );
        return;
    }
    let mut names = Vec::new();
    for sd in [&descriptor, &control] {
        let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
        handles.push(create_instance(&name, sd, true).unwrap());
        names.push(name);
    }
    std::thread::spawn(move || {
        restricted(|| {
            let denied = connect(&names[0], "test", Some("guardian"), None)
                .err()
                .unwrap();
            assert_eq!(denied.params["os_error"], ERROR_ACCESS_DENIED);
            let client = connect(&names[1], "test", Some("guardian"), None)
                .expect("CreateFileW restricted control must succeed");
            drop(client);
            let missing = connect(
                &PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian),
                "test",
                Some("guardian"),
                None,
            )
            .err()
            .unwrap();
            assert_eq!(missing.params["os_error"], ERROR_FILE_NOT_FOUND);
        })
    })
    .join()
    .unwrap();
    println!(
        "restricted access controls: denied section=1, section control=1, missing section=1, denied pipe=1, pipe control=1, missing pipe=1"
    );
}
#[test]
fn client_identification_level() {
    let _watchdog = support::Watchdog::new(
        "pipe identification level",
        std::time::Duration::from_secs(10),
    );
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let client = connect(&name, "test", Some("guardian"), None).unwrap();
    let server = listener.accept(None).unwrap().unwrap();
    let (_, mut writer, _) = client.split();
    writer.write_all(b"x", None).unwrap();
    let (mut reader, _, _) = server.split();
    assert_eq!(reader.read(&mut [0], None).unwrap(), 1);
    // SAFETY: Reading the client message established the pipe's impersonation context.
    let result = unsafe { ImpersonateNamedPipeClient(reader.0.pipe.as_raw_handle()) };
    assert_ne!(
        result,
        0,
        "ImpersonateNamedPipeClient: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    let _revert = Revert;
    let mut token = ptr::null_mut();
    // SAFETY: OpenAsSelf checks token access using the process identity, while querying this thread's token.
    let result = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) };
    assert_ne!(
        result,
        0,
        "OpenThreadToken: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    assert_eq!(
        token_information(&owned(token).unwrap(), TokenImpersonationLevel).unwrap()[0] as i32,
        SecurityIdentification
    );
}

#[test]
#[ignore = "requires loopback file sharing; unavailable in the AppContainer sandbox (Win32 65)"]
fn remote_clients_rejected_with_reachable_control() {
    // Loopback may retain the interactive token. This tests PIPE_REJECT_REMOTE_CLIENTS,
    // not the NETWORK deny ACE; the descriptor read-back test covers that ACE.
    let _watchdog = support::Watchdog::new("remote pipe controls", std::time::Duration::from_secs(20));
    let run = RunId::generate().unwrap();
    let listener = PipeListener::new(PipeName::new(&run, PipeSuffix::Guardian), "guardian", None).unwrap();
    let remote = wide(&format!("\\\\localhost\\pipe\\utai-{run}-guardian"));
    // SAFETY: This terminated loopback name targets the real transport listener.
    let raw = unsafe { CreateFileW(remote.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, ptr::null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, ptr::null_mut()) };
    assert_eq!(raw, INVALID_HANDLE_VALUE);
    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(ERROR_ACCESS_DENIED as i32));
    drop(listener);
    let descriptor = SecurityDescriptor::current_user().unwrap();
    // Remove only the NETWORK deny for both controls, preserving owner and the user/container allows.
    let mut text = ptr::null_mut();
    // SAFETY: The descriptor is live and text receives a LocalAlloc allocation.
    let result = unsafe { ConvertSecurityDescriptorToStringSecurityDescriptorW(descriptor.raw(), SDDL_REVISION_1, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, &mut text, ptr::null_mut()) }; assert_ne!(result, 0);
    let _text = LocalMemory(text.cast()); let mut length = 0;
    // SAFETY: The converted descriptor is terminated and live until _text drops.
    unsafe { while *text.add(length) != 0 { length += 1; } }
    // SAFETY: The terminator scan established the valid string range.
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) });
    let text = text.replace("(D;;GA;;;NU)", "");
    let text = wide(&text); let mut raw = ptr::null_mut();
    // SAFETY: The SDDL remains terminated and raw receives a valid descriptor.
    let result = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut raw, ptr::null_mut()) }; assert_ne!(result, 0); let _raw = LocalMemory(raw);
    let attributes = SECURITY_ATTRIBUTES { nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: raw, bInheritHandle: 0 };
    for reject in [true, false] {
        let run = RunId::generate().unwrap(); let name = PipeName::new(&run, PipeSuffix::Guardian);
        // SAFETY: Both control pipes share the same descriptor and differ only in their remote-rejection flag.
        let server = owned(unsafe { CreateNamedPipeW(name.0.as_ptr(), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE | if reject { PIPE_REJECT_REMOTE_CLIENTS } else { 0 }, 1, 65536, 65536, 0, &attributes) }).unwrap();
        let remote = wide(&format!("\\\\localhost\\pipe\\utai-{run}-guardian"));
        // SAFETY: The loopback name is terminated and the client is non-inheritable.
        let raw = unsafe { CreateFileW(remote.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, ptr::null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, ptr::null_mut()) };
        if reject { assert_eq!(raw, INVALID_HANDLE_VALUE); assert_eq!(io::Error::last_os_error().raw_os_error(), Some(ERROR_ACCESS_DENIED as i32)); } else { drop(owned(raw).expect("loopback control without rejection must be reachable")); }
        drop(server);
    }
}
