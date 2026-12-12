// SPDX-License-Identifier: MIT OR Apache-2.0
//! Named audio-owned clock mappings. Readers obtain the name from clock.describe.
use crate::{
    connection_failed,
    names::RunId,
    pipe::{owned, random_hex},
    shared_clock::{ClockPublisher, ClockReader, ClockWords},
    windows_security::{SecurityDescriptor, wide},
};
use std::{
    io,
    os::windows::io::{AsRawHandle, OwnedHandle},
};
use utai_protocol::{clock::RECORD_BYTES, constants, types::ErrorObject};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, INVALID_HANDLE_VALUE},
    System::Memory::*,
};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClockSectionName(String);
impl ClockSectionName {
    pub fn parse(name: &str) -> Result<Self, &'static str> {
        let rest = name
            .strip_prefix(constants::CLOCK_SECTION_PREFIX)
            .ok_or("invalid clock section prefix")?;
        let (run, publisher) = rest
            .split_once("-clock-")
            .ok_or("invalid clock section separator")?;
        RunId::parse(run)?;
        if publisher.len() != 16
            || !publisher
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err("publisher id must be 16 lowercase hexadecimal digits");
        }
        Ok(Self(name.into()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
pub struct ClockSection {
    name: ClockSectionName,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    writable: bool,
    _publisher_handle: Option<OwnedHandle>,
}
// SAFETY: The mapping is retained by this owner; access is through atomic 32-bit words.
unsafe impl Send for ClockSection {}
// SAFETY: Shared references expose readers only; creating a publisher requires an exclusive borrow.
unsafe impl Sync for ClockSection {}
impl ClockSection {
    /// Create a section under a new random publisher id and map it writable. It gets
    /// the pipes' protected descriptor (owner and allowed user: the process token's
    /// user; NETWORK denied; in an AppContainer also the process's container), and its
    /// handle is not inheritable.
    pub fn create(run: &RunId, publisher_role: &str) -> Result<Self, ErrorObject> {
        let publisher =
            random_hex::<8>().map_err(|e| failed(publisher_role, "BCryptGenRandom", e))?;
        let name = ClockSectionName::parse(&format!(
            "{}{run}-clock-{publisher}",
            constants::CLOCK_SECTION_PREFIX
        ))
        .expect("generated section name");
        Self::create_named(name, publisher_role)
    }
    /// Explicit creation is useful when restoring a described name. Existing names
    /// are always refused; a restarted publisher should normally call create.
    pub fn create_named(name: ClockSectionName, publisher_role: &str) -> Result<Self, ErrorObject> {
        let descriptor = SecurityDescriptor::current_user()
            .map_err(|e| failed(publisher_role, "section descriptor", e))?;
        let attributes = descriptor.attributes();
        let wide = wide(name.as_str());
        // SAFETY: The page-file mapping has a live explicit descriptor, terminated name and fixed nonzero size.
        let raw = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                &attributes,
                PAGE_READWRITE,
                0,
                RECORD_BYTES as u32,
                wide.as_ptr(),
            )
        };
        // SAFETY: GetLastError is read immediately after creation, before any other Windows call.
        let status = unsafe { GetLastError() };
        let handle = owned(raw).map_err(|e| failed(publisher_role, "CreateFileMappingW", e))?;
        if status == ERROR_ALREADY_EXISTS {
            return Err(connection_failed(
                publisher_role,
                status,
                "CreateFileMappingW: Win32 183 (section already exists)",
            ));
        }
        // SAFETY: The newly created section permits a writable 128-byte view.
        let view = unsafe {
            MapViewOfFile(
                handle.as_raw_handle(),
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                0,
                RECORD_BYTES,
            )
        };
        if view.Value.is_null() {
            return Err(failed(
                publisher_role,
                "MapViewOfFile publisher",
                io::Error::last_os_error(),
            ));
        }
        Ok(Self {
            name,
            view,
            writable: true,
            _publisher_handle: Some(handle),
        })
    }
    /// Open a described section and map a read-only view (page protection
    /// PAGE_READONLY), then close the section handle. Such a section has no publisher.
    pub fn open(name: &str, publisher_role: &str, local_role: &str) -> Result<Self, ErrorObject> {
        let name =
            ClockSectionName::parse(name).map_err(|detail| crate::malformed(local_role, detail))?;
        let wide = wide(name.as_str());
        // SAFETY: A checked terminated name is opened read-only and non-inheritable.
        let handle = owned(unsafe { OpenFileMappingW(FILE_MAP_READ, 0, wide.as_ptr()) })
            .map_err(|e| failed(publisher_role, "OpenFileMappingW", e))?;
        // SAFETY: The handle grants read mapping rights; the view is exactly the contract's record size.
        let view =
            unsafe { MapViewOfFile(handle.as_raw_handle(), FILE_MAP_READ, 0, 0, RECORD_BYTES) };
        if view.Value.is_null() {
            return Err(failed(
                publisher_role,
                "MapViewOfFile reader",
                io::Error::last_os_error(),
            ));
        }
        // The handle closes here. The view retains the record bytes; the publisher retains the named handle.
        Ok(Self {
            name,
            view,
            writable: false,
            _publisher_handle: None,
        })
    }
    pub fn name(&self) -> &ClockSectionName {
        &self.name
    }
    fn words(&self) -> &ClockWords {
        // SAFETY: Windows page-aligns the live 128-byte mapping. AtomicU32 matches
        // the initialized 32-bit words; readonly views are used only with Relaxed loads.
        unsafe { &*self.view.Value.cast::<ClockWords>() }
    }
    pub fn reader(&self) -> ClockReader<'_> {
        ClockReader::new(self.words())
    }
    pub fn publisher(&mut self) -> Option<ClockPublisher<'_>> {
        self.writable.then(|| ClockPublisher::new(self.words()))
    }
    /// The mapped view, for tests that query its page protection.
    #[cfg(test)]
    pub(crate) fn view_address(&self) -> *const std::ffi::c_void {
        self.view.Value
    }
    /// The publisher's named section handle; readers keep none.
    #[cfg(test)]
    pub(crate) fn section_handle(&self) -> Option<&OwnedHandle> {
        self._publisher_handle.as_ref()
    }
}
impl Drop for ClockSection {
    fn drop(&mut self) {
        // SAFETY: This owner holds the unique mapping view and no borrowed reader or publisher can outlive it.
        let result = unsafe { UnmapViewOfFile(self.view) };
        debug_assert_ne!(result, 0, "UnmapViewOfFile failed");
    }
}
fn failed(role: &str, call: &str, error: io::Error) -> ErrorObject {
    let number = error.raw_os_error().unwrap_or(0) as u32;
    connection_failed(role, number, format!("{call}: Win32 {number}"))
}
