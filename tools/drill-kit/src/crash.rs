// SPDX-License-Identifier: GPL-3.0-or-later
//! The renderer of a popped-out window crashes: the engine writes its dump, the window comes back, the others go on.
use crate::{
    Check, Error, Status, app_judge,
    application::{self, Page as _, RealPage, retain},
    desktop::Desktop,
    dump::{self, Dump},
    engine, held, page_links,
    processes::{self, Identity, Required},
    readings,
    shell_layout::Layout,
    stacked::{self, Reading, WindowResult},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use utai_harness::{
    Deadline, audit,
    client::Client,
    finding::Finding,
    logs::Line,
    members::HeldMembers,
    plan::Program,
    run::{PreparedRun, RunFolder},
    smoke,
};
use utai_ipc::pipe::PipeSuffix;
use utai_protocol::{
    methods::{DiagJobMembersMethod, TransportStateChangedMethod},
    types::{Empty, TransportState},
};

/// The windows of the case, in the order in which they are opened.
pub const WINDOWS: [&str; 3] = ["main", "w2", "w3"];
/// The wait for the new loss line and the finished dump together. In every measured crash of either engine both were
/// there within half a second.
const CRASH_WAIT: Duration = Duration::from_secs(15);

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
    /// What the result keeps of a dump; `place` is its folder below the app root.
    pub fn json(&self, root: &str) -> Value {
        let (dump, problem) = match &self.content {
            Content::Complete(dump) => (Some(dump), None),
            Content::Unfinished => (None, Some("not finished")),
            Content::Unreadable(error) => (None, Some(error.as_str())),
        };
        let place = self.path.parent().and_then(|folder| {
            processes::relative(&folder.to_string_lossy(), root, root)
                .ok()
                .flatten()
        });
        json!({"name":self.path.file_name().map(|name|name.to_string_lossy()),"place":place,"size":self.bytes,"pid":dump.and_then(|dump|dump.pid),"thread":dump.and_then(|dump|dump.thread),"code":dump.and_then(|dump|dump.code).map(|code|format!("0x{code:08X}")),"problem":problem})
    }
}

/// What the case saw, step by step; a step that was not reached is `None` or empty.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    /// Each window before the crash (`stacked::read_windows`).
    pub before: Vec<WindowResult>,
    /// The number of loss lines before the crash.
    pub baseline: usize,
    /// The pid of the renderer that was to crash; 0 if there was none.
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
            matches!(&new.content, Content::Complete(dump) if dump.pid == Some(self.pid) && dump.thread == Some(*thread))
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
        Content::Unreadable(error) => Some(error.as_str()),
        // The engine writes a dump only for an exception.
        Content::Complete(dump) if dump.thread.is_none() => Some("no exception stream"),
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

/// Opens w2 and w3, crashes the renderer that serves w3 and judges what comes back.
pub fn run(root: &Path, layout: &Layout) -> utai_harness::Result<application::Outcome> {
    held::keep_evidence(
        root,
        layout,
        ("crash", "renderer crash case"),
        json!({"case":"renderer-crash"}),
        |started, media| run_inner(root, layout, started, media),
    )
}

/// The driver's handle of each window, by the id that the window itself shows.
fn window_handles(
    page: &mut RealPage,
    shell: u32,
    count: usize,
    wait: &Deadline,
) -> utai_harness::Result<BTreeMap<String, String>> {
    let mut handles = BTreeMap::new();
    for handle in page.windows(shell, count, wait)? {
        let window = readings::window(&page.read(&handle, "window", wait)?)
            .map_err(|error| wait.fail(error.to_string()))?;
        handles.insert(window.id, handle);
    }
    Ok(handles)
}

/// The engine's processes of one type below the shell, the newest last. The browser process has no type.
pub(crate) fn engine_processes(
    root: &str,
    shell: Identity,
    required: &[Required],
    image: &str,
    wanted: Option<&str>,
) -> Result<Vec<Identity>, Error> {
    let before = processes::snapshot()?;
    let after = processes::snapshot()?;
    let mut found = Vec::new();
    for process in processes::lists(&before, &after, root, root, shell, required)?.tree {
        if !process.name.eq_ignore_ascii_case(image) {
            continue;
        }
        let start = process
            .start
            .map_err(|error| Error::os("engine process list", error.call, error.number))?;
        if engine::process_type(process.pid, start)?.as_deref() == wanted {
            found.push(Identity {
                pid: process.pid,
                start,
            });
        }
    }
    found.sort_by_key(|process| process.start);
    Ok(found)
}

