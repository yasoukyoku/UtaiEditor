// SPDX-License-Identifier: GPL-3.0-or-later
//! The renderer of a popped-out window crashes: the engine writes its dump, the window comes back, the others go on.
use crate::{
    Check, Error, Status, app_judge,
    dump::{self, Dump},
    engine, page_links,
    processes::{self, Identity},
    readings,
    stacked::{self, Reading, WindowResult},
};
use serde_json::json;
use std::{
    io,
    path::{Path, PathBuf},
};
use utai_harness::{finding::Finding, logs::Line};

/// The windows of the case, in the order in which they are opened.
pub const WINDOWS: [&str; 3] = ["main", "w2", "w3"];

/// What the kit read of a dump that was not there before the crash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Complete(Dump),
    /// Its writer had not finished it when the wait ended.
    Unfinished,
    /// Why it could not be read.
    Unreadable(String),
}
/// A new `*.dmp`, or a folder in which one may lie and that could not be read.
#[derive(Clone, Debug)]
pub struct NewDump {
    pub path: PathBuf,
    pub bytes: u64,
    pub content: Content,
}
impl NewDump {
    fn unreadable(path: PathBuf, error: &io::Error) -> Self {
        Self {
            path,
            bytes: 0,
            content: Content::Unreadable(format!("OS {}", error.raw_os_error().unwrap_or(0))),
        }
    }
}

/// What the case saw, step by step; a step that was not reached is `None` or empty.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    /// Each window before the crash (`stacked::read_windows`).
    pub before: Vec<WindowResult>,
    /// The number of loss lines before the crash.
    pub baseline: usize,
    /// The pid of the renderer that was to crash.
    pub pid: u32,
    /// The id of the kit's thread in it, or why there is none.
    pub thread: Option<Result<u32, String>>,
    /// Whether the renderer had ended when the wait for loss line and dump was over.
    pub ended: Option<bool>,
    pub dumps: Vec<NewDump>,
    /// Each window after the crash.
    pub after: Vec<WindowResult>,
    /// The driver's window handles before and after, each list sorted.
    pub handles: Option<[Vec<String>; 2]>,
}
impl Evidence {
    /// The dump of the crash that the kit made: of that process and with the kit's thread as the crashed one.
    pub fn own_dump(&self) -> Option<&NewDump> {
        let Some(Ok(thread)) = &self.thread else {
            return None;
        };
        self.dumps.iter().find(|new| {
            matches!(&new.content, Content::Complete(dump) if dump.pid == Some(self.pid) && dump.thread == *thread)
        })
    }
}

/// The windows that the loss lines since the crash name, each once, in the order of the log. Without a crash there is
/// none: a renderer that ended by itself is not the case's own loss.
pub fn lost(lines: &[Line], evidence: &Evidence) -> Vec<String> {
    let mut windows = Vec::new();
    if !matches!(evidence.thread, Some(Ok(_))) {
        return windows;
    }
    for window in stacked::logged(&stacked::new_losses(lines, evidence.baseline)).0 {
        if !windows.contains(&window) {
            windows.push(window);
        }
    }
    windows
}
/// The window that the case is about: the last one opened of those that lost their page.
pub fn hit(lost: &[String]) -> Option<&'static str> {
    WINDOWS
        .into_iter()
        .rev()
        .find(|id| lost.iter().any(|window| window == id))
}

/// The folder in which the engine is to put its dumps: `below` the one that the shell reported in its last pin check.
pub fn dump_folder(lines: &[Line], below: &str) -> Option<String> {
    let reported = lines
        .iter()
        .rfind(|line| line.value["evt"] == "shell.pinCheck")?
        .value["f"]["crashDumpFolder"]
        .as_str()?;
    Some(if below.is_empty() {
        reported.into()
    } else {
        format!("{reported}/{below}")
    })
}
/// Whether the file lies in the folder itself, not in one below it.
fn lies_in(file: &Path, folder: &str, root: &str) -> bool {
    processes::relative(&file.to_string_lossy(), folder, root)
        .ok()
        .flatten()
        .is_some_and(|rest| !rest.contains('\\'))
}

fn of<'a>(id: &str, windows: &'a [WindowResult]) -> Option<&'a WindowResult> {
    windows.iter().find(|window| window.id == id)
}
enum Page {
    /// The clock from before the crash: the same document.
    Old,
    New,
    /// The driver read the window and got no page of it.
    Nothing,
    /// No read of the window was begun after the crash, or it gave no clock before it.
    NotRead,
}
fn page(id: &str, evidence: &Evidence) -> Page {
    let (Some(before), Some(after)) = (of(id, &evidence.before), of(id, &evidence.after)) else {
        return Page::NotRead;
    };
    let old = before.read_sync.as_deref();
    if old.is_none() {
        return Page::NotRead;
    }
    match after.reading {
        Reading::Read if after.read_sync.as_deref() == old => Page::Old,
        Reading::Read => Page::New,
        _ if after.attempts == 0 => Page::NotRead,
        // After a loss line the reads go on until the clock differs, so an old one stays the last answer.
        _ if after.last["text"].as_str() == old => Page::Old,
        _ => Page::Nothing,
    }
}
fn window(id: &str, windows: &[WindowResult]) -> Option<readings::Window> {
    let read = of(id, windows).filter(|window| window.reading == Reading::Read)?;
    readings::window(read.last["text"].as_str()?).ok()
}

