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
        let handle = create_instance(&name, &descriptor, first, BUFFER_BYTES).unwrap();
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
        handles.push(create_instance(&name, sd, true, BUFFER_BYTES).unwrap());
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
fn assert_not_inheritable(handle: &OwnedHandle, what: &str) {
    let mut flags = 0;
    // SAFETY: The handle is live and flags is writable.
    let result = unsafe { GetHandleInformation(handle.as_raw_handle(), &mut flags) };
    assert_ne!(
        result,
        0,
        "GetHandleInformation {what}: Win32 {:?}",
        io::Error::last_os_error().raw_os_error()
    );
    assert_eq!(flags & HANDLE_FLAG_INHERIT, 0, "{what} handle is inheritable");
}
fn page_protection(address: *const std::ffi::c_void) -> u32 {
    use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};
    // SAFETY: Zero is a valid initial state for this plain output structure.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { mem::zeroed() };
    // SAFETY: The address belongs to a live view and info is writable with the given size.
    let written =
        unsafe { VirtualQuery(address, &mut info, mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    assert_eq!(written, mem::size_of::<MEMORY_BASIC_INFORMATION>());
    info.Protect
}
/// The product constructors, not hand-made objects: PipeListener::new, its later
/// instances, ClockSection::create and ClockSection::open.
#[test]
fn real_constructors_apply_descriptor_protection_and_no_inheritance() {
    use crate::clock_section::ClockSection;
    use windows_sys::Win32::System::Memory::{PAGE_READONLY, PAGE_READWRITE};
    let _watchdog = support::Watchdog::new(
        "real constructor access controls",
        std::time::Duration::from_secs(20),
    );
    let deadline = || Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    let expected = SecurityDescriptor::current_user().unwrap();
    let run = RunId::generate().unwrap();
    let name = PipeName::new(&run, PipeSuffix::Guardian);
    let mut listener = PipeListener::new(name.clone(), "guardian", None).unwrap();
    let first = listener.instance.as_ref().unwrap();
    assert_descriptor(first, &expected, FILE_ALL_ACCESS);
    assert_not_inheritable(first, "first listener instance");
    let client = connect(&name, "test", Some("guardian"), deadline()).unwrap();
    // A client handle reads the same descriptor, and connect opens it non-inheritable.
    assert_descriptor(&client.handle.pipe, &expected, FILE_ALL_ACCESS);
    assert_not_inheritable(&client.handle.pipe, "client stream");
    let server = listener.accept(deadline()).unwrap().unwrap();
    assert_not_inheritable(&server.handle.pipe, "accepted stream");
    let later = listener.instance.as_ref().unwrap();
    assert_descriptor(later, &expected, FILE_ALL_ACCESS);
    assert_not_inheritable(later, "later listener instance");
    // Windows applies only the first instance's descriptor to a name, so the
    // descriptor this listener keeps for its later instances is checked on a fresh name.
    let fresh = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Guardian);
    let probe = create_instance(&fresh, &listener.descriptor, true, BUFFER_BYTES).unwrap();
    assert_descriptor(&probe, &expected, FILE_ALL_ACCESS);
    drop((probe, client, server));

    let section = ClockSection::create(&run, "audio").unwrap();
    let handle = section.section_handle().expect("publisher section handle");
    assert_descriptor(handle, &expected, SECTION_ALL_ACCESS);
    assert_not_inheritable(handle, "section");
    assert_eq!(page_protection(section.view_address()), PAGE_READWRITE);
    let reader = ClockSection::open(section.name().as_str(), "audio", "test").unwrap();
    assert!(reader.section_handle().is_none());
    assert_eq!(page_protection(reader.view_address()), PAGE_READONLY);

    // Another identity is refused by the same real objects.
    let section_name = wide(section.name().as_str());
    let container = app_container();
    std::thread::spawn(move || {
        restricted(|| {
            use windows_sys::Win32::System::Memory::{FILE_MAP_READ, OpenFileMappingW};
            // SAFETY: The name is terminated and a read-only open creates no view.
            let raw = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, section_name.as_ptr()) };
            assert!(raw.is_null(), "restricted identity opened the real section");
            assert_eq!(
                io::Error::last_os_error().raw_os_error(),
                Some(ERROR_ACCESS_DENIED as i32)
            );
            if !container {
                let denied = connect(&name, "test", Some("guardian"), None)
                    .err()
                    .expect("restricted identity opened the real listener");
                assert_eq!(denied.params["os_error"], ERROR_ACCESS_DENIED);
            }
        })
    })
    .join()
    .unwrap();
    if container {
        println!(
            "not checked: AppContainer: pipe::tests::real_constructors_apply_descriptor_protection_and_no_inheritance restricted pipe open; restricted threads cannot find pipe names"
        );
    }
    drop((listener, reader, section));
    println!(
        "real constructors: listener first, client view, later and kept descriptors=4, section descriptor=1, non-inheritable handles=5, reader view read-only=1, restricted identity refused section=1 pipe={}",
        u8::from(!container)
    );
}
fn low_integrity_token() -> OwnedHandle {
    let mut token = ptr::null_mut();
    // SAFETY: A live process handle and writable token output are supplied.
    let result = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &mut token,
        )
    };
    assert_ne!(result, 0, "OpenProcessToken: {:?}", io::Error::last_os_error());
    let token = owned(token).unwrap();
    let mut duplicate = ptr::null_mut();
    // SAFETY: The live token is duplicated into a new impersonation token; omitted attributes are null.
    let result = unsafe {
        DuplicateTokenEx(
            token.as_raw_handle(),
            TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_ADJUST_DEFAULT | TOKEN_DUPLICATE,
            ptr::null(),
            SecurityImpersonation,
            TokenImpersonation,
            &mut duplicate,
        )
    };
    assert_ne!(result, 0, "DuplicateTokenEx: {:?}", io::Error::last_os_error());
    let duplicate = owned(duplicate).unwrap();
    let mut sid = [0u64; 16];
    let mut size = mem::size_of_val(&sid) as u32;
    // SAFETY: The aligned SID buffer is large enough for the well-known label SID.
    let result = unsafe {
        CreateWellKnownSid(
            WinLowLabelSid,
            ptr::null_mut(),
            sid.as_mut_ptr().cast(),
            &mut size,
        )
    };
    assert_ne!(result, 0);
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: sid.as_mut_ptr().cast(),
            // SE_GROUP_INTEGRITY of winnt.h.
            Attributes: 0x20,
        },
    };
    // SAFETY: The label and its SID stay live during the call; the length covers both.
    let result = unsafe {
        let length = mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(sid.as_mut_ptr().cast());
        SetTokenInformation(
            duplicate.as_raw_handle(),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            length,
        )
    };
    assert_ne!(result, 0, "SetTokenInformation: {:?}", io::Error::last_os_error());
    duplicate
}
/// A product listener of `name` that this thread creates while it impersonates a token at low
/// integrity, so that its pipe carries a low mandatory label.
fn low_integrity_listener(name: &PipeName) -> PipeListener {
    let low = low_integrity_token();
    // SAFETY: This thread owns the token until after the guarded reversion.
    let result = unsafe { ImpersonateLoggedOnUser(low.as_raw_handle()) };
    assert_ne!(result, 0, "ImpersonateLoggedOnUser: {:?}", io::Error::last_os_error());
    let _revert = Revert;
    PipeListener::new(name.clone(), "core", None).unwrap()
}
/// A product listener that a thread at low integrity creates stands in for a squatter that
/// runs sandboxed as the same user: its pipe is owned by the user like any other, but it
/// carries a low mandatory label, which a client at medium integrity refuses.
#[test]
fn client_refuses_a_pipe_below_its_integrity() {
    let _watchdog = support::Watchdog::new("pipe label check", std::time::Duration::from_secs(20));
    if app_container() {
        println!(
            "not checked: AppContainer: pipe::tests::client_refuses_a_pipe_below_its_integrity: the process runs at low integrity itself"
        );
        return;
    }
    let deadline = || Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Core);
    let listener = low_integrity_listener(&name);
    let refused = connect(&name, "shell", Some("core"), deadline())
        .err()
        .expect("a pipe below this process's integrity was accepted");
    assert_eq!(refused.code, "IPC_CONNECTION_FAILED");
    assert_eq!(refused.params["component"], "core");
    assert_eq!(refused.params["os_error"], ERROR_ACCESS_DENIED);
    assert_eq!(
        refused.english_detail,
        "pipe integrity is below this process: Win32 5"
    );
    drop(listener);
    println!("pipe label check: low-integrity pipe refused=1");
}
/// The same squatter, refused by the call that gives the handle instead of a stream.
#[test]
fn connect_handle_refuses_a_pipe_below_its_integrity() {
    let _watchdog = support::Watchdog::new(
        "pipe label check of connect_handle",
        std::time::Duration::from_secs(20),
    );
    if app_container() {
        println!(
            "not checked: AppContainer: pipe::tests::connect_handle_refuses_a_pipe_below_its_integrity: the process runs at low integrity itself"
        );
        return;
    }
    let deadline = || Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Core);
    let listener = low_integrity_listener(&name);
    let refused = connect_handle(&name, "shell", Some("core"), deadline())
        .expect_err("connect_handle accepted a pipe below this process's integrity");
    assert_eq!(refused.code, "IPC_CONNECTION_FAILED");
    assert_eq!(refused.params["component"], "core");
    assert_eq!(refused.params["os_error"], ERROR_ACCESS_DENIED);
    assert_eq!(
        refused.english_detail,
        "pipe integrity is below this process: Win32 5"
    );
    drop(listener);
    println!("pipe label check of connect_handle: low-integrity pipe refused=1");
}
/// An accepted pipe gives the handle and the pid of its server, which is this process here; the
/// handle is a working client of the listener and is not inheritable. In one process the server's
/// pid equals the client's: `tests/pipe_process.rs` checks it with a listener in a child process.
#[test]
fn connect_handle_gives_the_server_pid_and_the_handle() {
    let _watchdog = support::Watchdog::new(
        "connect_handle server pid",
        std::time::Duration::from_secs(20),
    );
    let deadline = || Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Core);
    let mut listener = PipeListener::new(name.clone(), "core", None).unwrap();
    let (handle, server) = connect_handle(&name, "shell", Some("core"), deadline()).unwrap();
    assert_eq!(server, std::process::id());
    assert_not_inheritable(&handle, "connect_handle");
    let accepted = listener.accept(deadline()).unwrap().unwrap();
    let (_, mut writer, _) = PipeStream::from_handle(handle, false).unwrap().split();
    writer.write_all(b"x", deadline()).unwrap();
    let (mut reader, _, _) = accepted.split();
    assert_eq!(reader.read(&mut [0], deadline()).unwrap(), 1);
    println!("connect_handle: server pid of an accepted pipe=1, handle carried a byte=1");
}
/// The listener of this test stands in for a squatter: the client is told to expect
/// LocalSystem as owner, so the pipe, owned by the current user, belongs to another
/// identity from its point of view. A real foreign identity cannot be made without
/// privileges: a restricted token of the same user still creates pipes owned by the
/// user's SID.
#[test]
fn client_refuses_and_closes_a_pipe_of_another_owner() {
    let _watchdog = support::Watchdog::new("pipe owner check", std::time::Duration::from_secs(20));
    let deadline = || Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    let name = PipeName::new(&RunId::generate().unwrap(), PipeSuffix::Core);
    let mut listener = PipeListener::new(name.clone(), "core", None).unwrap();
    // Any well-known SID unlike the current user's will do; a run as LocalSystem takes LocalService.
    let mut foreign = UserSid::well_known(WinLocalSystemSid).unwrap();
    if foreign.same(&UserSid::current().unwrap()) {
        foreign = UserSid::well_known(WinLocalServiceSid).unwrap();
    }
    assert!(!foreign.same(&UserSid::current().unwrap()));
    let refused = open_owned_by(&name, "core", &foreign, deadline())
        .expect_err("a pipe of another owner was accepted");
    assert_eq!(refused.code, "IPC_CONNECTION_FAILED");
    assert_eq!(refused.params["component"], "core");
    assert_eq!(refused.params["os_error"], ERROR_ACCESS_DENIED);
    assert_eq!(
        refused.english_detail,
        "pipe owner is not the current user: Win32 5"
    );
    // The refused handle was closed: the server sees a client that has already left.
    let stream = listener.accept(deadline()).unwrap().unwrap();
    let (mut reader, _, _) = stream.split();
    assert_eq!(
        reader
            .read(&mut [0], deadline())
            .expect("the refused client handle is still open"),
        0
    );
    // The normal path: the listener's owner is the current user.
    let client = connect(&name, "shell", Some("core"), deadline()).unwrap();
    assert_eq!(client.peer_process_id(), std::process::id());
    let server = listener.accept(deadline()).unwrap().unwrap();
    let (_, mut writer, _) = client.split();
    writer.write_all(b"x", deadline()).unwrap();
    let (mut reader, _, _) = server.split();
    assert_eq!(reader.read(&mut [0], deadline()).unwrap(), 1);
    println!("pipe owner check: foreign owner refused and closed=1, own pipe connected=1");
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
