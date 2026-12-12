// SPDX-License-Identifier: MIT OR Apache-2.0
//! Shared access control for local IPC objects.
use std::{
    ffi::c_void,
    io, mem,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{Authorization::*, *},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

pub(crate) fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

pub(crate) struct LocalMemory(pub *mut c_void);
impl Drop for LocalMemory {
    fn drop(&mut self) {
        // SAFETY: This allocation was returned by a LocalAlloc-family API and is uniquely owned.
        unsafe {
            LocalFree(self.0);
        }
    }
}
pub(crate) struct SecurityDescriptor(LocalMemory);
// SAFETY: The descriptor is immutable after construction and owns all its storage.
unsafe impl Send for SecurityDescriptor {}
// SAFETY: Shared access only reads the descriptor; Windows does not modify it during creation.
unsafe impl Sync for SecurityDescriptor {}

pub(crate) fn token_information(
    token: &OwnedHandle,
    class: TOKEN_INFORMATION_CLASS,
) -> io::Result<Vec<usize>> {
    let mut needed = 0;
    // SAFETY: Null buffer with length zero is the documented size query; needed is writable.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            ptr::null_mut(),
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut storage = vec![0usize; (needed as usize).div_ceil(mem::size_of::<usize>())];
    // SAFETY: Storage is aligned and large enough, and token is a live query handle.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            storage.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(storage)
}
fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = ptr::null_mut();
    // SAFETY: sid belongs to a live token-information buffer during this call.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _allocation = LocalMemory(text.cast());
    let mut length = 0;
    // SAFETY: A successful conversion returns a null-terminated UTF-16 allocation.
    unsafe {
        while *text.add(length) != 0 {
            length += 1;
        }
    }
    // SAFETY: The preceding scan found this allocation's terminator.
    Ok(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(text, length)
    }))
}
impl SecurityDescriptor {
    pub(crate) fn current_user() -> io::Result<Self> {
        Self::build("")
    }
    fn build(extra: &str) -> io::Result<Self> {
        let mut raw = ptr::null_mut();
        // SAFETY: GetCurrentProcess returns a valid pseudo-handle and raw is writable.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcessToken returned a new uniquely owned handle.
        let token = unsafe { OwnedHandle::from_raw_handle(raw) };
        let user = token_information(&token, TokenUser)?;
        // SAFETY: TokenUser returns a TOKEN_USER at an aligned address in user.
        let user = unsafe { &*user.as_ptr().cast::<TOKEN_USER>() };
        let owner = sid_text(user.User.Sid)?;
        let info = token_information(&token, TokenIsAppContainer)?;
        let app_container = info[0] as u32 != 0;
        let mut sddl = format!("O:{owner}D:P(D;;GA;;;NU)(A;;GA;;;{owner})");
        if app_container {
            let container = token_information(&token, TokenAppContainerSid)?;
            // SAFETY: TokenAppContainerSid returns this structure in aligned token storage.
            let container =
                unsafe { &*container.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>() };
            let sid = sid_text(container.TokenAppContainer)?;
            sddl.push_str(&format!("(A;;GA;;;{sid})"));
        }
        sddl.push_str(extra);
        #[cfg(test)]
        if app_container && !extra.is_empty() {
            sddl.push_str("(A;;GA;;;AC)");
        }
        Self::from_sddl(&sddl)
    }
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let text = wide(sddl);
        let mut raw = ptr::null_mut();
        // SAFETY: text is null-terminated and raw receives a newly allocated self-relative descriptor.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut raw,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(LocalMemory(raw)))
    }
    #[cfg(test)]
    pub(crate) fn test_control() -> io::Result<Self> {
        Self::build("(A;;GA;;;WD)")
    }
    #[cfg(test)]
    pub(crate) fn raw(&self) -> PSECURITY_DESCRIPTOR {
        self.0.0
    }
    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: 0,
        }
    }
}
