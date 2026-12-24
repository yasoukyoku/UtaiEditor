// SPDX-License-Identifier: GPL-3.0-or-later
//! Engine-loss decisions and query-only process command-line collection.
use crate::{
    Check, Error, Status, application::BrowserRule, processes::Identity, shell_layout::Layout,
};
use utai_harness::{audit, logs::Line, verdict};

pub fn command_type(command: &str) -> Option<String> {
    command
        .split_ascii_whitespace()
        .map(|part| part.trim_matches('"'))
        .find_map(|part| part.strip_prefix("--type="))
        .map(|kind| {
            if matches!(
                kind,
                "renderer"
                    | "utility"
                    | "gpu-process"
                    | "crashpad-handler"
                    | "broker"
                    | "zygote"
                    | "ppapi"
                    | "ppapi-broker"
            ) {
                kind.into()
            } else {
                "other".into()
            }
        })
}
pub fn judge_browser(lines: &[Line], shell: u32, core: u32) -> Vec<Check> {
    let own: Vec<_> = lines
        .iter()
        .filter(|line| line.value["role"] == "shell")
        .collect();
    let losses: Vec<_> = own
        .iter()
        .filter(|line| {
            line.value["evt"] == "shell.rendererGone"
                && line.value["f"]["kind"] == "browserProcessExited"
        })
        .collect();
    if losses.len() != 4 {
        return vec![Check::new(
            "ENGINE_LOSS_COUNT",
            Status::Finding,
            format!("expected four browser losses, found {}", losses.len()),
        )];
    }
    let mut checks = Vec::new();
    let times = losses
        .iter()
        .map(|line| line.value["t"].as_str().and_then(verdict::timestamp_ms))
        .collect::<Option<Vec<_>>>();
    checks.push(Check::new(
        "ENGINE_LOSS_WINDOW",
        match times {
            Some(times) if times[3] >= times[0] && times[3] - times[0] <= 300_000 => Status::Pass,
            _ => Status::CouldNotJudge,
        },
        "all four browser losses must fit the 300-second restart window",
    ));
    checks.push(Check::new(
        "ENGINE_RESTART_ACTION",
        if losses.iter().enumerate().all(|(index, line)| {
            line.value["f"]["action"] == if index < 3 { "recreate" } else { "none" }
        }) {
            Status::Pass
        } else {
            Status::Finding
        },
        "first three browser losses recreate, fourth has no recovery action",
    ));
    let failed = own
        .iter()
        .position(|line| line.value["evt"] == "shell.failed");
    let final_loss = own.iter().rposition(|line| {
        line.value["evt"] == "shell.rendererGone"
            && line.value["f"]["kind"] == "browserProcessExited"
    });
    let stats_after = failed.zip(final_loss).is_some_and(|(failed, final_loss)| {
        failed > final_loss
            && own.iter().skip(failed + 1).any(|line| {
                line.value["evt"] == "link.stats"
                    && line.value["f"]["peer"] == "core"
                    && line.value["f"]["peerPid"].as_u64() == Some(u64::from(core))
            })
    });
    checks.push(Check::new(
        "ENGINE_FINAL_STATS",
        if stats_after {
            Status::Pass
        } else {
            Status::Finding
        },
        "fourth loss precedes shell.failed, followed by core link.stats",
    ));
    let ended = exited_one(lines, shell);
    checks.push(Check::new(
        "ENGINE_REFUSAL_EXIT",
        if ended { Status::Pass } else { Status::Finding },
        "guardian observes the refused shell exit with code one",
    ));
    checks.push(core_stats(lines, shell));
    checks
}

fn exited_one(lines: &[Line], shell: u32) -> bool {
    lines.iter().any(|line| {
        line.value["role"] == "guardian"
            && line.value["evt"] == "proc.ended"
            && line.value["f"]["pid"].as_u64() == Some(u64::from(shell))
            && line.value["f"]["exitCode"] == "0x00000001"
    })
}

fn core_stats(lines: &[Line], shell: u32) -> Check {
    let core_stats = lines.iter().any(|line| {
        line.value["role"] == "core"
            && line.value["evt"] == "link.stats"
            && line.value["f"]["peer"] == "shell"
            && line.value["f"]["peerPid"].as_u64() == Some(u64::from(shell))
    });
    Check::new(
        "ENGINE_CORE_STATS",
        if core_stats {
            Status::Pass
        } else {
            Status::Finding
        },
        "core writes its counted end for the shell pid",
    )
}

