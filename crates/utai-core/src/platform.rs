// SPDX-License-Identifier: GPL-3.0-or-later
use std::io;
use utai_ipc::RunId;
use utai_protocol::{constants::*, types::*};
use windows_sys::Win32::{
    Foundation::FILETIME,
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
fn os_error(call: &str) -> ErrorObject {
    let number = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    utai_ipc::connection_failed("core", number, format!("{call}: Win32 {number}"))
}
