// SPDX-License-Identifier: GPL-3.0-or-later
//! Stable process snapshots, job containment and independent app-root evidence.
use crate::{Check, Error, Status};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallError {
    pub call: &'static str,
    pub number: u32,
}
#[derive(Clone, Debug)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub start: Result<u64, CallError>,
    pub name: String,
    pub image: Result<String, CallError>,
}
#[derive(Clone, Debug)]
pub struct Member {
    pub pid: u32,
    pub start: u64,
    pub image: Option<String>,
}
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub members: Vec<Member>,
    pub skipped: Vec<u32>,
}
impl Answer {
    pub fn from_protocol(answer: &utai_protocol::types::JobMembers) -> Result<Self, Error> {
        let members = answer
            .members
            .iter()
            .map(|member| {
                Ok(Member {
                    pid: member.pid,
                    start: member.process_start_time.parse().map_err(|_| {
                        Error::data("process membership", "numeric processStartTime")
                    })?,
                    image: member.image_name.clone(),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Self {
            members,
            skipped: answer.skipped.iter().map(|item| item.pid).collect(),
        })
    }
}
#[derive(Clone, Debug)]
pub struct Required {
    pub name: String,
    pub minimum: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity {
    pub pid: u32,
    pub start: u64,
}
#[derive(Clone, Debug)]
pub struct Lists {
    pub tree: Vec<Process>,
    pub root: Vec<Process>,
    pub unreadable: Vec<Process>,
}

fn plain_path(path: &str) -> String {
    let value = path.replace('/', r"\");
    if value
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
    {
        format!(r"\\{}", &value[8..])
    } else if let Some(tail) = value.strip_prefix(r"\\?\")
        && drive_path(tail)
    {
        tail.to_string()
    } else {
        value
    }
}
fn drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
        && bytes.get(2) == Some(&b'\\')
}
pub fn absolute_image(path: &str) -> bool {
    let path = plain_path(path);
    if path.starts_with(r"\\?\") || path.starts_with(r"\\.\") {
        return false;
    }
    drive_path(&path)
        || path.strip_prefix(r"\\").is_some_and(|tail| {
            let mut parts = tail.split('\\');
            parts.next().is_some_and(|part| !part.is_empty())
                && parts.next().is_some_and(|part| !part.is_empty())
        })
}
/// Windows path components, including extended and slash spellings. `base`
/// supplies the caller's current directory for a relative root, without I/O.
pub fn normalize(path: &str, base: &str) -> Result<String, Error> {
    let mut value = plain_path(path);
    if value.starts_with(r"\\?\") {
        return Err(Error::data("process root", "absolute drive or UNC root"));
    }
    let absolute = absolute_image(&value);
    if !absolute {
        if base.is_empty() {
            return Err(Error::data(
                "process root",
                "absolute base for relative root",
            ));
        }
        value = format!("{}\\{value}", normalize(base, "")?);
    }
    let unc = value.starts_with("\\\\");
    let mut parts: Vec<&str> = Vec::new();
    for part in value
        .split('\\')
        .filter(|part| !part.is_empty() && *part != ".")
    {
        if part == ".." {
            if parts.len() > 1 {
                parts.pop();
            }
        } else {
            parts.push(part);
        }
    }
    Ok(format!("{}{}", if unc { "\\\\" } else { "" }, parts.join("\\")).to_lowercase())
}
pub fn relative(image: &str, root: &str, base: &str) -> Result<Option<String>, Error> {
    if !absolute_image(image) {
        return Ok(None);
    }
    let image = normalize(image, "")?;
    let root = normalize(root, base)?;
    Ok(image.strip_prefix(&(root + "\\")).map(str::to_string))
}
fn ours(process: &Process, required: &[Required]) -> bool {
    required
        .iter()
        .any(|item| item.name.eq_ignore_ascii_case(&process.name))
}
pub struct Prestart {
    pub below_root: Vec<Process>,
    pub unreadable: Vec<Process>,
}
/// An unreadable name is a note, not proof of a process below this root.
pub fn prestart(
    rows: &[Process],
    root: &str,
    base: &str,
    required: &[Required],
) -> Result<Prestart, Error> {
    let mut result = Prestart {
        below_root: Vec::new(),
        unreadable: Vec::new(),
    };
    for row in rows {
        match &row.image {
            Ok(image) if relative(image, root, base)?.is_some() => {
                result.below_root.push(row.clone())
            }
            Err(_) if ours(row, required) => result.unreadable.push(row.clone()),
            _ => {}
        }
    }
    Ok(result)
}
fn stable(before: &[Process], after: &[Process]) -> Vec<Process> {
    before
        .iter()
        .filter(|process| {
            process.start.is_ok()
                && after
                    .iter()
                    .any(|next| next.pid == process.pid && next.start == process.start)
        })
        .cloned()
        .collect()
}
/// Same-image helpers can precede their shell in a snapshot.
pub fn find_shell(
    before: &[Process],
    after: &[Process],
    root: &str,
    base: &str,
) -> Option<Identity> {
    let below_root = |process: &Process| {
        process
            .image
            .as_ref()
            .is_ok_and(|image| relative(image, root, base).ok().flatten().is_some())
    };
    stable(before, after).into_iter().find_map(|process| {
        let start = process.start.ok()?;
        (process.name.eq_ignore_ascii_case("utai-ui.exe")
            && below_root(&process)
            && before.iter().any(|parent| {
                parent.pid == process.parent
                    && parent.name.eq_ignore_ascii_case("UtaiEditor.exe")
                    && parent.start.is_ok_and(|time| time <= start)
                    && below_root(parent)
            }))
        .then_some(Identity {
            pid: process.pid,
            start,
        })
    })
}

/// The shell and every process below it.
pub fn tree(processes: &[Process], shell: Identity) -> BTreeSet<Identity> {
    let mut tree = BTreeSet::from([shell]);
    loop {
        let old = tree.len();
        for process in processes {
            if let Ok(start) = process.start
                && tree
                    .iter()
                    .any(|parent| parent.pid == process.parent && parent.start <= start)
            {
                tree.insert(Identity {
                    pid: process.pid,
                    start,
                });
            }
        }
        if old == tree.len() {
            return tree;
        }
    }
}

pub fn lists(
    before: &[Process],
    after: &[Process],
    root: &str,
    base: &str,
    shell: Identity,
    required: &[Required],
) -> Result<Lists, Error> {
    let processes = stable(before, after);
    let tree = tree(&processes, shell);
    let mut output = Lists {
        tree: Vec::new(),
        root: Vec::new(),
        unreadable: Vec::new(),
    };
    let mut unreadable_pids = BTreeSet::new();
    for process in before.iter().chain(after) {
        if (process.image.is_err() || process.start.is_err())
            && ours(process, required)
            && unreadable_pids.insert(process.pid)
        {
            output.unreadable.push(process.clone());
        }
    }
    for process in processes {
        if process.start.is_ok_and(|start| {
            tree.contains(&Identity {
                pid: process.pid,
                start,
            })
        }) {
            output.tree.push(process.clone());
        }
        if let Ok(image) = &process.image
            && relative(image, root, base)?.is_some()
        {
            output.root.push(process);
        }
    }
    Ok(output)
}

pub struct Request<'a> {
    pub root: &'a str,
    pub base: &'a str,
    pub guardian: Identity,
    pub shell: Identity,
    pub required: &'a [Required],
    pub engine: &'a str,
    pub engine_minimum: usize,
}
pub(crate) fn engine_process(process: &Process, shell: Identity, image: &str) -> bool {
    process.name.eq_ignore_ascii_case(image)
        && !(process.pid == shell.pid && process.start == Ok(shell.start))
}
pub fn judge(
    before: &[Process],
    after: &[Process],
    answer: &Answer,
    request: &Request<'_>,
) -> Result<Vec<Check>, Error> {
    let data = lists(
        before,
        after,
        request.root,
        request.base,
        request.shell,
        request.required,
    )?;
    let mut checks = Vec::new();
    if !data.unreadable.is_empty() {
        let details: Vec<_> = data
            .unreadable
            .iter()
            .map(|process| {
                format!(
                    "{} pid {}: {}",
                    process.name,
                    process.pid,
                    match (&process.start, &process.image) {
                        (Err(error), _) | (_, Err(error)) =>
                            format!("{} OS {}", error.call, error.number),
                        _ => String::new(),
                    }
                )
            })
            .collect();
        checks.push(Check::new(
            "PROCESS_UNREADABLE",
            Status::CouldNotJudge,
            details.join("; "),
        ));
    }
    if !answer.skipped.is_empty() {
        checks.push(Check::new(
            "PROCESS_SKIPPED",
            Status::CouldNotJudge,
            "diag.jobMembers skipped identities; complete membership evidence is missing",
        ));
    }
    let non_absolute: Vec<_> = stable(before,after).iter().filter(|process|
        process.image.as_ref().is_ok_and(|image|!absolute_image(image)))
        .map(|process|serde_json::json!({"pid":process.pid,"reason":"image is not an absolute drive or UNC path"})).collect();
    let root_complete = request.required.iter().all(|item| {
        data.root
            .iter()
            .filter(|process| process.name.eq_ignore_ascii_case(&item.name))
            .count()
            >= item.minimum
    });
    checks.push(Check::new(
        "PROCESS_ROOT_PROGRAMS",
        if root_complete && !data.root.is_empty() {
            Status::Pass
        } else {
            Status::Finding
        },
        "app-root list must name every required program at its minimum count",
    ));
    if let Some(check) = checks.last_mut() {
        check.numbers = serde_json::json!({"nonAbsoluteImages":non_absolute});
    }
    let shell_present = data.tree.iter().any(|process| {
        process.pid == request.shell.pid && process.start == Ok(request.shell.start)
    });
    let engine_count = data
        .tree
        .iter()
        .filter(|process| engine_process(process, request.shell, request.engine))
        .count();
    checks.push(Check::new(
        "PROCESS_TREE",
        if shell_present && engine_count >= request.engine_minimum {
            Status::Pass
        } else {
            Status::Finding
        },
        format!(
            "shell tree engines {engine_count}, required {}",
            request.engine_minimum
        ),
    ));
    let mut wanted = BTreeMap::new();
    for process in data.tree.iter().chain(&data.root) {
        if let Ok(start) = process.start
            && (Identity {
                pid: process.pid,
                start,
            }) != request.guardian
        {
            wanted.insert(process.pid, start);
        }
    }
    let outside: Vec<_> = wanted
        .iter()
        .filter(|(pid, start)| {
            !answer
                .members
                .iter()
                .any(|member| member.pid == **pid && member.start == **start)
        })
        .collect();
    checks.push(Check::new(
        "PROCESS_OUTSIDE_JOB",
        if outside.is_empty() {
            Status::Pass
        } else {
            Status::Finding
        },
        format!(
            "{} stable tree/root identities absent or mismatched in job answer",
            outside.len()
        ),
    ));
    // Every extra identity must be explainable by ancestry under a named plan
    // process (the guardian is the plan's parent), or by the console host.
    let stable = stable(before, after);
    let mut explained = BTreeSet::from([request.guardian]);
    for process in &data.root {
        if let Ok(start) = process.start {
            explained.insert(Identity {
                pid: process.pid,
                start,
            });
        }
    }
    loop {
        let old = explained.len();
        for process in &stable {
            if let Ok(start) = process.start
                && explained
                    .iter()
                    .any(|parent| parent.pid == process.parent && parent.start <= start)
            {
                explained.insert(Identity {
                    pid: process.pid,
                    start,
                });
            }
        }
        if old == explained.len() {
            break;
        }
    }
    let extra = answer
        .members
        .iter()
        .filter(|member| {
            stable
                .iter()
                .any(|process| process.pid == member.pid && process.start == Ok(member.start))
        })
        .filter(|member| {
            (member.pid == request.guardian.pid && member.start == request.guardian.start)
                || (!wanted.contains_key(&member.pid)
                    && !explained.contains(&Identity {
                        pid: member.pid,
                        start: member.start,
                    })
                    && !member
                        .image
                        .as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case("conhost.exe")))
        })
        .count();
    let not_judged: Vec<_> = answer.members.iter().filter(|member|
        !stable.iter().any(|process|process.pid==member.pid && process.start==Ok(member.start)))
        .map(|member|serde_json::json!({"pid":member.pid,"start":member.start.to_string(),"reason":"identity not seen in both snapshots"})).collect();
    let mut membership = Check::new(
        "PROCESS_EXTRA_MEMBER",
        if extra == 0 {
            Status::Pass
        } else {
            Status::Finding
        },
        format!("{extra} unexplained stable job members"),
    );
    membership.numbers = serde_json::json!({"notJudged":not_judged});
    checks.push(membership);
    Ok(checks)
}

/// The pre-end scan must prove that the very same root function found all
/// named programs, before an empty post-end list can demonstrate containment.
pub fn judge_end(
    before: &[Process],
    after: &[Process],
    request: &Request<'_>,
) -> Result<Check, Error> {
    for process in after {
        if ours(process, request.required)
            && (process.image.is_err() || process.start.is_err())
            && !process
                .start
                .is_ok_and(|start| start < request.guardian.start)
        {
            return Ok(Check::new(
                "PROCESS_END_UNREADABLE",
                Status::CouldNotJudge,
                "a possible survivor cannot be identified by query-only calls",
            ));
        }
    }
    let root_list = |processes: &[Process]| -> Result<Vec<Process>, Error> {
        processes
            .iter()
            .filter_map(|process| process.image.as_ref().ok().map(|image| (process, image)))
            .filter_map(
                |(process, image)| match relative(image, request.root, request.base) {
                    Ok(Some(_)) => Some(Ok(process.clone())),
                    Ok(None) => None,
                    Err(error) => Some(Err(error)),
                },
            )
            .collect()
    };
    let before = root_list(before)?;
    let after = root_list(after)?;
    if before.is_empty()
        || !request.required.iter().all(|item| {
            before
                .iter()
                .filter(|process| process.name.eq_ignore_ascii_case(&item.name))
                .count()
                >= item.minimum
        })
    {
        return Ok(Check::new(
            "PROCESS_END_PROOF",
            Status::CouldNotJudge,
            "pre-end app-root scan did not name all required programs; empty after-list proves nothing",
        ));
    }
    Ok(Check::new(
        "PROCESS_END_EMPTY",
        if after.is_empty() {
            Status::Pass
        } else {
            Status::Finding
        },
        format!("{} processes remain below the same app root", after.len()),
    ))
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        mem::size_of,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, GetLastError,
            INVALID_HANDLE_VALUE, STILL_ACTIVE,
        },
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                GetExitCodeProcess, GetProcessTimes, OpenProcess,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
    };
    fn last() -> u32 {
        // SAFETY: Read this thread's last call error.
        unsafe { GetLastError() }
    }
    /// One row of a snapshot, or None for a process that has ended since the listing: its pid names no process any
    /// more, or an open handle keeps the object of a process whose exit code is no longer STILL_ACTIVE. An ended
    /// process is neither a live member nor a survivor, and the job lists only live ones. A process that ends with
    /// the code 259 stays a row, and other failed queries stay as unreadable evidence.
    pub fn query(pid: u32, parent: u32, name: String) -> Option<Process> {
        // SAFETY: Query only, never synchronization or process-ending rights.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        let (start, image) = if raw.is_null() {
            let number = last();
            if number == ERROR_INVALID_PARAMETER {
                return None;
            }
            let error = CallError {
                call: "OpenProcess",
                number,
            };
            (Err(error), Err(error))
        } else {
            // SAFETY: A successful OpenProcess transferred ownership.
            let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
            let mut code = 0_u32;
            // SAFETY: Query-only handle and a valid scalar out pointer.
            if unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut code) } != 0
                && code != STILL_ACTIVE as u32
            {
                return None;
            }
            let (mut creation, mut exit, mut kernel, mut user) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            // SAFETY: Query-only handle and valid scalar out pointers.
            let start = if unsafe {
                GetProcessTimes(
                    handle.as_raw_handle(),
                    &mut creation,
                    &mut exit,
                    &mut kernel,
                    &mut user,
                )
            } == 0
            {
                Err(CallError {
                    call: "GetProcessTimes",
                    number: last(),
                })
            } else {
                Ok((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
            };
            let mut path = vec![0_u16; 32768];
            let mut length = path.len() as u32;
            // SAFETY: Query-only handle, writable buffer and its capacity.
            let image = if unsafe {
                QueryFullProcessImageNameW(
                    handle.as_raw_handle(),
                    0,
                    path.as_mut_ptr(),
                    &mut length,
                )
            } == 0
            {
                Err(CallError {
                    call: "QueryFullProcessImageNameW",
                    number: last(),
                })
            } else {
                String::from_utf16(&path[..length as usize]).map_err(|_| CallError {
                    call: "QueryFullProcessImageNameW UTF-16",
                    number: 1113,
                })
            };
            (start, image)
        };
        Some(Process {
            pid,
            parent,
            start,
            name,
            image,
        })
    }
    pub fn snapshot() -> Result<Vec<Process>, Error> {
        // SAFETY: Process snapshot with no heap/module address argument.
        let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if raw == INVALID_HANDLE_VALUE {
            return Err(Error::os(
                "process snapshot",
                "CreateToolhelp32Snapshot",
                last(),
            ));
        }
        // SAFETY: The snapshot call transferred ownership of a new handle.
        let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: PROCESSENTRY32W is a plain record initialized by Windows.
        let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: Live snapshot and correctly sized record.
        let mut available = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
        let mut result = Vec::new();
        loop {
            if available == 0 {
                let number = last();
                if number == ERROR_NO_MORE_FILES {
                    break;
                }
                return Err(Error::os(
                    "process snapshot",
                    "Process32FirstW or Process32NextW",
                    number,
                ));
            }
            let length = entry
                .szExeFile
                .iter()
                .position(|value| *value == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
            if let Some(process) = query(entry.th32ProcessID, entry.th32ParentProcessID, name) {
                result.push(process);
            }
            // SAFETY: Live snapshot and correctly sized record reused for the next row.
            available = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
        }
        Ok(result)
    }
    pub fn scan_until_empty(
        root: &str,
        base: &str,
        required: &[Required],
        wait: &utai_harness::Deadline,
    ) -> Result<Vec<Process>, Error> {
        loop {
            let processes = snapshot()?;
            let mut rows = Vec::new();
            for process in processes {
                if process
                    .image
                    .as_ref()
                    .ok()
                    .map(|image| relative(image, root, base))
                    .transpose()?
                    .flatten()
                    .is_some()
                    || (process.image.is_err() && ours(&process, required))
                {
                    rows.push(process);
                }
            }
            if rows.is_empty() || wait.remaining().is_zero() {
                return Ok(rows);
            }
            std::thread::sleep(wait.remaining().min(std::time::Duration::from_millis(100)));
        }
    }
}
#[cfg(windows)]
pub use windows::{query, scan_until_empty, snapshot};
