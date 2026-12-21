// SPDX-License-Identifier: GPL-3.0-or-later
//! Lets the sandboxed processes of the bundled web engine read its folder (ADR-0015 item 10).
//!
//! Every entry is checked, not the folder alone: a file that was moved in from another folder of the volume keeps the
//! access list it had there, and no grant on the folder reaches it.
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, LocalFree},
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
};

/// All application packages, and all restricted application packages.
const PACKAGES: [&str; 2] = ["S-1-15-2-1", "S-1-15-2-2"];
const READ_AND_EXECUTE: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
/// ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE and FILE_PERSISTENT_ACLS of winnt.h.
const ALLOWED: u8 = 0;
const DENIED: u8 = 1;
const KEEPS_ACCESS_LISTS: u32 = 8;

/// What a check found and changed.
#[derive(Debug)]
pub struct Access {
    pub entries: usize,
    /// Entries whose own list lacked the grant and has it now. Entries that inherit it from one of these do not count.
    pub granted: usize,
    /// Entries that the packages may not be able to read.
    pub failures: Vec<Failure>,
}

#[derive(Debug)]
pub struct Failure {
    pub path: PathBuf,
    pub call: &'static str,
    pub error: io::Error,
}

/// What an access list gives one package.
#[derive(PartialEq, Eq)]
enum Grant {
    Present,
    Missing,
    /// It is missing, and the list denies some of it or there is no list to add to. Reported and not changed.
    Denied,
}

/// Memory that Windows allocated for us.
struct Local(*mut std::ffi::c_void);
impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: The allocation came from a function that asks for LocalFree, and nothing else owns it.
        unsafe { LocalFree(self.0) };
    }
}

/// Checks every entry of the folder and grants what is missing. Links inside the folder are not followed, and an entry
/// that fails does not keep the others from being checked. Nothing is checked on a volume without access lists.
pub fn ensure(folder: &Path) -> Access {
    let mut access = Access {
        entries: 0,
        granted: 0,
        failures: Vec::new(),
    };
    let sids = match PACKAGES.map(sid) {
        [Ok(all), Ok(restricted)] => [all, restricted],
        [Err(error), _] | [_, Err(error)] => {
            let failure = at(folder, "ConvertStringSidToSidW")(error);
            access.failures.push(failure);
            return access;
        }
    };
    // A folder comes before its entries, because a grant on it reaches those that inherit.
    let mut waiting = match keeps_access_lists(folder) {
        Ok(true) => vec![folder.to_path_buf()],
        Ok(false) => vec![],
        Err(failure) => {
            access.failures.push(failure);
            return access;
        }
    };
    while let Some(path) = waiting.pop() {
        if let Err(failure) = check(&path, path == folder, &sids, &mut access, &mut waiting) {
            access.failures.push(failure);
        }
    }
    access
}

/// FAT and exFAT have none, and nobody is kept out of their files.
fn keeps_access_lists(folder: &Path) -> Result<bool, Failure> {
    let file = open(folder, READ_CONTROL)?;
    let (none, mut flags) = (ptr::null_mut(), 0);
    // SAFETY: The handle is live, the flags are writable, and nothing else is asked for.
    let read = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            ptr::null_mut(),
            0,
            none,
            none,
            &mut flags,
            ptr::null_mut(),
            0,
        )
    };
    if read == 0 {
        let error = io::Error::last_os_error();
        return Err(at(folder, "GetVolumeInformationByHandleW")(error));
    }
    Ok(flags & KEEPS_ACCESS_LISTS != 0)
}

/// Checks one entry. The entries of a folder are added to the waiting ones even if the folder itself fails.
fn check(
    path: &Path,
    top: bool,
    sids: &[Local],
    access: &mut Access,
    waiting: &mut Vec<PathBuf>,
) -> Result<(), Failure> {
    let kind = fs::symlink_metadata(path)
        .map_err(at(path, "GetFileInformationByHandle"))?
        .file_type();
    if kind.is_symlink() && !top {
        return Ok(());
    }
    access.entries += 1;
    let is_folder = top || kind.is_dir();
    let granted = ensure_entry(path, is_folder, sids);
    if is_folder {
        for entry in fs::read_dir(path).map_err(at(path, "FindFirstFileExW"))? {
            waiting.push(entry.map_err(at(path, "FindNextFileW"))?.path());
        }
    }
    access.granted += usize::from(granted?);
    Ok(())
}