/// The case's own checks, from what it saw and from the final logs; `folder` is the one of `dump_folder`.
pub fn judge(evidence: &Evidence, lines: &[Line], folder: Option<&str>, root: &str) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut add = |code: &'static str, status: Status, window: Option<&str>, detail: String| {
        let detail = match window {
            Some(id) => format!("{id}: {detail}"),
            None => detail,
        };
        let mut check = Check::new(code, status, detail);
        check.numbers = json!({"window":window});
        checks.push(check);
    };
    let lost = lost(lines, evidence);
    let hit = hit(&lost);
    let ended = match evidence.ended {
        Some(true) => "the target ended",
        Some(false) => "the target still runs",
        None => "whether the target ended is not known",
    };
    let problem = match (&evidence.thread, hit) {
        (None, _) => Some("the case stopped before the crash".into()),
        (Some(Err(error)), _) => Some(format!("no thread in the target: {error}")),
        (_, Some("main")) => Some("the target served main, not a popped-out window".into()),
        (_, None) => Some(format!("no new loss line names a window; {ended}")),
        _ => None,
    };
    let status = if problem.is_none() {
        Status::Pass
    } else {
        Status::CouldNotJudge
    };
    let detail = problem.unwrap_or_else(|| "a popped-out window was hit".into());
    add(
        "CRASH_TARGET",
        status,
        hit,
        format!("{detail}; lost {lost:?}"),
    );
    if !matches!(evidence.thread, Some(Ok(_))) {
        return checks;
    }

    let unreadable = evidence.dumps.iter().find_map(|new| match &new.content {
        Content::Unreadable(error) => Some(error),
        _ => None,
    });
    let unfinished = evidence
        .dumps
        .iter()
        .any(|new| new.content == Content::Unfinished);
    let (status, detail) = match (evidence.own_dump(), folder) {
        (Some(_), None) => (
            Status::CouldNotJudge,
            "the shell reported no crash folder".into(),
        ),
        (Some(own), Some(folder)) if lies_in(&own.path, folder, root) => (
            Status::Pass,
            "the engine's dump of this crash lies in its folder".into(),
        ),
        (Some(_), Some(_)) => (
            Status::Finding,
            "the engine's dump of this crash lies in another folder".into(),
        ),
        // The wait was not over: the dump may still have come.
        (None, _) if evidence.ended.is_none() => (
            Status::CouldNotJudge,
            format!("no dump of this crash; {ended}"),
        ),
        (None, _) => match unreadable {
            Some(error) => (
                Status::CouldNotJudge,
                format!("no dump of this crash, and one could not be read: {error}"),
            ),
            None if unfinished => (
                Status::Finding,
                format!("a new dump is not finished; {ended}"),
            ),
            None => (Status::Finding, format!("no dump of this crash; {ended}")),
        },
    };
    add("CRASH_DUMP", status, hit, detail);

    for id in WINDOWS {
        let page = page(id, evidence);
        if hit == Some(id) {
            let replaced = lines.iter().any(|line| {
                line.value["evt"] == "page.replaced" && line.value["f"]["view"] == format!("{id}:1")
            });
            let (status, detail) = match page {
                Page::New if replaced => (Status::Pass, "a new page after the crash"),
                Page::New => (
                    Status::Finding,
                    "a new page, but the shell logged no end of the old one",
                ),
                Page::Old => (Status::Finding, "still the clock from before the crash"),
                Page::Nothing => (Status::Finding, "no page after the crash"),
                Page::NotRead => (Status::CouldNotJudge, "not read before and after the crash"),
            };
            add("CRASH_BACK", status, Some(id), detail.into());
            continue;
        }
        let (status, detail) = match page {
            _ if lost.iter().any(|window| window == id) => {
                (Status::Finding, "lost its page with the same renderer")
            }
            Page::Old => (Status::Pass, "the page from before the crash"),
            Page::New => (Status::Finding, "another page than before the crash"),
            Page::Nothing => (Status::Finding, "no page after the crash"),
            Page::NotRead => (Status::CouldNotJudge, "not read before and after the crash"),
        };
        add("CRASH_OTHERS", status, Some(id), detail.into());
    }
    if let Some(id) = hit {
        let read = [&evidence.before, &evidence.after].map(|windows| window(id, windows));
        checks.push(match (&evidence.handles, read) {
            (Some([before, after]), [Some(old), Some(new)]) => {
                app_judge::window_handle(before, after, &old, &new)
            }
            _ => Check::new(
                "ENGINE_WINDOW_HANDLE",
                Status::CouldNotJudge,
                "the handles or the hit window were not read before and after the crash",
            ),
        });
    }
    checks
}

