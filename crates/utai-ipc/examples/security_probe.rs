// SPDX-License-Identifier: MIT OR Apache-2.0
#![deny(clippy::undocumented_unsafe_blocks)]
#[cfg(windows)]
#[allow(
    dead_code,
    reason = "Descriptor-only helpers are exercised in the library tests"
)]
#[path = "../src/windows_security.rs"]
mod windows_security;
#[cfg(windows)]
fn main() {
    mod support {
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/support/mod.rs"));
    }
    let _watchdog = support::Watchdog::new("security probe", std::time::Duration::from_secs(20));
    use std::{
        io::{self, Read},
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{Command, Stdio},
        ptr,
    };
    use windows_security::{SecurityDescriptor, wide};
    use windows_sys::Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Memory::*, Pipes::*},
    };
    fn own(raw: HANDLE, call: &str) -> OwnedHandle {
        assert!(
            raw != INVALID_HANDLE_VALUE && !raw.is_null(),
            "{call}: Win32 {}",
            io::Error::last_os_error().raw_os_error().unwrap()
        );
        // SAFETY: The caller passes a successful, newly allocated handle.
        unsafe { OwnedHandle::from_raw_handle(raw) }
    }
    if let Some(name) = std::env::var_os("UTAI_SECURITY_PROBE_CHILD") {
        let name = wide(&name.to_string_lossy());
        // SAFETY: name is null-terminated; the remaining pointers are optional nulls.
        let pipe = own(
            unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    ptr::null_mut(),
                )
            },
            "CreateFileW child",
        );
        drop(pipe);
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes).unwrap();
        return;
    }
    let descriptor = SecurityDescriptor::current_user().expect("current-user security descriptor");
    let attributes = descriptor.attributes();
    let unique = utai_ipc::pipe::RunId::generate().unwrap().to_string();
    let name = format!("\\\\.\\pipe\\utai-{unique}-guardian");
    let text = wide(&name);
    // SAFETY: Name and descriptor remain live; all handles are non-inheritable and overlapped.
    let first = own(
        unsafe {
            CreateNamedPipeW(
                text.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                &attributes,
            )
        },
        "CreateNamedPipeW first",
    );
    // SAFETY: The validated null-terminated name identifies the listening instance.
    let local = own(
        unsafe {
            CreateFileW(
                text.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                ptr::null_mut(),
            )
        },
        "CreateFileW same process",
    );
    // SAFETY: This creates the required replacement instance with the same descriptor.
    let second = own(
        unsafe {
            CreateNamedPipeW(
                text.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                65536,
                65536,
                0,
                &attributes,
            )
        },
        "CreateNamedPipeW second",
    );
    let mut child = Command::new(std::env::current_exe().unwrap())
        .env("UTAI_SECURITY_PROBE_CHILD", &name)
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn security probe child");
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success(), "child pipe connect failed");
    let section_name = wide(&format!("Local\\utai-{unique}-clock-0000000000000000"));
    // SAFETY: Page-file mapping with a live descriptor and a nonzero fixed size.
    let section = own(
        unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                &attributes,
                PAGE_READWRITE,
                0,
                128,
                section_name.as_ptr(),
            )
        },
        "CreateFileMappingW",
    );
    // SAFETY: Name is live and the returned read-only handle is uniquely owned.
    let reader = own(
        unsafe { OpenFileMappingW(FILE_MAP_READ, 0, section_name.as_ptr()) },
        "OpenFileMappingW",
    );
    assert!(!section.as_raw_handle().is_null());
    drop((reader, section, second, local, first));
    println!(
        "security probe passed: same-process duplex open=1, child duplex open=1, later instance=1, section create=1, section read open=1"
    );
}
#[cfg(not(windows))]
fn main() {
    println!("Windows security probe requires Windows");
}