/// Returns whether the entry lacked the grant and has it now.
fn ensure_entry(path: &Path, is_folder: bool, sids: &[Local]) -> Result<bool, Failure> {
    let refused = || {
        let error = io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32);
        at(path, "access check")(error)
    };
    match state(path, sids)? {
        Grant::Present => return Ok(false),
        Grant::Denied => return Err(refused()),
        Grant::Missing => grant(path, is_folder, sids)?,
    }
    // A network share can accept a list without keeping it.
    if state(path, sids)? != Grant::Present {
        return Err(refused());
    }
    Ok(true)
}

fn at(path: &Path, call: &'static str) -> impl FnOnce(io::Error) -> Failure {
    move |error| Failure {
        path: path.to_path_buf(),
        call,
        error,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn sid(text: &str) -> io::Result<Local> {
    let text = wide(text);
    let mut sid = ptr::null_mut();
    // SAFETY: The text ends with a zero and the output is writable.
    if unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Local(sid))
}

/// Opens an entry for its access list only. Going through a handle lets std handle long paths.
fn open(path: &Path, rights: u32) -> Result<File, Failure> {
    OpenOptions::new()
        .access_mode(rights)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map_err(at(path, "CreateFileW"))
}

/// The access list of an open entry, and the descriptor that holds it. The list can be null.
fn access_list(path: &Path, file: &File) -> Result<(*mut ACL, Local), Failure> {
    let (mut list, mut descriptor) = (ptr::null_mut(), ptr::null_mut());
    // SAFETY: The handle is live, the outputs are writable, and only the access list is asked for.
    let result = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut list,
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if result != 0 {
        let error = io::Error::from_raw_os_error(result as i32);
        return Err(at(path, "GetSecurityInfo")(error));
    }
    Ok((list, Local(descriptor)))
}

/// What the list gives both packages together.
fn state(path: &Path, sids: &[Local]) -> Result<Grant, Failure> {
    let file = open(path, READ_CONTROL)?;
    let (list, _descriptor) = access_list(path, &file)?;
    if list.is_null() {
        // Everybody has every access without a list, but a package has only what a list gives it.
        return Ok(Grant::Denied);
    }
    let (mut all_have_it, mut any_denial) = (true, false);
    for sid in sids {
        let (has_it, denial) = state_of(list, sid).map_err(at(path, "GetAce"))?;
        all_have_it &= has_it;
        any_denial |= denial;
    }
    Ok(match (all_have_it, any_denial) {
        (true, _) => Grant::Present,
        (false, true) => Grant::Denied,
        (false, false) => Grant::Missing,
    })
}

/// Whether the list lets this SID read and execute, and whether any entry denies it some of that, even one that comes
/// too late to matter. The entries are read in the order in which Windows reads them.
fn state_of(list: *const ACL, sid: &Local) -> io::Result<(bool, bool)> {
    let (mut missing, mut refused, mut denial) = (READ_AND_EXECUTE, 0, false);
    // SAFETY: The caller passes a live list.
    let count = unsafe { (*list).AceCount };
    for index in 0..u32::from(count) {
        let mut ace = ptr::null_mut();
        // SAFETY: The index is below the count of this live list, and the output is writable.
        if unsafe { GetAce(list, index, &mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: Every entry starts with a header.
        let header = unsafe { &*ace.cast::<ACE_HEADER>() };
        if u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0
            || !matches!(header.AceType, ALLOWED | DENIED)
        {
            continue;
        }
        // SAFETY: Entries of these two types have this layout; the SID starts at SidStart and lies within the entry.
        let (mask, ours) = unsafe {
            let entry = ace.cast::<ACCESS_ALLOWED_ACE>();
            let start = &raw mut (*entry).SidStart;
            ((*entry).Mask, EqualSid(start.cast(), sid.0) != 0)
        };
        if !ours {
            continue;
        }
        if header.AceType == ALLOWED {
            missing &= !mask;
        } else {
            refused |= mask & missing;
            denial |= mask & READ_AND_EXECUTE != 0;
        }
    }
    Ok((missing | refused == 0, denial))
}

/// Adds the grant to what the entry has. It would also take away what a denial has in common with it, so a list that
/// denies any of it must not come here.
fn grant(path: &Path, is_folder: bool, sids: &[Local]) -> Result<(), Failure> {
    let file = open(path, READ_CONTROL | WRITE_DAC)?;
    let (old, descriptor) = access_list(path, &file)?;
    let (mut control, mut revision) = (0, 0);
    // SAFETY: The descriptor is live and the outputs are writable.
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
        let error = io::Error::last_os_error();
        return Err(at(path, "GetSecurityDescriptorControl")(error));
    }
    // An entry that inherits nothing would otherwise begin to: Windows reports the flag but does not always store it.
    let protection = if control & SE_DACL_PROTECTED != 0 {
        PROTECTED_DACL_SECURITY_INFORMATION
    } else {
        0
    };
    let inheritance = if is_folder {
        SUB_CONTAINERS_AND_OBJECTS_INHERIT
    } else {
        NO_INHERITANCE
    };
    let entries: Vec<_> = sids
        .iter()
        .map(|sid| EXPLICIT_ACCESS_W {
            grfAccessPermissions: READ_AND_EXECUTE,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: inheritance,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                ptstrName: sid.0.cast(),
            },
        })
        .collect();
    let mut list = ptr::null_mut();
    // SAFETY: The entries and their SIDs live until the call is over, the old list is live, the output is writable.
    let result =
        unsafe { SetEntriesInAclW(entries.len() as u32, entries.as_ptr(), old, &mut list) };
    if result != 0 {
        let error = io::Error::from_raw_os_error(result as i32);
        return Err(at(path, "SetEntriesInAclW")(error));
    }
    let _list = Local(list.cast());
    // SAFETY: The handle has WRITE_DAC and the new list is live; nothing else is set.
    let result = unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | protection,
            ptr::null_mut(),
            ptr::null_mut(),
            list,
            ptr::null(),
        )
    };
    if result != 0 {
        let error = io::Error::from_raw_os_error(result as i32);
        return Err(at(path, "SetSecurityInfo")(error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::windows::process::CommandExt, process::Command};
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    /// Everybody has every access and nothing is inherited from the folder of the test.
    const OPEN: &str = "D:P(A;OICI;FA;;;WD)";

    struct Folder(PathBuf);
    impl Folder {
        /// A runtime of two folders and three files, none of which names the packages.
        fn new() -> Self {
            let run = utai_ipc::RunId::generate().unwrap();
            let base = std::env::temp_dir().join(format!("guardian-access-test-{run}"));
            fs::create_dir(&base).unwrap();
            let folder = Self(base);
            set(&folder.0, OPEN);
            fs::create_dir_all(folder.runtime().join("locales")).unwrap();
            for name in ["engine.exe", "engine.dll", "locales/en.pak"] {
                fs::write(folder.runtime().join(name), name).unwrap();
            }
            folder
        }
        fn runtime(&self) -> PathBuf {
            self.0.join("webview2")
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.0)
                && !std::thread::panicking()
            {
                panic!("removing the folder of the test: {error}");
            }
        }
    }

    fn descriptor(sddl: &str) -> Local {
        let text = wide(sddl);
        let mut descriptor = ptr::null_mut();
        // SAFETY: The text ends with a zero and the output is writable.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        assert_ne!(made, 0, "{sddl}: {}", io::Error::last_os_error());
        Local(descriptor)
    }

    /// Replaces the access list of an entry.
    fn set(path: &Path, sddl: &str) {
        let descriptor = descriptor(sddl);
        let (mut present, mut defaulted, mut list) = (0, 0, ptr::null_mut());
        // SAFETY: The descriptor is live and the outputs are writable.
        let read = unsafe {
            GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut list, &mut defaulted)
        };
        assert!(read != 0 && present != 0, "{sddl}");
        let file = open(path, READ_CONTROL | WRITE_DAC).unwrap();
        // SAFETY: The handle has WRITE_DAC and the list lives in the descriptor.
        let result = unsafe {
            SetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                list,
                ptr::null(),
            )
        };
        assert_eq!(result, 0, "{sddl}");
    }

    /// The numbers of a check without failures.
    fn counts(folder: &Path) -> (usize, usize) {
        let access = ensure(folder);
        assert!(access.failures.is_empty(), "{access:?}");
        (access.entries, access.granted)
    }

    /// The access list of an entry as text.
    fn text_of(path: &Path) -> String {
        let file = open(path, READ_CONTROL).unwrap();
        let (_, descriptor) = access_list(path, &file).unwrap();
        let mut text = ptr::null_mut();
        // SAFETY: The descriptor is live and the output is writable.
        let made = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor.0,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                ptr::null_mut(),
            )
        };
        assert_ne!(made, 0, "{}", io::Error::last_os_error());
        let _text = Local(text.cast());
        let length = (0..)
            // SAFETY: The text ends with a zero.
            .take_while(|&i| unsafe { *text.add(i) } != 0)
            .count();
        // SAFETY: The length was counted above, and the text lives until the end of this function.
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
    }

    #[test]
    fn a_folder_without_the_grant_gets_it_once() {
        let folder = Folder::new();
        // The change of the folder reaches the others, which inherit from it.
        assert_eq!(counts(&folder.runtime()), (5, 1));
        assert_eq!(counts(&folder.runtime()), (5, 0));
        let list = text_of(&folder.runtime());
        for sid in ["AC", "S-1-15-2-2"] {
            let grant = format!("(A;OICI;0x1200a9;;;{sid})");
            assert!(list.contains(&grant), "{list}");
        }
        // A file that is unpacked later inherits it.
        fs::write(folder.runtime().join("locales/ja.pak"), "later").unwrap();
        assert_eq!(counts(&folder.runtime()), (6, 0));
    }

    #[test]
    fn a_file_that_was_moved_in_gets_the_grant() {
        let folder = Folder::new();
        counts(&folder.runtime());
        fs::write(folder.0.join("staged.dll"), "staged").unwrap();
        fs::rename(
            folder.0.join("staged.dll"),
            folder.runtime().join("locales/staged.dll"),
        )
        .unwrap();
        assert_eq!(counts(&folder.runtime()), (6, 1));
        assert_eq!(counts(&folder.runtime()), (6, 0));
    }

    #[test]
    fn an_entry_needs_the_whole_grant_for_both_packages() {
        let folder = Folder::new();
        counts(&folder.runtime());
        let file = folder.runtime().join("engine.dll");
        for (list, granted) in [
            ("D:P(A;;FA;;;WD)(A;;0x1200a9;;;S-1-15-2-1)", 1),
            ("D:P(A;;FA;;;WD)(A;;0x1200a9;;;S-1-15-2-2)", 1),
            // Reading without executing.
            ("D:P(A;;FA;;;WD)(A;;FR;;;S-1-15-2-1)(A;;FR;;;S-1-15-2-2)", 1),
            // Under a condition.
            (
                "D:P(A;;FA;;;WD)(XA;;FA;;;S-1-15-2-1;(@User.a==1))(A;;0x1200a9;;;S-1-15-2-2)",
                1,
            ),
            // In two parts, and more than needed.
            (
                "D:P(A;;FR;;;S-1-15-2-1)(A;;FX;;;S-1-15-2-1)(A;;FA;;;S-1-15-2-2)(A;;FA;;;WD)",
                0,
            ),
            // Denied only what was given before, and what nobody asked for.
            (
                "D:P(A;;FA;;;S-1-15-2-1)(D;;FR;;;S-1-15-2-1)(D;;SD;;;S-1-15-2-2)(A;;FA;;;S-1-15-2-2)(A;;FA;;;WD)",
                0,
            ),
        ] {
            set(&file, list);
            assert_eq!(counts(&folder.runtime()), (5, granted), "{list}");
            assert_eq!(counts(&folder.runtime()), (5, 0), "{list}");
        }
        // Only for what inherits from it. A file keeps no such entry, so a folder has it; its file inherits the grant.
        let locales = folder.runtime().join("locales");
        let heirs = "D:P(A;OICI;FA;;;WD)(A;OICIIO;FA;;;S-1-15-2-1)(A;OICIIO;FA;;;S-1-15-2-2)";
        set(&locales, heirs);
        assert_eq!(counts(&folder.runtime()), (5, 1));
    }

    #[test]
    fn what_an_entry_had_stays() {
        let folder = Folder::new();
        let file = folder.runtime().join("engine.exe");
        set(
            &file,
            "D:P(D;;SD;;;S-1-15-2-2)(A;;FR;;;S-1-15-2-1)(A;;FA;;;WD)(A;;FR;;;BG)",
        );
        counts(&folder.runtime());
        let list = text_of(&file);
        assert!(list.starts_with("D:P"), "{list}");
        for part in [
            "(D;;SD;;;S-1-15-2-2)",
            "(A;;FA;;;WD)",
            "(A;;FR;;;BG)",
            "(A;;0x1200a9;;;AC)",
            "(A;;0x1200a9;;;S-1-15-2-2)",
        ] {
            assert!(list.contains(part), "{list}");
        }
    }

    /// SetFileSecurityW does not store that the list is the entry's own, so a new list could bring in the folder's.
    #[test]
    fn an_entry_that_inherits_nothing_does_not_begin_to() {
        let folder = Folder::new();
        counts(&folder.runtime());
        let file = folder.runtime().join("engine.dll");
        let own = descriptor("D:(A;;0x1301bf;;;WD)");
        let name = wide(file.to_str().unwrap());
        // SAFETY: The name ends with a zero and the descriptor is live.
        let set = unsafe { SetFileSecurityW(name.as_ptr(), DACL_SECURITY_INFORMATION, own.0) };
        assert_ne!(set, 0, "{}", io::Error::last_os_error());
        assert_eq!(counts(&folder.runtime()), (5, 1));
        let list = text_of(&file);
        assert_eq!(list.matches('(').count(), 3, "{list}");
        assert!(list.contains("(A;;0x1301bf;;;WD)"), "{list}");
    }

    #[test]
    fn an_entry_that_denies_the_access_or_has_no_list_is_reported_and_left() {
        let folder = Folder::new();
        let file = folder.runtime().join("locales/en.pak");
        for list in [
            "D:P(D;;FX;;;S-1-15-2-2)(A;;FA;;;WD)",
            "D:P(D;;FX;;;S-1-15-2-2)(A;;FA;;;S-1-15-2-1)(A;;FA;;;S-1-15-2-2)(A;;FA;;;WD)",
            // Denied too late to matter, but a grant would take the denial away.
            "D:P(A;;FA;;;S-1-15-2-1)(D;;FR;;;S-1-15-2-1)(A;;FA;;;WD)",
            "D:P(A;;FR;;;S-1-15-2-1)(D;;FR;;;S-1-15-2-1)(A;;FA;;;WD)",
            "D:NO_ACCESS_CONTROL",
        ] {
            set(&file, list);
            let before = text_of(&file);
            let access = ensure(&folder.runtime());
            assert_eq!(access.failures.len(), 1, "{list}: {access:?}");
            let failure = &access.failures[0];
            assert_eq!((&failure.path, failure.call), (&file, "access check"));
            assert_eq!(failure.error.raw_os_error(), Some(5));
            assert_eq!(text_of(&file), before);
        }
    }

    /// The folder that fails comes first, so everything below it shows that the check went on.
    #[test]
    fn an_entry_that_cannot_be_changed_does_not_end_the_check() {
        let folder = Folder::new();
        let locales = folder.runtime().join("locales");
        // The file first: a new list on its folder would take away what it inherits.
        set(&locales.join("en.pak"), OPEN);
        // OW takes away what an owner may do without being listed.
        set(&locales, "D:P(A;;0x1301ff;;;WD)(A;;0x1200a9;;;OW)");
        if open(&locales, WRITE_DAC).is_ok() {
            // The restore privilege, which some shells of an administrator turn on, opens every access list.
            println!("not checked: no access list keeps this process from changing it");
            return;
        }
        let access = ensure(&folder.runtime());
        assert_eq!(
            (access.entries, access.failures.len()),
            (5, 1),
            "{access:?}"
        );
        let failure = &access.failures[0];
        assert_eq!((&failure.path, failure.call), (&locales, "CreateFileW"));
        assert_eq!(failure.error.raw_os_error(), Some(5));
        let sids = PACKAGES.map(|text| sid(text).unwrap());
        for name in ["engine.exe", "engine.dll", "locales/en.pak"] {
            let found = state(&folder.runtime().join(name), &sids).unwrap();
            assert!(found == Grant::Present, "{name}");
        }
    }

    #[test]
    fn a_link_inside_is_not_followed_and_a_linked_folder_is() {
        let folder = Folder::new();
        let outside = folder.0.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("other.txt"), "not ours").unwrap();
        let link = |from: &Path, to: &Path| {
            let made = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([from, to])
                // With a console of its own: now and then a Ctrl+C in that of the tests ended it.
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        };
        link(&folder.runtime().join("link"), &outside);
        assert_eq!(counts(&folder.runtime()).0, 5);
        let sids = PACKAGES.map(|text| sid(text).unwrap());
        let found = state(&outside.join("other.txt"), &sids).unwrap();
        assert!(found == Grant::Missing);
        let alias = folder.0.join("alias");
        link(&alias, &folder.runtime());
        assert_eq!(counts(&alias), (5, 0));
    }
}
