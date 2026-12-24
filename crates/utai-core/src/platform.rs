// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    fs::OpenOptions,
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use utai_ipc::RunId;
use utai_protocol::{constants::*, types::*};
use windows_sys::Win32::{
    Foundation::FILETIME,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FileDispositionInfo, GetFileInformationByHandle,
        SetFileInformationByHandle,
    },
    System::{
        Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
        Threading::{GetCurrentProcess, GetProcessTimes},
    },
};

pub fn hello(instance: &str) -> Result<Hello, ErrorObject> {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: The process pseudo-handle is live and requires no close.
    let process = unsafe { GetCurrentProcess() };
    // SAFETY: All output pointers refer to live FILETIME values.
    if unsafe { GetProcessTimes(process, &mut start, &mut end, &mut kernel, &mut user) } == 0 {
        return Err(os_error("GetProcessTimes"));
    }
    let mut frequency = 0;
    // SAFETY: The output is live and aligned.
    if unsafe { QueryPerformanceFrequency(&mut frequency) } == 0 {
        return Err(os_error("QueryPerformanceFrequency"));
    }
    Ok(Hello {
        protocol: ProtocolVersion {
            major: PROTOCOL_MAJOR as u16,
            minor: PROTOCOL_MINOR as u16,
        },
        role: Role("core".into()),
        instance: instance.into(),
        pid: std::process::id(),
        process_start_time: (u64::from(start.dwHighDateTime) << 32
            | u64::from(start.dwLowDateTime))
        .to_string(),
        build_id: "utai-core".into(),
        capabilities: vec![],
        max_message_bytes: MAX_MESSAGE_BYTES as u32,
        qpc_frequency: frequency,
    })
}
pub fn qpc() -> i64 {
    let mut counter = 0;
    // SAFETY: The output is a live i64; supported Windows systems provide QPC.
    unsafe { QueryPerformanceCounter(&mut counter) };
    counter
}
pub fn uuid() -> String {
    let mut hex = RunId::generate()
        .unwrap_or_else(|_| panic!("system random source failed"))
        .to_string()
        .into_bytes();
    hex[12] = b'4';
    let nibble = char::from(hex[16]).to_digit(16).expect("hexadecimal digit");
    hex[16] = b"89ab"[(nibble as usize) & 3];
    let hex = String::from_utf8(hex).expect("hexadecimal id");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}
/// Removes a file that nobody has open to write. A folder, a link and a file that has a second name are left alone. The
/// handle that was looked at also removes it, and while it is open nobody can put another file under its name.
pub(crate) fn remove_plain_file(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The file is open, and the output is live and has the type that the call writes.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // Some files, such as those of a cloud drive, have a reparse point that leads to no other name.
    if !file.metadata()?.is_file() || info.nNumberOfLinks != 1 {
        return Err(io::Error::other("a folder, a link or a second name"));
    }
    let remove = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // SAFETY: The file is open with the right to delete it, and the input is live and has the size that the call gets.
    let removed = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&raw const remove).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if removed == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn os_error(call: &str) -> ErrorObject {
    let number = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    utai_ipc::connection_failed("core", number, format!("{call}: Win32 {number}"))
}
