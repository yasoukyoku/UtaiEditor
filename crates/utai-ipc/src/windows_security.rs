// SPDX-License-Identifier: MIT OR Apache-2.0
//! Shared access control for local IPC objects.
use std::{
    ffi::c_void,
    io, mem,
    os::windows::io::{AsRawHandle, BorrowedHandle, OwnedHandle, RawHandle},
    ptr,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{Authorization::*, *},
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
    token: &impl AsRawHandle,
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
/// The token of this process through the constant pseudo-handle that
/// GetCurrentProcessToken returns (Windows 8 and later). It needs no open and no
/// access check, so a thread that impersonates another identity still reads the
/// process's own token, and it grants the TOKEN_QUERY that every query here needs.
fn process_token() -> BorrowedHandle<'static> {
    // SAFETY: -4 is the current process token's pseudo-handle; it stays valid for the
    // life of the process and is never closed.
    unsafe { BorrowedHandle::borrow_raw(-4isize as RawHandle) }
}
/// The user SID of the process token, which the descriptor builder makes the owner.
pub(crate) struct UserSid(Vec<usize>);
impl UserSid {
    pub(crate) fn current() -> io::Result<Self> {
        token_information(&process_token(), TokenUser).map(Self)
    }
    fn sid(&self) -> PSID {
        // SAFETY: The storage holds the TOKEN_USER that GetTokenInformation wrote at its aligned start.
        unsafe { (*self.0.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
    /// Whether this SID owns the kernel object. The handle must grant READ_CONTROL.
    /// An object without an owner is not owned by this SID.
    pub(crate) fn owns(&self, object: &OwnedHandle) -> io::Result<bool> {
        let mut owner = ptr::null_mut();
        let mut raw = ptr::null_mut();
        // SAFETY: The live handle and the writable outputs are valid; only the owner is requested.
        let result = unsafe {
            GetSecurityInfo(
                object.as_raw_handle(),
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                &mut owner,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut raw,
            )
        };
        if result != 0 {
            return Err(io::Error::from_raw_os_error(result as i32));
        }
        let _storage = LocalMemory(raw);
        // SAFETY: owner points into the live returned descriptor and self holds a valid SID.
        Ok(!owner.is_null() && unsafe { EqualSid(owner, self.sid()) } != 0)
    }
    /// Whether two SIDs are equal.
    #[cfg(test)]
    pub(crate) fn same(&self, other: &UserSid) -> bool {
        // SAFETY: Both hold valid SIDs in live storage.
        unsafe { EqualSid(self.sid(), other.sid()) != 0 }
    }
    /// A well-known SID in place of the user, for tests of a foreign owner.
    #[cfg(test)]
    pub(crate) fn well_known(kind: WELL_KNOWN_SID_TYPE) -> io::Result<Self> {
        let header = mem::size_of::<TOKEN_USER>().div_ceil(mem::size_of::<usize>());
        let mut storage = vec![0usize; header + 16];
        let mut size = (16 * mem::size_of::<usize>()) as u32;
        let base = storage.as_mut_ptr();
        // SAFETY: The SID area starts header words into the storage, within its length.
        let sid = unsafe { base.add(header) }.cast();
        // SAFETY: The SID area is aligned and large enough for any well-known SID.
        if unsafe { CreateWellKnownSid(kind, ptr::null_mut(), sid, &mut size) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: The header area is aligned for TOKEN_USER and lies within the storage.
        unsafe {
            (*base.cast::<TOKEN_USER>()).User.Sid = sid;
        }
        // Moving the vector keeps its heap buffer, so the stored SID pointer stays valid.
        Ok(Self(storage))
    }
}
/// SECURITY_MANDATORY_MEDIUM_RID of winnt.h: the integrity level of an object without a mandatory label.
const MEDIUM_INTEGRITY: u32 = 0x2000;
/// SYSTEM_MANDATORY_LABEL_ACE_TYPE of winnt.h.
const MANDATORY_LABEL_ACE: u8 = 0x11;
/// The integrity level of a mandatory label SID: its last sub-authority.
///
/// # Safety
/// `sid` points to a valid SID.
unsafe fn integrity_of(sid: PSID) -> u32 {
    // SAFETY: The caller supplies a valid SID; the index is below its sub-authority count.
    unsafe {
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return 0;
        }
        *GetSidSubAuthority(sid, u32::from(count) - 1)
    }
}
/// Whether the mandatory label of a kernel object is below the integrity level of this process, a process above
/// medium counting as medium: objects that processes at medium or higher create carry no label, which Windows reads as
/// medium. A process of the same user that runs sandboxed at low integrity creates objects labelled low. The handle
/// must grant READ_CONTROL.
pub(crate) fn below_our_integrity(object: &OwnedHandle) -> io::Result<bool> {
    let token = token_information(&process_token(), TokenIntegrityLevel)?;
    // SAFETY: TokenIntegrityLevel returns a TOKEN_MANDATORY_LABEL at the aligned start of the storage.
    let ours = unsafe { integrity_of((*token.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid) };
    let mut sacl = ptr::null_mut();
    let mut raw = ptr::null_mut();
    // SAFETY: The live handle and the writable outputs are valid; only the label is requested.
    let result = unsafe {
        GetSecurityInfo(
            object.as_raw_handle(),
            SE_KERNEL_OBJECT,
            LABEL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut sacl,
            &mut raw,
        )
    };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result as i32));
    }
    let _storage = LocalMemory(raw);
    let mut theirs = MEDIUM_INTEGRITY;
    if !sacl.is_null() {
        // SAFETY: sacl points into the live returned descriptor.
        let count = unsafe { (*sacl).AceCount };
        for index in 0..u32::from(count) {
            let mut ace = ptr::null_mut();
            // SAFETY: The index is below the ACE count of this live ACL; ace is writable.
            if unsafe { GetAce(sacl, index, &mut ace) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: Every ACE starts with an ACE_HEADER.
            let header = unsafe { &*ace.cast::<ACE_HEADER>() };
            if header.AceType == MANDATORY_LABEL_ACE {
                // SAFETY: A mandatory label ACE holds its SID from SidStart on, within the ACE.
                theirs = unsafe {
                    let start = &raw const (*ace.cast::<SYSTEM_MANDATORY_LABEL_ACE>()).SidStart;
                    integrity_of(start.cast_mut().cast())
                };
                break;
            }
        }
    }
    Ok(theirs < ours.min(MEDIUM_INTEGRITY))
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
    /// The owner is set explicitly to the process token's user SID; connecting
    /// clients refuse a pipe whose owner is any other SID.
    fn build(extra: &str) -> io::Result<Self> {
        let token = process_token();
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
