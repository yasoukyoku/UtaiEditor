// SPDX-License-Identifier: GPL-3.0-or-later
use std::io;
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
        role: Role("audio".into()),
        instance: instance.into(),
        pid: std::process::id(),
        process_start_time: (u64::from(start.dwHighDateTime) << 32
            | u64::from(start.dwLowDateTime))
        .to_string(),
        build_id: "utai-audio-engine".into(),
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
fn os_error(call: &str) -> ErrorObject {
    let number = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    utai_ipc::connection_failed("audio", number, format!("{call}: Win32 {number}"))
}

pub fn epoch() -> Result<u32, ErrorObject> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    loop {
        let mut bytes = [0_u8; 4];
        // SAFETY: The system RNG writes to a live array of exactly four bytes.
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                4,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status < 0 {
            return Err(utai_ipc::connection_failed(
                "audio",
                status as u32,
                "system random source failed",
            ));
        }
        let epoch = u32::from_le_bytes(bytes);
        if epoch != 0 {
            return Ok(epoch);
        }
    }
}
