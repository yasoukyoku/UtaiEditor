// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Deadline, Result};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

/// Only a handle obtained by the launcher; no later operation depends on std's Child.
#[derive(Clone, Debug)]
pub struct Process {
    pub(crate) handle: Arc<OwnedHandle>,
    pub pid: u32,
}
impl Process {
    pub fn from_started(handle: OwnedHandle, pid: u32) -> Self {
        Self {
            handle: Arc::new(handle),
            pid,
        }
    }
    pub fn creation_time(&self, wait: &Deadline) -> Result<String> {
        creation_time(self.handle.as_raw_handle(), wait)
    }
    pub fn exit_code(&self, wait: &Deadline) -> Result<Option<u32>> {
        // SAFETY: The retained process handle grants synchronization and remains live.
        let status = unsafe { WaitForSingleObject(self.handle.as_raw_handle(), 0) };
        match status {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: The retained process handle grants query access and output is live.
                if unsafe { GetExitCodeProcess(self.handle.as_raw_handle(), &mut code) } == 0 {
                    return Err(wait.os("GetExitCodeProcess", std::io::Error::last_os_error()));
                }
                Ok(Some(code))
            }
            _ => Err(wait.os("WaitForSingleObject", std::io::Error::last_os_error())),
        }
    }
    pub fn wait(&self, wait: &Deadline) -> Result<u32> {
        loop {
            if let Some(code) = self.exit_code(wait)? {
                return Ok(code);
            }
            wait.pause()?;
        }
    }
}
pub(crate) fn creation_time(handle: HANDLE, wait: &Deadline) -> Result<String> {
    let (mut start, mut end, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: The caller retains a query handle and the four output structures are live.
    if unsafe { GetProcessTimes(handle, &mut start, &mut end, &mut kernel, &mut user) } == 0 {
        return Err(wait.os("GetProcessTimes", std::io::Error::last_os_error()));
    }
    Ok((u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime)).to_string())
}

pub fn removed_variable(name: &OsStr) -> bool {
    // These prefixes are ASCII; ordinal case folding cannot introduce an ASCII prefix.
    let upper = name.to_string_lossy().to_ascii_uppercase();
    ["UTAI_", "WEBVIEW2_", "COREWEBVIEW2_"]
        .iter()
        .any(|prefix| upper.starts_with(prefix))
}
pub fn filtered_environment(
    entries: impl IntoIterator<Item = (OsString, OsString)>,
    diagnostics: bool,
) -> Vec<(OsString, OsString)> {
    let mut entries: Vec<_> = entries
        .into_iter()
        .filter(|(key, _)| !removed_variable(key))
        .collect();
    if diagnostics {
        entries.push(("UTAI_DIAG".into(), "1".into()));
    }
    entries
}

/// Complete input for a replaceable launcher, including a Windows command line.
#[derive(Debug)]
pub struct PreparedStart {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub command_line: OsString,
    pub environment: Vec<(OsString, OsString)>,
    pub current_dir: PathBuf,
    pub stdout: File,
    pub stderr: File,
}
impl PreparedStart {
    pub fn spawn(self, wait: &Deadline) -> Result<Process> {
        wait.check()?;
        let child = Command::new(&self.program)
            .args(&self.args)
            .env_clear()
            .envs(self.environment)
            .current_dir(&self.current_dir)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(self.stdout)
            .stderr(self.stderr)
            .spawn()
            .map_err(|e| wait.os("CreateProcessW", e))?;
        let pid = child.id();
        Ok(Process::from_started(child.into(), pid))
    }
}
pub fn command_line(program: &OsStr, args: &[OsString]) -> OsString {
    use std::os::windows::ffi::OsStringExt;
    let mut output = Vec::new();
    for arg in std::iter::once(program).chain(args.iter().map(OsString::as_os_str)) {
        if !output.is_empty() {
            output.push(b' ' as u16);
        }
        output.push(b'"' as u16);
        let mut slashes = 0;
        for ch in arg.encode_wide() {
            if ch == b'\\' as u16 {
                slashes += 1;
                continue;
            }
            output.extend(std::iter::repeat_n(
                b'\\' as u16,
                if ch == b'"' as u16 {
                    slashes * 2 + 1
                } else {
                    slashes
                },
            ));
            output.push(ch);
            slashes = 0;
        }
        output.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
        output.push(b'"' as u16);
    }
    OsString::from_wide(&output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removes_all_reserved_prefixes_without_regard_to_case() {
        let keys = [
            "utai_old",
            "UtAi_DIAG",
            "webview2_option",
            "CoreWebView2_option",
            "PATH",
            "UTAI",
            "OTHER_UTAI_X",
        ];
        let entries = keys
            .iter()
            .map(|key| (OsString::from(key), OsString::from("value")));
        let actual = filtered_environment(entries, true);
        assert_eq!(
            actual
                .iter()
                .map(|(key, _)| key.to_str().unwrap())
                .collect::<Vec<_>>(),
            ["PATH", "UTAI", "OTHER_UTAI_X", "UTAI_DIAG"]
        );
        assert_eq!(actual.last().unwrap().1, "1");
        assert!(
            filtered_environment([(OsString::from("UTAI_DIAG"), OsString::from("1"))], false)
                .is_empty()
        );
    }
    #[test]
    fn command_line_quotes_spaces_quotes_and_trailing_slashes() {
        let line = command_line(
            OsStr::new("folder/program.exe"),
            &["a b".into(), "a\"b".into(), "c\\".into(), "".into()],
        );
        assert_eq!(
            line,
            "\"folder/program.exe\" \"a b\" \"a\\\"b\" \"c\\\\\" \"\""
        );
    }
}
