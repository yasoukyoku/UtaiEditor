// SPDX-License-Identifier: GPL-3.0-or-later
//! Holds a file so that whoever opens it next waits, as for a slow disk. If the file is a library that a program needs, that
//! program waits in the loader of Windows.
use std::{
    fs::OpenOptions,
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_IO_PENDING, WAIT_OBJECT_0},
    Storage::FileSystem::FILE_FLAG_OVERLAPPED,
    System::{
        IO::{DeviceIoControl, OVERLAPPED},
        Threading::{CreateEventW, INFINITE, WaitForSingleObject},
    },
};

/// FSCTL_REQUEST_BATCH_OPLOCK of winioctl.h. Every other open of the file breaks such an oplock, and waits until its owner
/// answers or closes the file.
const FSCTL_REQUEST_BATCH_OPLOCK: u32 = 0x0009_0008;

/// Prints `holds`, then `wanted` when somebody opens the file, and never answers. The end of this process frees the file.
pub fn run(path: &str) -> io::Result<()> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(path)?;
    // SAFETY: Without attributes and name, reset by hand, not set.
    let raw = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: A new handle that nothing else owns.
    let broken = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut request = OVERLAPPED {
        hEvent: broken.as_raw_handle(),
        ..OVERLAPPED::default()
    };
    // SAFETY: This request takes no buffers, and `request` lives as long as it is open: this function returns only if it was
    // not granted, and otherwise the process ends in here.
    let done = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_REQUEST_BATCH_OPLOCK,
            ptr::null(),
            0,
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            &raw mut request,
        )
    };
    let error = io::Error::last_os_error();
    // It is granted if the request waits for the break.
    if done != 0 || error.raw_os_error() != Some(ERROR_IO_PENDING.cast_signed()) {
        return Err(error);
    }
    println!("holds");
    // SAFETY: The event is open.
    if unsafe { WaitForSingleObject(broken.as_raw_handle(), INFINITE) } == WAIT_OBJECT_0 {
        println!("wanted");
    }
    crate::idle()
}