/// What the log says beside the case's own losses: each lost window may have one loss line and one ended page.
pub fn log_findings(lines: &[Line], lost: &[String], ending: i64) -> Result<Vec<Finding>, Error> {
    let own: Vec<&str> = lost.iter().map(String::as_str).collect();
    let expected: Vec<_> = own
        .iter()
        .map(|id| page_links::PageExpected::new(id, 1, 1, &[]))
        .collect();
    let mut findings = page_links::read(lines, &expected)?.findings;
    findings.extend(app_judge::events(
        &stacked::without_own_losses(lines, &own),
        ending,
    ));
    Ok(findings)
}

/// Crashes exactly this process: a new thread in it runs ntdll's `strlen` on address 8, which nobody can read. Gives
/// the thread's id, which the engine's dump names as the crashed one.
///
/// ntdll lies at the same address in every process of one start of Windows. A thread at an address without code does
/// not serve: Control Flow Guard checks its start address first and ends a renderer of either engine with the fast-fail
/// 0xC0000409, which leaves no dump (measured on Windows 11 build 26300 and Windows 10 build 19045).
pub fn crash(target: Identity) -> Result<u32, Error> {
    use std::{
        ffi::c_void,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::{
        Win32::{
            Foundation::GetLastError,
            System::{
                LibraryLoader::{GetModuleHandleW, GetProcAddress},
                Threading::{
                    CreateRemoteThread, OpenProcess, PROCESS_CREATE_THREAD,
                    PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ,
                    PROCESS_VM_WRITE,
                },
            },
        },
        core::{s, w},
    };
    let failed = |call: &'static str| {
        // SAFETY: Read the immediately preceding error on this thread.
        Error::os("renderer crash", call, unsafe { GetLastError() })
    };
    // SAFETY: Null-terminated constants; ntdll is loaded in every process, and without it the second call fails.
    let Some(strlen) = (unsafe { GetProcAddress(GetModuleHandleW(w!("ntdll.dll")), s!("strlen")) })
    else {
        return Err(failed("GetProcAddress"));
    };
    // SAFETY: Asks for the rights that Microsoft documents for the last call below, and for no other.
    let raw = unsafe {
        OpenProcess(
            PROCESS_CREATE_THREAD
                | PROCESS_QUERY_INFORMATION
                | PROCESS_VM_OPERATION
                | PROCESS_VM_READ
                | PROCESS_VM_WRITE,
            0,
            target.pid,
        )
    };
    if raw.is_null() {
        return Err(failed("OpenProcess"));
    }
    // SAFETY: Successful OpenProcess transferred a new owned handle.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    engine::same_start(&process, target.start)?;
    let mut id = 0;
    // SAFETY: The handle is the process just compared, and the id is a valid out pointer. Neither the function nor the
    // parameter is used in this process: both are for the thread in the other one.
    let raw = unsafe {
        CreateRemoteThread(
            process.as_raw_handle(),
            ptr::null(),
            0,
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(*mut c_void) -> u32,
            >(strlen)),
            ptr::without_provenance(8),
            0,
            &mut id,
        )
    };
    if raw.is_null() {
        return Err(failed("CreateRemoteThread"));
    }
    // SAFETY: Successful CreateRemoteThread transferred a new owned handle, which is closed here.
    drop(unsafe { OwnedHandle::from_raw_handle(raw) });
    Ok(id)
}

/// Every `*.dmp` below the folder, and an entry for each folder that could not be read.
pub fn dump_files(folder: &Path) -> (Vec<PathBuf>, Vec<NewDump>) {
    let (mut files, mut problems) = (Vec::new(), Vec::new());
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match std::fs::read_dir(&folder)
            .and_then(|entries| entries.collect::<io::Result<Vec<_>>>())
        {
            Ok(entries) => entries,
            // The engine may remove a folder of its profile while it runs.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                problems.push(NewDump::unreadable(folder, &error));
                continue;
            }
        };
        for entry in entries {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(path);
            } else if path
                .extension()
                .is_some_and(|end| end.eq_ignore_ascii_case("dmp"))
            {
                files.push(path);
            }
        }
    }
    (files, problems)
}
/// The size of a dump and what it says. The engine may still write it, so an unfinished one is read no further than its
/// signature; nothing of the file but `dump::facts` leaves this function.
fn read_dump(path: &Path) -> io::Result<(u64, Content)> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut data = Vec::new();
    file.by_ref().take(4).read_to_end(&mut data)?;
    if dump::facts(&data) != Ok(None) {
        file.read_to_end(&mut data)?;
    }
    let content = match dump::facts(&data) {
        Ok(Some(facts)) => Content::Complete(facts),
        Ok(None) => Content::Unfinished,
        Err(error) => Content::Unreadable(error.into()),
    };
    Ok((file.metadata()?.len(), content))
}
/// What every `*.dmp` below the folder says that is not in `known`.
pub fn new_dumps(folder: &Path, known: &[PathBuf]) -> Vec<NewDump> {
    let (files, mut found) = dump_files(folder);
    for path in files.into_iter().filter(|path| !known.contains(path)) {
        found.push(match read_dump(&path) {
            Ok((bytes, content)) => NewDump {
                path,
                bytes,
                content,
            },
            Err(error) => NewDump::unreadable(path, &error),
        });
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}