pub fn judge_browser_main(
    lines: &[Line],
    shell: u32,
    _core: u32,
    helpers_left: Option<&[(u32, String)]>,
) -> Vec<Check> {
    let starts = lines
        .iter()
        .filter(|line| {
            line.value["role"] == "guardian"
                && line.value["evt"] == "proc.started"
                && line.value["f"]["instance"] == "shell"
        })
        .count();
    let recovery = lines.iter().any(|line| {
        line.value["role"] == "shell"
            && ((line.value["evt"] == "shell.rendererGone"
                && line.value["f"]["kind"] == "browserProcessExited")
                || (line.value["evt"] == "window.opened"
                    && line.value["f"]["engine"]
                        .as_u64()
                        .is_some_and(|engine| engine >= 2)))
    });
    let (status, detail) = match helpers_left {
        None => (
            Status::CouldNotJudge,
            "missing held identity for a helper".into(),
        ),
        Some([]) => (Status::Pass, "all browser helpers ended".into()),
        Some(left) => (
            Status::Finding,
            format!(
                "surviving helpers: {}",
                left.iter()
                    .map(|(pid, kind)| format!("{kind} pid {pid}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
    };
    vec![
        Check::new(
            "ENGINE_MAIN_EXIT",
            if exited_one(lines, shell) {
                Status::Pass
            } else {
                Status::Finding
            },
            "guardian observes the shell exit with code one",
        ),
        Check::new(
            "ENGINE_MAIN_SILENT",
            if starts == 1 && !recovery {
                Status::Pass
            } else {
                Status::Finding
            },
            "one shell start and no browser loss report or recreation",
        ),
        Check::new("ENGINE_HELPERS_ENDED", status, detail),
        core_stats(lines, shell),
    ]
}

/// `limit` starts at the guardian's `proc.ended` for the shell, not when this is called.
fn wait_helpers(
    held: &utai_harness::members::HeldMembers,
    helpers: &[(Identity, String)],
    limit: &utai_harness::Deadline,
) -> utai_harness::Result<Option<Vec<(u32, String)>>> {
    let mut handles = Vec::new();
    for (identity, kind) in helpers {
        let Some(member) = held.members.iter().find(|member| {
            member.pid == identity.pid && member.start == identity.start.to_string()
        }) else {
            return Ok(None);
        };
        handles.push((member, kind));
    }
    let mut left = Vec::new();
    loop {
        left.clear();
        for (member, kind) in &handles {
            if !member.ended(limit)? {
                left.push((member.pid, (*kind).clone()));
            }
        }
        if left.is_empty() || limit.remaining().is_zero() {
            return Ok(Some(left));
        }
        let _ = limit.pause();
    }
}

/// Whether the process behind this handle is the one that started then: a pid can belong to another program by the
/// time it is opened.
pub(crate) fn same_start(
    handle: &std::os::windows::io::OwnedHandle,
    expected_start: u64,
) -> Result<(), Error> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{FILETIME, GetLastError},
        System::Threading::GetProcessTimes,
    };
    let (mut creation, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: Live handle with a query right and valid scalar out pointers.
    if unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        // SAFETY: Read the failed query's error immediately.
        return Err(Error::os("engine process", "GetProcessTimes", unsafe {
            GetLastError()
        }));
    }
    let start = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
    if start != expected_start {
        return Err(Error::data(
            "engine process",
            "same creation time through the opened handle",
        ));
    }
    Ok(())
}

/// The command line is held only inside this call; only a sanitized --type
/// value leaves it. The query handle has no process-ending right.
pub fn process_type(pid: u32, expected_start: u64) -> Result<Option<String>, Error> {
    use std::{
        mem,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::{
        Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
        Win32::{
            Foundation::{GetLastError, UNICODE_STRING},
            System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    // SAFETY: Only the explicitly named limited-query right is requested.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if raw.is_null() {
        // SAFETY: Read the immediately preceding error on this thread.
        return Err(Error::os("engine process", "OpenProcess", unsafe {
            GetLastError()
        }));
    }
    // SAFETY: Successful OpenProcess transferred a new owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    same_start(&handle, expected_start)?;
    let mut bytes = 0;
    // SAFETY: Documented zero-length sizing query, with a valid length out pointer.
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw_handle(),
            ProcessCommandLineInformation,
            ptr::null_mut(),
            0,
            &mut bytes,
        )
    };
    if bytes < mem::size_of::<UNICODE_STRING>() as u32 || bytes > 1_048_576 {
        return Err(Error::os(
            "engine command line",
            "NtQueryInformationProcess size",
            status as u32,
        ));
    }
    let mut buffer = vec![0_usize; (bytes as usize).div_ceil(mem::size_of::<usize>())];
    // SAFETY: Pointer-aligned writable storage has at least the requested number of bytes.
    let status = unsafe {
        NtQueryInformationProcess(
            handle.as_raw_handle(),
            ProcessCommandLineInformation,
            buffer.as_mut_ptr().cast(),
            bytes,
            &mut bytes,
        )
    };
    if status < 0 {
        return Err(Error::os(
            "engine command line",
            "NtQueryInformationProcess",
            status as u32,
        ));
    }
    // SAFETY: A successful query initialized a complete, aligned UNICODE_STRING header.
    let record = unsafe { buffer.as_ptr().cast::<UNICODE_STRING>().read() };
    let begin = buffer.as_ptr() as usize;
    let end = begin + mem::size_of_val(buffer.as_slice());
    let text = record.Buffer as usize;
    let length = usize::from(record.Length);
    if record.Buffer.is_null() && length == 0 {
        return Ok(None);
    }
    if !text.is_multiple_of(2)
        || !length.is_multiple_of(2)
        || text < begin
        || text.checked_add(length).is_none_or(|until| until > end)
    {
        return Err(Error::data(
            "engine command line",
            "NtQueryInformationProcess string within its returned buffer",
        ));
    }
    // SAFETY: The checked byte range is aligned UTF-16 inside the initialized query buffer.
    let units = unsafe { std::slice::from_raw_parts(record.Buffer, length / 2) };
    let command = String::from_utf16(units)
        .map_err(|_| Error::data("engine command line", "valid UTF-16 command line"))?;
    Ok(command_type(&command))
}

pub fn judge_renderer(lines: &[Line], shell: u32, core: u32) -> Vec<Check> {
    let losses: Vec<_> = lines
        .iter()
        .filter(|line| {
            line.value["role"] == "shell"
                && line.value["evt"] == "shell.rendererGone"
                && line.value["f"]["kind"] == "renderProcessExited"
        })
        .collect();
    let replaced = lines
        .iter()
        .any(|line| line.value["evt"] == "page.replaced" && line.value["f"]["view"] == "main:1");
    let closed = lines
        .iter()
        .any(|line| line.value["evt"] == "window.closed" && line.value["f"]["window"] == "main");
    let ended = lines.iter().any(|line| {
        line.value["role"] == "guardian"
            && line.value["evt"] == "proc.ended"
            && line.value["f"]["pid"].as_u64() == Some(u64::from(shell))
            && line.value["f"]["exitCode"] == "0x00000000"
    });
    let counts = lines.iter().any(|line| {
        line.value["role"] == "shell"
            && line.value["evt"] == "link.stats"
            && line.value["f"]["peerPid"].as_u64() == Some(u64::from(core))
    }) && lines.iter().any(|line| {
        line.value["role"] == "core"
            && line.value["evt"] == "link.stats"
            && line.value["f"]["peerPid"].as_u64() == Some(u64::from(shell))
    });
    [
        (
            "RENDERER_ACTION",
            losses.len() == 1 && losses[0].value["f"]["action"] == "reload",
            "renderer loss reloads its page",
        ),
        (
            "RENDERER_REPLACED",
            replaced,
            "old main page has a replaced end",
        ),
        (
            "RENDERER_CLOSED",
            closed,
            "reloaded main page has a closed end",
        ),
        ("RENDERER_EXIT", ended, "shell ends zero after main close"),
        (
            "RENDERER_COUNTS",
            counts,
            "both core-shell counted ends are present",
        ),
    ]
    .into_iter()
    .map(|(code, good, detail)| {
        Check::new(
            code,
            if good { Status::Pass } else { Status::Finding },
            detail,
        )
    })
    .collect()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variant {
    Browser,
    Renderer,
    BrowserMain,
}

fn expected_links(
    core: u32,
    audio: u32,
    shell: u32,
    test: u32,
    variant: Variant,
) -> Vec<verdict::ExpectedEnd> {
    let mut expected = crate::page_links::expected_process_links(core, audio, shell, test);
    if variant == Variant::BrowserMain {
        expected.retain(|end| {
            !(end.pair == verdict::Pair::new("core", "shell")
                && end.end == "shell"
                && end.peer_pid == core)
        });
    }
    if variant == Variant::Renderer {
        // Audio is told to end like core, so it counts its end of their link too.
        expected.push(verdict::ExpectedEnd::new("core", "audio", "audio", core));
    }
    for end in &mut expected {
        let methods = if end.pair == verdict::Pair::new("guardian", "test") {
            let mut methods = vec!["session.hello", "diag.jobMembers"];
            if variant != Variant::Renderer {
                methods.push("diag.kill");
            }
            methods
        } else if end.pair == verdict::Pair::new("core", "shell")
            || end.pair == verdict::Pair::new("core", "test")
        {
            vec!["session.hello", "engine.status"]
        } else {
            vec!["session.hello"]
        };
        end.required = Some(crate::page_links::required(&methods));
        if variant == Variant::Renderer
            && matches!(
                end.pair.name().as_str(),
                "audio<->core" | "core<->shell" | "core<->test"
            )
            && let Some(required) = &mut end.required
        {
            required.insert("transport.stateChanged".into());
            if end.pair != verdict::Pair::new("core", "test") {
                required.insert("transport.command".into());
            }
        }
    }
    expected
}

/// Real browser-loss run; the pure judge above decides the case. This opens
/// only the hidden desktop and uses null audio output.
pub fn run_browser(
    root: &std::path::Path,
    layout: &Layout,
) -> utai_harness::Result<crate::application::Outcome> {
    run_case(root, false, layout)
}
pub fn run_renderer(
    root: &std::path::Path,
    layout: &Layout,
) -> utai_harness::Result<crate::application::Outcome> {
    run_case(root, true, layout)
}
fn run_case(
    root: &std::path::Path,
    renderer: bool,
    layout: &Layout,
) -> utai_harness::Result<crate::application::Outcome> {
    use serde_json::json;
    use std::{fs, io::Write, time::Duration};
    let mut started = false;
    let mut media = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_browser_inner(root, &mut started, &mut media, renderer, layout)
    }))
    .unwrap_or_else(|_| {
        Err(
            utai_harness::Deadline::after("engine panic", "safe cleanup", Duration::from_secs(1))
                .fail("engine case panicked"),
        )
    });
    match result {
        Err(error) if started => {
            let wait = utai_harness::Deadline::after(
                "engine failure",
                "final evidence",
                Duration::from_secs(10),
            );
            let media =
                media.ok_or_else(|| wait.fail("started engine case has no media folder"))?;
            let root_text = fs::canonicalize(root)
                .map_err(|error| wait.os("GetFullPathNameW engine root", error))?
                .to_string_lossy()
                .into_owned();
            let snapshot = crate::processes::snapshot();
            let scan_ok = snapshot.is_ok();
            let scan_error = snapshot.as_ref().err().map(|error| error.to_string());
            let remaining = snapshot
                .unwrap_or_default()
                .into_iter()
                .filter(|process| {
                    process.image.as_ref().is_ok_and(|image| {
                        crate::processes::relative(image, &root_text, &root_text)
                            .ok()
                            .flatten()
                            .is_some()
                    })
                })
                .collect::<Vec<_>>();
            let result = json!({"case":"browser","exitCode":1,"checks":[],"findings":[utai_harness::finding::Finding::new("STEP_FAILED",error.to_string()).json()],"scanError":scan_error,"survivors":remaining.iter().map(|process|json!({"pid":process.pid,"start":process.start.ok().map(|value|value.to_string())})).collect::<Vec<_>>()});
            let mut result = result;
            crate::app_judge::record_shell(&mut result, layout.description.name);
            result["case"] = json!(if renderer { "renderer" } else { "browser" });
            if !media.join("result.json").exists()
                && let Ok(mut file) = fs::File::create_new(media.join("result.json"))
            {
                let _ = file.write_all(result.to_string().as_bytes());
            }
            Ok(crate::application::Outcome {
                exit_code: 1,
                result,
                media,
                root_empty: scan_ok && remaining.is_empty(),
            })
        }
        result => result,
    }
}
/// The final logs and the streams of a start with core, audio and shell, for `audit::check`. The engine cases and the
/// crash case share it.
pub(crate) fn process_output(
    root: &std::path::Path,
    app: &utai_harness::run::App,
    wait: &utai_harness::Deadline,
) -> utai_harness::Result<(Vec<audit::ProcessLog>, Vec<audit::Streams>)> {
    let mut process_logs = Vec::new();
    let mut streams = vec![
        audit::guardian_stream(root, "stdout", &app.folder.run, wait)?,
        audit::guardian_stream(root, "stderr", &app.folder.run, wait)?,
    ];
    for (name, event) in [
        ("guardian", "guardian.started"),
        ("core", "core.started"),
        ("audio", "audio.started"),
        ("shell", "shell.policies"),
    ] {
        let own = utai_harness::logs::read(
            &root.join("logs"),
            name,
            &app.folder.run,
            app.final_completion(name),
            wait,
        )?;
        process_logs.push(audit::process_log(
            root,
            name,
            event,
            &app.folder.run,
            own,
            wait,
        )?);
        if name != "guardian" {
            streams.push(audit::child_stream(
                root,
                name,
                &app.folder.run,
                if name == "shell" {
                    audit::StreamPolicy::Shell
                } else {
                    audit::StreamPolicy::Empty
                },
                wait,
            )?);
        }
    }
    Ok((process_logs, streams))
}
fn run_browser_inner(
    root: &std::path::Path,
    did_start: &mut bool,
    media_out: &mut Option<std::path::PathBuf>,
    renderer: bool,
    layout: &Layout,
) -> utai_harness::Result<crate::application::Outcome> {
    use crate::{
        app_judge,
        application::{Page, RealPage, expected_members, required_programs},
        desktop::Desktop,
        page_links, processes, readings,
    };
    use serde_json::json;
    use std::{
        fs,
        io::Write,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    use utai_harness::{
        Deadline,
        client::Client,
        end,
        members::{ExpectedProgram, HeldMembers},
        plan::Program,
        run::{PreparedRun, RunFolder},
        smoke,
    };
    use utai_ipc::pipe::PipeSuffix;
    let overall = Deadline::after(
        "browser engine case",
        "four browser losses and orderly end",
        Duration::from_secs(240),
    );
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
    let variant = if renderer {
        Variant::Renderer
    } else if engine.browser == BrowserRule::IsShell {
        Variant::BrowserMain
    } else {
        Variant::Browser
    };
    let mut helpers_left = None;
    let required = required_programs(description);
    for process in processes::snapshot().map_err(|error| overall.fail(error.to_string()))? {
        if process.image.as_ref().is_ok_and(|image| {
            processes::relative(image, root_text, root_text)
                .ok()
                .flatten()
                .is_some()
        }) {
            return Err(overall.fail("app root contains a process before engine start"));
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
    let started = Instant::now();
    let unix_ms = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |value| value.as_millis() as i64)
    };
    let mut ending = unix_ms();
    let mut page = RealPage::default();
    let mut checks = Vec::new();
    let mut findings = Vec::new();
    let mut held_sets = Vec::new();
    let mut scans = Vec::new();
    let mut pre_end = Vec::new();
    let mut collected = true;
    let mut shell_pid = 0;
    let mut core_pid = 0;
    let mut audio_pid = 0;
    let mut round_trip = None;
    let mut window_readings = Vec::new();
    let mut skipped_ends = Vec::new();
    let mut before_window = None;
    let action = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
        || -> utai_harness::Result<()> {
            let mut guardian =
                Client::connect(&app.folder.run, PipeSuffix::Guardian, "guardian", &overall)?;
            let mut core = Client::connect(&app.folder.run, PipeSuffix::Core, "core", &overall)?;
            smoke::wait_engine_running(&mut core, &overall)?;
            let starts = app.logs("guardian", &overall)?;
            let pid = |instance: &str| {
                starts
                    .iter()
                    .find(|line| {
                        line.value["evt"] == "proc.started"
                            && line.value["f"]["instance"] == instance
                    })
                    .and_then(|line| line.value["f"]["pid"].as_u64())
                    .and_then(|value| u32::try_from(value).ok())
                    .ok_or_else(|| overall.fail("planned pid missing"))
            };
            shell_pid = pid("shell")?;
            core_pid = pid("core")?;
            audio_pid = pid("audio")?;
            let shell_start = starts
                .iter()
                .find(|line| {
                    line.value["evt"] == "proc.started" && line.value["f"]["instance"] == "shell"
                })
                .and_then(|line| line.value["f"]["processStartTime"].as_str())
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| overall.fail("shell creation time missing"))?;
            let shell = Identity {
                pid: shell_pid,
                start: shell_start,
            };
            let mut handles =
                page.attach(&media, shell_pid, Some(&desktop.hidden_name), &overall)?;
            let mut helpers = Vec::new();
            for attempt in 0..if variant == Variant::Browser { 4 } else { 1 } {
                let main = handles
                    .first()
                    .ok_or_else(|| overall.fail("main window handle missing"))?;
                let sync = overall.capped(
                    "engine page",
                    "clock sync after recreation",
                    Duration::from_secs(30),
                );
                loop {
                    match readings::sync(&page.read(main, "sync", &sync)?)
                        .map_err(|error| sync.fail(error.to_string()))?
                    {
                        readings::Sync::Measured { round_trip_us, .. } => {
                            round_trip = Some(round_trip_us);
                            break;
                        }
                        readings::Sync::Waiting => sync.pause()?,
                        readings::Sync::Failed { code, .. } => {
                            return Err(sync.fail(format!("page clock failed {code}")));
                        }
                    }
                }
                let reading = readings::window(&page.read(main, "window", &overall)?)
                    .map_err(|error| overall.fail(error.to_string()))?;
                window_readings.push(json!({"attempt":attempt,"id":reading.id,"kind":reading.kind,"params":reading.params}));
                before_window = Some(reading);
                held_sets.push(HeldMembers::capture(
                    &mut guardian,
                    &expected_members(description, engine.floor),
                    &overall,
                )?);
                let before =
                    processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
                let answer = guardian
                    .call::<utai_protocol::methods::DiagJobMembersMethod>(
                        &utai_protocol::types::Empty {},
                        &overall,
                    )?
                    .value;
                let after =
                    processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
                let guardian_identity = Identity {
                    pid: app.guardian.process().pid,
                    start: app
                        .guardian
                        .process()
                        .creation_time(&overall)?
                        .parse()
                        .map_err(|_| overall.fail("guardian creation time invalid"))?,
                };
                let request = processes::Request {
                    root: root_text,
                    base: root_text,
                    guardian: guardian_identity,
                    shell,
                    required: &required,
                    engine: engine.image,
                    engine_minimum: engine.floor,
                };
                checks.extend(
                    processes::judge(
                        &before,
                        &after,
                        &processes::Answer::from_protocol(&answer)
                            .map_err(|error| overall.fail(error.to_string()))?,
                        &request,
                    )
                    .map_err(|error| overall.fail(error.to_string()))?,
                );
                let lists =
                    processes::lists(&before, &after, root_text, root_text, shell, &required)
                        .map_err(|error| overall.fail(error.to_string()))?;
                let mut browsers = Vec::new();
                for process in lists
                    .tree
                    .iter()
                    .filter(|process| process.name.eq_ignore_ascii_case(engine.image))
                {
                    let start = process.start.map_err(|error| {
                        overall.fail(format!("{} OS {}", error.call, error.number))
                    })?;
                    let kind = match process_type(process.pid, start) {
                        Ok(kind) => kind,
                        Err(error) => {
                            checks.push(Check::new(
                                "ENGINE_COMMAND_LINE",
                                Status::CouldNotJudge,
                                error.to_string(),
                            ));
                            collected = false;
                            return Ok(());
                        }
                    };
                    scans.push(json!({"attempt":attempt+1,"pid":process.pid,"start":start.to_string(),"type":kind}));
                    if (!renderer && kind.is_none())
                        || (renderer && kind.as_deref() == Some("renderer"))
                    {
                        browsers.push(Identity {
                            pid: process.pid,
                            start,
                        });
                    } else if variant == Variant::BrowserMain
                        && let Some(kind) = kind
                    {
                        helpers.push((
                            Identity {
                                pid: process.pid,
                                start,
                            },
                            kind,
                        ));
                    }
                }
                if (!renderer && browsers.len() != 1)
                    || (renderer && browsers.is_empty())
                    || (variant == Variant::BrowserMain && browsers.as_slice() != [shell])
                {
                    checks.push(Check::new(
                        "ENGINE_TARGET_IDENTITY",
                        Status::CouldNotJudge,
                        format!(
                            "engine target set could not be established; found {}",
                            browsers.len()
                        ),
                    ));
                    collected = false;
                    return Ok(());
                }
                pre_end = after;
                if variant == Variant::BrowserMain {
                    app.mark_external("shell");
                    end::by_guardian(
                        &mut guardian,
                        shell.pid,
                        &shell.start.to_string(),
                        Some(1),
                        &overall,
                    )?;
                    break;
                }
                if started.elapsed() > Duration::from_secs(300) {
                    checks.push(Check::new(
                        "ENGINE_LOSS_WINDOW",
                        Status::CouldNotJudge,
                        "four browser losses did not fit the restart window",
                    ));
                    collected = false;
                    return Ok(());
                }
                for target in &browsers {
                    end::by_guardian(
                        &mut guardian,
                        target.pid,
                        &target.start.to_string(),
                        Some(1),
                        &overall,
                    )?;
                }
                let recovery = overall.capped(
                    "browser loss",
                    "rendererGone and recovery outcome",
                    Duration::from_secs(45),
                );
                loop {
                    let lines = app.logs("shell", &recovery)?;
                    let losses: Vec<_> = lines
                        .iter()
                        .filter(|line| {
                            line.value["evt"] == "shell.rendererGone"
                                && line.value["f"]["kind"]
                                    == if renderer {
                                        "renderProcessExited"
                                    } else {
                                        "browserProcessExited"
                                    }
                        })
                        .collect();
                    if losses.len() > attempt {
                        if losses[attempt].value["f"]["action"]
                            != if renderer {
                                "reload"
                            } else if attempt < 3 {
                                "recreate"
                            } else {
                                "none"
                            }
                        {
                            return Err(recovery.fail("unexpected browser recovery action"));
                        }
                        break;
                    }
                    recovery.pause()?;
                }
                if !renderer && attempt < 3 {
                    loop {
                        let reports = app
                            .logs("shell", &recovery)?
                            .into_iter()
                            .filter(|line| {
                                line.value["evt"] == "shell.pinCheck"
                                    && line.value["f"]["ok"] == true
                            })
                            .count();
                        if reports >= attempt + 2 {
                            break;
                        }
                        recovery.pause()?;
                    }
                    app.wait_event(
                        "shell",
                        "window.opened",
                        |line| line["f"]["engine"].as_u64() == Some((attempt + 2) as u64),
                        &recovery,
                    )?;
                    handles = page.refresh_windows(shell_pid, 1, &handles, &recovery)?;
                    let main = handles
                        .first()
                        .ok_or_else(|| recovery.fail("recreated main window handle missing"))?;
                    readings::window(&page.read(main, "window", &recovery)?)
                        .map_err(|error| recovery.fail(error.to_string()))?;
                }
            }
            if renderer {
                let refreshed = page.refresh_windows(shell_pid, 1, &[], &overall)?;
                let main = handles
                    .first()
                    .ok_or_else(|| overall.fail("main handle missing after renderer loss"))?;
                let sync = overall.capped(
                    "renderer reload",
                    "new page clock sync",
                    Duration::from_secs(30),
                );
                loop {
                    match readings::sync(&page.read(main, "sync", &sync)?)
                        .map_err(|error| sync.fail(error.to_string()))?
                    {
                        readings::Sync::Measured { .. } => break,
                        readings::Sync::Waiting => sync.pause()?,
                        readings::Sync::Failed { code, .. } => {
                            return Err(sync.fail(format!("reloaded page sync failed {code}")));
                        }
                    }
                }
                let new = readings::window(&page.read(main, "window", &overall)?)
                    .map_err(|error| overall.fail(error.to_string()))?;
                let old = before_window
                    .as_ref()
                    .ok_or_else(|| overall.fail("window reading before reload missing"))?;
                checks.push(crate::app_judge::window_handle(
                    &handles, &refreshed, old, &new,
                ));
                window_readings.push(
                    json!({"afterReload":true,"id":new.id,"kind":new.kind,"params":new.params}),
                );
                page.press(main, "play", &mut core, &overall)?;
                let playing =
                    overall.capped("renderer play", "playing notice", Duration::from_secs(15));
                loop {
                    let notice = core
                        .notice::<utai_protocol::methods::TransportStateChangedMethod>(&playing)?;
                    if notice.value.state == utai_protocol::types::TransportState::Playing {
                        break;
                    }
                }
                checks.push(crate::application::poll_reading(
                    &mut page,
                    main,
                    "transport",
                    "ENGINE_PAGE_PLAYING",
                    crate::application::is_playing,
                    &overall,
                )?);
                held_sets.push(HeldMembers::capture(
                    &mut guardian,
                    &expected_members(description, engine.floor),
                    &overall,
                )?);
                pre_end = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
                page.close(main, shell, &mut guardian, &overall)?;
            } else if variant == Variant::Browser {
                app.wait_event("shell", "shell.failed", |_| true, &overall)?;
            }
            let exit_wait = if variant == Variant::BrowserMain {
                overall.capped(
                    "browser loss",
                    "shell exit and core link end",
                    Duration::from_secs(45),
                )
            } else {
                app.wait_event(
                    "shell",
                    "link.stats",
                    |line| line["f"]["peerPid"].as_u64() == Some(u64::from(core_pid)),
                    &overall,
                )?;
                overall.clone()
            };
            app.wait_event(
                "guardian",
                "proc.ended",
                |line| {
                    line["f"]["pid"].as_u64() == Some(u64::from(shell_pid))
                        && line["f"]["exitCode"]
                            == if renderer { "0x00000000" } else { "0x00000001" }
                },
                &exit_wait,
            )?;
            // The helpers' ten seconds count from the guardian's proc.ended for the shell,
            // not from after core's link wait, which has its own limit.
            let helper_limit = (variant == Variant::BrowserMain).then(|| {
                utai_harness::Deadline::after(
                    "browser helpers",
                    "all helpers ended",
                    Duration::from_secs(10),
                )
            });
            smoke::wait_link(
                &app,
                &verdict::ExpectedEnd::new("core", "shell", "core", shell_pid),
                &exit_wait,
            )?;
            if let Some(limit) = &helper_limit {
                helpers_left = wait_helpers(&held_sets[0], &helpers, limit)?;
            }
            ending = unix_ms();
            let ended = if renderer {
                // The goodbye of the shell has ended core and audio too, so they are held since before the close.
                let held = held_sets.last().expect("captured before the close");
                smoke::closed_end(&app, held, &overall)?
            } else {
                let held = HeldMembers::capture(
                    &mut guardian,
                    &[
                        ExpectedProgram::new("utai-core.exe", 1),
                        ExpectedProgram::new("audio.exe", 1),
                    ],
                    &overall,
                )?;
                let test = std::process::id();
                let links = expected_links(core_pid, audio_pid, shell_pid, test, variant);
                let ended = smoke::orderly_end(
                    &mut app,
                    &mut guardian,
                    &mut core,
                    &held,
                    &links,
                    &overall,
                )?;
                held_sets.push(held);
                ended
            };
            findings.extend(smoke::survivor_findings(&ended.survivors));
            findings.extend(smoke::skipped_findings(
                &ended.skipped,
                if renderer { 0 } else { 1 },
            ));
            skipped_ends.extend(ended.skipped.iter().map(smoke::SkippedEnd::json));
            Ok(())
        },
    ));
    match action {
        Ok(Ok(())) => {}
        Ok(Err(error)) => findings.push(utai_harness::finding::Finding::new(
            "STEP_FAILED",
            error.to_string(),
        )),
        Err(_) => findings.push(utai_harness::finding::Finding::new(
            "STEP_PANIC",
            "browser case panicked",
        )),
    }
    let cleanup = Deadline::after(
        "engine cleanup",
        "held processes and final evidence",
        Duration::from_secs(20),
    );
    if app.guardian.process().exit_code(&cleanup)?.is_none() {
        ending = unix_ms();
        app.end(&cleanup)?;
    }
    for held in &held_sets {
        findings.extend(smoke::survivor_findings(
            &held
                .wait_ended(&HeldMembers::after_guardian_deadline(&cleanup))?
                .iter()
                .map(|member| member.identity())
                .collect::<Vec<_>>(),
        ));
    }
    if let Err(error) = page.finish(&cleanup) {
        findings.push(utai_harness::finding::Finding::new(
            "DRIVER_END",
            error.to_string(),
        ));
    }
    let remaining = processes::scan_until_empty(
        root_text,
        root_text,
        &required,
        &Deadline::after(
            "engine root scan",
            "no remaining process",
            Duration::from_secs(10),
        ),
    )
    .map_err(|error| cleanup.fail(error.to_string()))?;
    let guardian = Identity {
        pid: app.guardian.process().pid,
        start: app
            .guardian
            .process()
            .creation_time(&cleanup)?
            .parse()
            .map_err(|_| cleanup.fail("guardian creation time invalid"))?,
    };
    let request = processes::Request {
        root: root_text,
        base: root_text,
        guardian,
        shell: Identity {
            pid: shell_pid,
            start: 0,
        },
        required: &required,
        engine: engine.image,
        engine_minimum: 0,
    };
    checks.push(
        processes::judge_end(&pre_end, &remaining, &request)
            .map_err(|error| cleanup.fail(error.to_string()))?,
    );
    let lines = app.all_logs(&cleanup)?;
    checks.push(app_judge::ordinary_audio(&lines));
    let (process_logs, streams) = process_output(&root, &app, &cleanup)?;
    let filtered: Vec<_> = lines
        .iter()
        .filter(|line| {
            !(line.value["role"] == "shell"
                && ((!renderer && line.value["evt"] == "shell.failed")
                    || (line.value["evt"] == "shell.rendererGone"
                        && line.value["f"]["kind"]
                            == if renderer {
                                "renderProcessExited"
                            } else {
                                "browserProcessExited"
                            })))
        })
        .cloned()
        .collect();
    let logs = app_judge::logs(
        &filtered,
        &process_logs,
        &streams,
        root_text,
        env!("CARGO_PKG_VERSION"),
        ending,
        Some(engine),
    );
    checks.extend(logs.checks);
    findings.extend(logs.findings);
    let mut sizes = Vec::new();
    let mut link_rows = Vec::new();
    let mut pages = Vec::new();
    let mut not_asked = vec!["sound: null output", "byte budget: no tap played"];
    if variant == Variant::BrowserMain {
        not_asked.push("browser recreation: the browser process is the shell");
    }
    if collected {
        checks.extend(if renderer {
            judge_renderer(&lines, shell_pid, core_pid)
        } else if variant == Variant::BrowserMain {
            judge_browser_main(&lines, shell_pid, core_pid, helpers_left.as_deref())
        } else {
            judge_browser(&lines, shell_pid, core_pid)
        });
        let expected = expected_links(core_pid, audio_pid, shell_pid, std::process::id(), variant);
        let expected_pages = if renderer {
            vec![
                page_links::PageExpected::new("main", 1, 1, &["shell.qpcSync"]),
                page_links::PageExpected::new(
                    "main",
                    1,
                    2,
                    &[
                        "shell.qpcSync",
                        "transport.command",
                        "transport.stateChanged",
                    ],
                ),
            ]
        } else if variant == Variant::BrowserMain {
            vec![]
        } else {
            (1..=4)
                .map(|engine| page_links::PageExpected::new("main", engine, 1, &["shell.qpcSync"]))
                .collect::<Vec<_>>()
        };
        let (verdict, records) = page_links::judge(
            &lines,
            &expected,
            &expected_pages,
            &verdict::Context {
                tap_frames: 0,
                path_json_bytes: 0,
                members: held_sets
                    .iter()
                    .map(|held| held.members.len())
                    .max()
                    .unwrap_or(0) as u64,
            },
            &cleanup,
        )?;
        sizes = verdict.rows;
        link_rows = verdict.links;
        pages = records;
        findings.extend(
            verdict
                .findings
                .into_iter()
                .filter(|finding| finding.code != "LINK_BUDGET_INPUT"),
        );
    } else {
        not_asked.push("final link/page counts: collection could not finish");
    }
    findings.extend(
        checks
            .iter()
            .filter(|check| check.status == Status::Finding)
            .map(|check| utai_harness::finding::Finding::new(check.code, &check.detail)),
    );
    let exit_code = if !findings.is_empty() {
        1
    } else if checks
        .iter()
        .any(|check| check.status == Status::CouldNotJudge)
    {
        4
    } else {
        0
    };
    let result = json!({"runId":run,"case":"browser","exitCode":exit_code,"checks":checks.iter().map(|check|json!({"code":check.code,"result":match check.status{Status::Pass=>"pass",Status::Finding=>"finding",Status::CouldNotJudge=>"could not judge"},"detail":check.detail,"numbers":check.numbers})).collect::<Vec<_>>(),"findings":findings.iter().map(|finding|finding.json()).collect::<Vec<_>>(),"notAsked":not_asked,"seconds":{"engineCase":started.elapsed().as_secs_f64()},"sizes":sizes,"links":link_rows,"pages":pages,"pinVersions":logs.versions,"roundTripUs":round_trip,"processTypes":scans,"windowReadings":window_readings,"skippedEnds":skipped_ends,"survivors":remaining.iter().map(|process|json!({"pid":process.pid,"start":process.start.ok().map(|value|value.to_string()),"image":process.image.as_ref().ok().and_then(|image|processes::relative(image,root_text,root_text).ok().flatten())})).collect::<Vec<_>>()});
    let mut result = result;
    crate::app_judge::record_shell(&mut result, layout.description.name);
    result["case"] = json!(if renderer { "renderer" } else { "browser" });
    for (name, value) in [
        ("result.json", &result),
        ("process-types.json", &json!(scans)),
    ] {
        let mut file = fs::File::create_new(media.join(name))
            .map_err(|error| cleanup.os("CreateFileW engine evidence", error))?;
        file.write_all(
            serde_json::to_string_pretty(value)
                .map_err(|_| cleanup.fail("encode engine evidence"))?
                .as_bytes(),
        )
        .map_err(|error| cleanup.os("WriteFile engine evidence", error))?;
    }
    desktop
        .close()
        .map_err(|error| cleanup.fail(error.to_string()))?;
    Ok(crate::application::Outcome {
        exit_code,
        result,
        media,
        root_empty: remaining.is_empty(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page_links::required;

    #[test]
    fn only_browser_main_omits_the_shell_end() {
        for variant in [Variant::Browser, Variant::Renderer, Variant::BrowserMain] {
            let ends = expected_links(10, 11, 20, 30, variant);
            let mut expected = vec![
                ("audio<->core", "core", 11, vec!["session.hello"]),
                (
                    "core<->test",
                    "core",
                    30,
                    vec!["session.hello", "engine.status"],
                ),
                ("audio<->guardian", "guardian", 11, vec!["session.hello"]),
                ("core<->guardian", "guardian", 10, vec!["session.hello"]),
                (
                    "guardian<->test",
                    "guardian",
                    30,
                    vec!["session.hello", "diag.jobMembers", "diag.kill"],
                ),
                (
                    "core<->shell",
                    "core",
                    20,
                    vec!["session.hello", "engine.status"],
                ),
            ];
            if variant != Variant::BrowserMain {
                expected.push((
                    "core<->shell",
                    "shell",
                    10,
                    vec!["session.hello", "engine.status"],
                ));
            }
            if variant == Variant::Renderer {
                // The goodbye of the shell ends core and audio.
                expected[4].3.pop();
                expected.push(("audio<->core", "audio", 10, vec!["session.hello"]));
                for index in [0, 5, 6, 7] {
                    expected[index]
                        .3
                        .extend(["transport.stateChanged", "transport.command"]);
                }
                expected[1].3.push("transport.stateChanged");
            }
            assert_eq!(ends.len(), expected.len());
            for (end, (pair, role, pid, methods)) in ends.iter().zip(expected) {
                assert_eq!(end.pair.name(), pair);
                assert_eq!((end.end.as_str(), end.peer_pid), (role, pid));
                assert_eq!(end.required, Some(required(&methods)));
            }
        }
    }
}