fn run_inner(
    root: &Path,
    layout: &Layout,
    did_start: &mut bool,
    media_out: &mut Option<PathBuf>,
) -> utai_harness::Result<application::Outcome> {
    let overall = Deadline::after(
        "renderer crash case",
        "the crashed window back and the dump of the crash",
        Duration::from_secs(240),
    );
    let started = Instant::now();
    let root =
        fs::canonicalize(root).map_err(|error| overall.os("GetFullPathNameW app root", error))?;
    let root_text = root
        .to_str()
        .ok_or_else(|| overall.fail("UTF-8 app root required"))?;
    let folder = RunFolder::assembled(&root, &overall)?;
    let media = folder.media.clone();
    *media_out = Some(media.clone());
    let run = folder.run.as_str().to_string();
    let programs = root.join("app").join(env!("CARGO_PKG_VERSION"));
    let description = &layout.description;
    let engine = description
        .engine
        .as_ref()
        .ok_or_else(|| overall.fail("shell engine missing"))?;
    let required = application::required_programs(description);
    for process in processes::snapshot().map_err(|error| overall.fail(error.to_string()))? {
        if process.image.as_ref().is_ok_and(|image| {
            processes::relative(image, root_text, root_text)
                .ok()
                .flatten()
                .is_some()
        }) {
            return Err(overall.fail("app root contains a process before the crash case"));
        }
    }
    let mut desktop = Desktop::create(&run).map_err(|error| overall.fail(error.to_string()))?;
    let mut core = Program::new(programs.join("utai-core.exe"), "core", "core");
    core.ready_event = Some("core.started".into());
    let mut audio = Program::new(programs.join("audio.exe"), "audio", "audio");
    audio.ready_event = Some("audio.started".into());
    audio.args = vec!["--output".into(), "null".into()];
    let mut shell = Program::new(layout.exe_path(&root), "shell", "shell");
    shell.args = layout.args.clone();
    shell.stdout = layout.stdout;
    shell.connects = false;
    shell.start_event = "shell.policies".into();
    shell.ready_event = Some("core.connected".into());
    shell.ready_timeout_ms = 45_000;
    let prepared = PreparedRun::new(
        folder,
        &root.join("UtaiEditor.exe"),
        vec![core, audio, shell],
        true,
        overall.clone(),
    )?;
    let mut app = prepared.start_with(|start| {
        Ok(crate::launch::prepared(start, Some(&desktop.hidden_name), &overall)?.process)
    })?;
    *did_start = true;
    let mut page = RealPage::default();
    // Both connections stay until the guardian has ended, so that no log tells of a lost client.
    let mut guardian = None::<Client>;
    let mut core = None::<Client>;
    let mut shell = None::<Identity>;
    let mut held_sets = Vec::new();
    let mut evidence = Evidence::default();
    let mut renderer_count = None;
    let mut checks = Vec::new();
    let mut findings = Vec::new();
    let mut not_asked = vec![
        "sound: null output",
        "byte budget: no tap played",
        "final link counts: the guardian is ended by force",
        "job limit flags: the kit holds no job handle",
    ];
    let mut asked_playing = false;
    let steps = catch_unwind(AssertUnwindSafe(|| -> utai_harness::Result<()> {
        let guardian = guardian.insert(Client::connect(
            &app.folder.run,
            PipeSuffix::Guardian,
            "guardian",
            &overall,
        )?);
        let core = core.insert(Client::connect(
            &app.folder.run,
            PipeSuffix::Core,
            "core",
            &overall,
        )?);
        smoke::wait_engine_running(core, &overall)?;
        let shell = *shell.insert(application::identity(&app, "shell", &overall)?);
        let main = page
            .attach(&media, shell.pid, Some(&desktop.hidden_name), &overall)?
            .first()
            .ok_or_else(|| overall.fail("main handle missing"))?
            .clone();
        // A measured clock shows that a window has its renderer, so the renderer of the next window is newer.
        let ready = |page: &mut RealPage, window: &str| {
            let wait = overall.capped(
                "window ready",
                "measured page clock",
                Duration::from_secs(30),
            );
            held::clock(page, window, &wait)
        };
        ready(&mut page, &main)?;
        let mut handles = BTreeMap::new();
        for (count, id) in [(2, "w2"), (3, "w3")] {
            page.press(&main, "open-window", core, &overall)?;
            app.wait_event(
                "shell",
                "window.opened",
                |line| line["f"]["window"] == id,
                &overall,
            )?;
            handles = window_handles(&mut page, shell.pid, count, &overall)?;
            let window = handles
                .get(id)
                .ok_or_else(|| overall.fail(format!("{id} handle missing")))?;
            ready(&mut page, window)?;
        }
        checks.push(app_judge::page_windows(&handles.keys().cloned().collect()));
        let windows = WINDOWS
            .iter()
            .map(|id| Some((*id, handles.get(*id)?.as_str())))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| overall.fail("a window handle is missing"))?;
        let margin = page.answer_margin();
        let mut read = |handle: &str, control: &str| {
            stacked::read_in_time(&overall, margin, || {
                let result = page.request_read(handle, control, stacked::READ_LIMIT, &overall);
                stacked::Reply::of(result, page.lost())
            })
        };
        let reads = stacked::read_windows(&windows, &[], stacked::READ_WINDOW, &mut read);
        evidence.before = reads.windows;
        if let Some(error) = reads.error {
            return Err(error);
        }
        if evidence
            .before
            .iter()
            .any(|window| window.reading != Reading::Read)
        {
            return Ok(());
        }

        held_sets.push(HeldMembers::capture(
            guardian,
            &application::expected_members(description, engine.floor),
            &overall.capped(
                "members",
                "complete stable members",
                Duration::from_secs(10),
            ),
        )?);
        let kind = Some("renderer");
        let aimed = engine_processes(root_text, shell, &required, engine.image, kind)
            .map_err(|error| error.to_string())
            .and_then(|renderers| {
                renderer_count = Some(renderers.len());
                let newest = *renderers.last().ok_or("no renderer below the shell")?;
                let member = held_sets[0]
                    .members
                    .iter()
                    .find(|member| {
                        member.pid == newest.pid && member.start == newest.start.to_string()
                    })
                    .ok_or("the newest renderer is not in the job")?;
                Ok((newest, member))
            });
        let (target, member) = match aimed {
            Ok(aimed) => aimed,
            Err(error) => {
                evidence.thread = Some(Err(error));
                return Ok(());
            }
        };
        evidence.pid = target.pid;
        evidence.baseline = stacked::renderer_losses(&app.logs("shell", &overall)?).len();
        // The profiles of the engine, where an earlier run may have left dumps.
        let profiles = root.join("webview");
        let known = dump_files(&profiles).0;
        evidence.thread = Some(crash(target).map_err(|error| error.to_string()));
        if matches!(evidence.thread, Some(Err(_))) {
            return Ok(());
        }
        let wait = overall.capped(
            "renderer crash",
            "a new loss line and the finished dump",
            CRASH_WAIT,
        );
        loop {
            evidence.dumps = new_dumps(&profiles, &known);
            let lost = lost(&app.logs("shell", &overall)?, &evidence);
            if (!lost.is_empty() && evidence.own_dump().is_some()) || wait.remaining().is_zero() {
                break;
            }
            let _ = wait.pause();
        }
        evidence.ended = Some(member.ended(&overall)?);

        // Only a window that lost its page must show another clock.
        let lost = lost(&app.logs("shell", &overall)?, &evidence);
        let earlier: Vec<_> = evidence
            .before
            .iter()
            .filter(|window| lost.contains(&window.id))
            .cloned()
            .collect();
        let reads = stacked::read_windows(&windows, &earlier, stacked::READ_WINDOW, &mut read);
        evidence.after = reads.windows;
        if let Some(error) = reads.error {
            return Err(error);
        }
        let mut both = [
            handles.values().cloned().collect(),
            page.windows(shell.pid, WINDOWS.len(), &overall)?,
        ];
        both.iter_mut().for_each(|list: &mut Vec<_>| list.sort());
        evidence.handles = Some(both);

        // Nobody pressed Play before, so a window that shows it now hears from core after the crash.
        let readable: Vec<_> = windows
            .iter()
            .filter(|(id, _)| {
                of(id, &evidence.after).is_some_and(|window| window.reading == Reading::Read)
            })
            .collect();
        let hit = hit(&lost);
        let pressed = readable
            .iter()
            .find(|(id, _)| Some(*id) == hit)
            .map_or(main.as_str(), |(_, handle)| handle);
        page.press(pressed, "play", core, &overall)?;
        let playing = overall.capped(
            "play after the crash",
            "playing notice",
            Duration::from_secs(15),
        );
        loop {
            let notice = core.notice::<TransportStateChangedMethod>(&playing)?;
            if notice.value.state == TransportState::Playing {
                break;
            }
        }
        asked_playing = true;
        for (id, handle) in readable {
            let mut check = application::poll_reading(
                &mut page,
                handle,
                "transport",
                "ENGINE_PAGE_PLAYING",
                application::is_playing,
                &overall,
            )
            .unwrap_or_else(|error| {
                Check::new("ENGINE_PAGE_PLAYING", Status::Finding, error.to_string())
            });
            check.detail = format!("{id}: {}", check.detail);
            check.numbers["window"] = json!(id);
            checks.push(check);
        }
        Ok(())
    }));
    keep_failure(steps, &mut findings);
    if !asked_playing {
        not_asked.push("page readings after Play: the case stopped before core played");
    }

    let guardian_identity = retain(
        app.guardian
            .process()
            .creation_time(&overall)
            .and_then(|start| {
                Ok(Identity {
                    pid: app.guardian.process().pid,
                    start: start
                        .parse()
                        .map_err(|_| overall.fail("guardian creation time invalid"))?,
                })
            }),
        "PROCESS_IDENTITY",
        &mut findings,
    );
    let request = |guardian, shell, engine_minimum| processes::Request {
        root: root_text,
        base: root_text,
        guardian,
        shell,
        required: &required,
        engine: engine.image,
        engine_minimum,
    };
    if let (Some(guardian), Some(shell), Some(identity)) =
        (guardian.as_mut(), shell, guardian_identity)
    {
        let contained = catch_unwind(AssertUnwindSafe(|| -> utai_harness::Result<()> {
            let failed = |error: Error| overall.fail(error.to_string());
            let before = processes::snapshot().map_err(failed)?;
            let answer = guardian
                .call::<DiagJobMembersMethod>(&Empty {}, &overall)?
                .value;
            let after = processes::snapshot().map_err(failed)?;
            checks.extend(
                processes::judge(
                    &before,
                    &after,
                    &processes::Answer::from_protocol(&answer).map_err(failed)?,
                    &request(identity, shell, engine.floor),
                )
                .map_err(failed)?,
            );
            let lists = processes::lists(&before, &after, root_text, root_text, shell, &required)
                .map_err(failed)?;
            let rows = |processes: &[processes::Process]| -> Vec<_> {
                processes
                    .iter()
                    .map(|process| application::process_json(process, root_text))
                    .collect()
            };
            application::save(
                &media,
                "processes.json",
                &json!({"before":rows(&before),"after":rows(&after),"root":rows(&lists.root),"tree":rows(&lists.tree),"job":answer}),
                &overall,
            )?;
            held_sets.push(HeldMembers::capture(
                guardian,
                &application::expected_members(description, engine.floor),
                &overall.capped(
                    "members after the crash",
                    "complete stable members",
                    Duration::from_secs(10),
                ),
            )?);
            Ok(())
        }));
        keep_failure(contained, &mut findings);
    } else {
        not_asked.push("process containment: no guardian connection or process identity");
    }

    let cleanup = Deadline::after(
        "renderer crash cleanup",
        "held processes and final evidence",
        Duration::from_secs(20),
    );
    let pre_end = retain(
        processes::snapshot().map_err(|error| cleanup.fail(error.to_string())),
        "PROCESS_SNAPSHOT",
        &mut findings,
    );
    let ending = application::epoch_ms();
    retain(app.end(&cleanup), "GUARDIAN_END", &mut findings);
    // The step that lost the driver has reported it.
    let lost_driver = page.lost();
    let finished = page.finish(&cleanup);
    if !lost_driver {
        retain(finished, "DRIVER_END", &mut findings);
    }
    for held in &held_sets {
        if let Some(survivors) = retain(
            held.wait_ended(&HeldMembers::after_guardian_deadline(&cleanup)),
            "MEMBER_WAIT",
            &mut findings,
        ) {
            findings.extend(smoke::survivor_findings(
                &survivors
                    .iter()
                    .map(|member| member.identity())
                    .collect::<Vec<_>>(),
            ));
        }
    }
    let scanned = retain(
        processes::scan_until_empty(
            root_text,
            root_text,
            &required,
            &Deadline::after(
                "renderer crash root scan",
                "no remaining process",
                Duration::from_secs(10),
            ),
        )
        .map_err(|error| cleanup.fail(error.to_string())),
        "PROCESS_SCAN",
        &mut findings,
    );
    if let (Some(pre_end), Some(remaining), Some(identity)) =
        (&pre_end, &scanned, guardian_identity)
    {
        let shell = shell.unwrap_or(Identity { pid: 0, start: 0 });
        checks.extend(retain(
            processes::judge_end(pre_end, remaining, &request(identity, shell, 0))
                .map_err(|error| cleanup.fail(error.to_string())),
            "PROCESS_END_JUDGEMENT",
            &mut findings,
        ));
    }

    if let Some((logs, streams)) = retain(
        engine::process_output(&root, &app, &cleanup),
        "LOG_AUDIT",
        &mut findings,
    ) {
        findings.extend(audit::check(&logs, &streams));
    }
    let mut versions = Vec::new();
    let mut lost_windows = Vec::new();
    let mut losses = Vec::new();
    if let Some(lines) = retain(app.all_logs(&cleanup), "FINAL_LOGS", &mut findings) {
        let folder = dump_folder(&lines, engine.dumps);
        checks.extend(judge(&evidence, &lines, folder.as_deref(), root_text));
        checks.push(app_judge::ordinary_audio(&lines));
        checks.push(app_judge::startup(&lines, &["core", "audio", "shell"]));
        let (pins, pinned) =
            app_judge::engine_checks(&lines, root_text, env!("CARGO_PKG_VERSION"), &engine.pins);
        checks.extend(pins);
        versions = pinned;
        lost_windows = lost(&lines, &evidence);
        losses = stacked::new_losses(&lines, evidence.baseline)
            .iter()
            .map(|line| {
                let fields = &line.value["f"];
                json!({"windowId":fields["windowId"],"reason":fields["reason"],"exitCode":fields["exitCode"],"action":fields["action"]})
            })
            .collect();
        let logged = retain(
            log_findings(&lines, &lost_windows, ending)
                .map_err(|error| cleanup.fail(error.to_string())),
            "LINK_JUDGEMENT",
            &mut findings,
        );
        findings.extend(logged.into_iter().flatten());
    } else {
        not_asked.push("the crash and its log lines: the final logs could not be read");
    }
    // Before the result is written, so that it holds a failure to close the desktop.
    retain(
        desktop
            .close()
            .map_err(|error| cleanup.fail(error.to_string())),
        "DESKTOP_CLOSE",
        &mut findings,
    );
    findings.extend(
        checks
            .iter()
            .filter(|check| check.status == Status::Finding)
            .map(|check| Finding::new(check.code, &check.detail)),
    );
    let mut exit_code = if findings.is_empty() {
        stacked::round_exit(&checks)
    } else {
        1
    };
    let root_empty = scanned.as_ref().is_some_and(Vec::is_empty);
    let survivors: Vec<_> = scanned
        .iter()
        .flatten()
        .map(|process| application::process_json(process, root_text))
        .collect();
    let windows =
        |windows: &[WindowResult]| -> Vec<_> { windows.iter().map(WindowResult::json).collect() };
    let mut result = json!({"runId":run,"case":"renderer-crash","exitCode":exit_code,"checks":checks.iter().map(check_json).collect::<Vec<_>>(),"findings":findings.iter().map(Finding::json).collect::<Vec<_>>(),"notAsked":not_asked,"renderers":{"rendererCount":renderer_count,"windowCount":WINDOWS.len(),"lostTogether":lost_windows},"crash":{"pid":(evidence.pid!=0).then_some(evidence.pid),"thread":evidence.thread.as_ref().and_then(|thread|thread.as_ref().ok()),"ended":evidence.ended},"losses":losses,"dumps":evidence.dumps.iter().map(|dump|dump.json(root_text)).collect::<Vec<_>>(),"before":windows(&evidence.before),"windows":windows(&evidence.after),"seconds":{"case":started.elapsed().as_secs_f64()},"pinVersions":versions,"survivors":survivors});
    app_judge::record_shell(&mut result, description.name);
    if let Err(error) = application::save(&media, "result.json", &result, &cleanup) {
        // The outcome keeps the failure; the file gets one more try.
        findings.push(Finding::new("RESULT_WRITE", error.to_string()));
        exit_code = 1;
        result["exitCode"] = json!(exit_code);
        result["findings"] = json!(findings.iter().map(Finding::json).collect::<Vec<_>>());
        let _ = fs::write(media.join("result.json"), result.to_string());
    }
    Ok(application::Outcome {
        exit_code,
        result,
        media,
        root_empty,
    })
}

/// A step that failed or panicked is a finding; what the steps before it saw is judged all the same.
fn keep_failure(steps: std::thread::Result<utai_harness::Result<()>>, findings: &mut Vec<Finding>) {
    match steps {
        Ok(Ok(())) => {}
        Ok(Err(error)) => findings.push(Finding::new("STEP_FAILED", error.to_string())),
        Err(_) => findings.push(Finding::new("STEP_PANIC", "renderer crash case panicked")),
    }
}

/// One check of the result; a check of one window says so in `where`, which `slice-e2e` prints.
pub fn check_json(check: &Check) -> Value {
    let mut value = application::check_json(check);
    value["where"] = check.numbers["window"].clone();
    value
}
