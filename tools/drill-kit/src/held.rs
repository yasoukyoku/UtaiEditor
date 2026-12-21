// SPDX-License-Identifier: GPL-3.0-or-later
//! A held request must disappear with its page before core reconnects.
use crate::{Check, Status, shell_layout::Layout};
use utai_harness::logs::Line;
pub fn judge(lines: &[Line], reload: bool, elapsed_ns: Option<i128>) -> Vec<Check> {
    if elapsed_ns.is_none_or(|elapsed| !(0..=4_000_000_000).contains(&elapsed)) {
        return vec![Check::new(
            "HELD_TIME",
            Status::CouldNotJudge,
            "page-end evidence is missing or exceeds four seconds from writing the press",
        )];
    }
    // The press must have reached the shell before its page ended: the old page's end counts what the shell received.
    let end = lines.iter().find(|line| {
        if reload {
            line.value["evt"] == "page.replaced" && line.value["f"]["view"] == "w2:1"
        } else {
            line.value["evt"] == "window.closed" && line.value["f"]["window"] == "w2"
        }
    });
    if let Some(end) = end
        && end.value["f"]["stats"]["byMethod"]["transport.command"]["msgsIn"]
            .as_u64()
            .is_none_or(|count| count == 0)
    {
        return vec![Check::new(
            "HELD_REQUEST_SENT",
            Status::CouldNotJudge,
            "the old w2 page's end counts no transport.command: the request had not reached the shell",
        )];
    }
    let dropped: Vec<_> = lines
        .iter()
        .filter(|line| line.value["evt"] == "page.heldDropped" && line.value["f"]["view"] == "w2:1")
        .collect();
    let mut checks = vec![Check::new(
        "HELD_DROPPED",
        if dropped.len() == 1 && dropped[0].value["f"]["count"] == 1 {
            Status::Pass
        } else {
            Status::Finding
        },
        "the old w2 page drops exactly one held request",
    )];
    if reload {
        let losses: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.value["evt"] == "shell.rendererGone"
                    && line.value["f"]["kind"] == "renderProcessExited"
            })
            .collect();
        checks.push(Check::new(
            "HELD_RELOAD_ACTION",
            if !losses.is_empty()
                && losses
                    .iter()
                    .all(|line| line.value["f"]["action"] == "reload")
            {
                Status::Pass
            } else {
                Status::Finding
            },
            "renderer losses reload their pages",
        ));
        checks.push(Check::new(
            "HELD_REPLACED",
            if lines.iter().any(|line| {
                line.value["evt"] == "page.replaced" && line.value["f"]["view"] == "w2:1"
            }) {
                Status::Pass
            } else {
                Status::Finding
            },
            "old w2 page has a replaced end",
        ));
    } else {
        checks.push(Check::new(
            "HELD_CLOSED",
            if lines.iter().any(|line| {
                line.value["evt"] == "window.closed" && line.value["f"]["window"] == "w2"
            }) {
                Status::Pass
            } else {
                Status::Finding
            },
            "old w2 page has a closed end",
        ));
    }
    let links: Vec<_> = lines
        .iter()
        .filter(|line| {
            line.value["role"] == "shell"
                && line.value["evt"] == "link.stats"
                && line.value["f"]["generation"] == 2
        })
        .collect();
    let counted = links.len() == 1
        && links[0].value["f"]["stats"]["byMethod"]["transport.command"]["msgsOut"] == 1
        && links[0].value["f"]["stats"]["byMethod"]["transport.command"]["msgsIn"] == 1;
    checks.push(Check::new(
        "HELD_NEW_COMMAND",
        if counted {
            Status::Pass
        } else {
            Status::Finding
        },
        "new core connection carries exactly one transport request and its answer",
    ));
    checks
}

/// What a failure that w2 shows after its Play means, by how long after writing the press it was read. The shell gives a
/// held request up by itself only after five seconds, so a failure read within four seconds is an answer while core was
/// away; a later one cannot be told from that expiry.
pub fn answered(failure: &str, read_ns: i128) -> Option<Check> {
    if failure == "none" {
        return None;
    }
    Some(if (0..=4_000_000_000).contains(&read_ns) {
        Check::new(
            "HELD_ANSWERED",
            Status::Finding,
            format!("the request was answered while core was away: {failure}"),
        )
    } else {
        Check::new(
            "HELD_REQUEST_SENT",
            Status::CouldNotJudge,
            format!(
                "a failure was read {} ms after the press, too late to tell an answer from the shell's hold expiry: {failure}",
                read_ns / 1_000_000
            ),
        )
    })
}

pub(crate) fn clock(
    page: &mut dyn crate::application::Page,
    window: &str,
    wait: &utai_harness::Deadline,
) -> utai_harness::Result<u64> {
    loop {
        match crate::readings::sync(&page.read(window, "sync", wait)?)
            .map_err(|error| wait.fail(error.to_string()))?
        {
            crate::readings::Sync::Measured { round_trip_us, .. } => return Ok(round_trip_us),
            crate::readings::Sync::Waiting => wait.pause()?,
            crate::readings::Sync::Failed { code, .. } => {
                return Err(wait.fail(format!("page clock failed {code}")));
            }
        }
    }
}
pub fn run(
    root: &std::path::Path,
    stand_in: &std::path::Path,
    layout: &Layout,
    reload: bool,
) -> utai_harness::Result<crate::application::Outcome> {
    keep_evidence(
        root,
        layout,
        ("held", "held-page case"),
        serde_json::json!({"case":if reload{"held-reload"}else{"held-close"}}),
        |started, media| run_inner(root, stand_in, layout, reload, started, media),
    )
}
/// Runs a case's own function and keeps its evidence when it fails or panics after the start: a `STEP_FAILED`
/// result with the processes that remain below ROOT, written to the media folder unless the case wrote one there.
/// `prefix` begins the names of the deadline steps and `subject` names the case in the messages; `identity` holds the
/// keys that name the case in the result. The held, stacked and crash cases share it.
pub(crate) fn keep_evidence(
    root: &std::path::Path,
    layout: &Layout,
    (prefix, subject): (&str, &str),
    identity: serde_json::Value,
    inner: impl FnOnce(
        &mut bool,
        &mut Option<std::path::PathBuf>,
    ) -> utai_harness::Result<crate::application::Outcome>,
) -> utai_harness::Result<crate::application::Outcome> {
    use serde_json::json;
    use std::{fs, io::Write, time::Duration};
    let mut started = false;
    let mut media = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        inner(&mut started, &mut media)
    }))
    .unwrap_or_else(|_| {
        Err(utai_harness::Deadline::after(
            &format!("{prefix} panic"),
            "safe cleanup",
            Duration::from_secs(1),
        )
        .fail(format!("{subject} panicked")))
    });
    match result {
        Err(error) if started => {
            let wait = utai_harness::Deadline::after(
                &format!("{prefix} failure"),
                "final evidence",
                Duration::from_secs(10),
            );
            let media =
                media.ok_or_else(|| wait.fail(format!("started {subject} has no media folder")))?;
            let root_text = media.parent().unwrap_or(root).to_string_lossy();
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
            let mut result = identity;
            result["exitCode"] = json!(1);
            result["checks"] = json!([]);
            let failure = utai_harness::finding::Finding::new("STEP_FAILED", error.to_string());
            result["findings"] = json!([failure.json()]);
            result["scanError"] = json!(scan_error);
            result["survivors"] = remaining.iter().map(|process|json!({"pid":process.pid,"start":process.start.ok().map(|value|value.to_string())})).collect();
            crate::app_judge::record_shell(&mut result, layout.description.name);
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
fn run_inner(
    root: &std::path::Path,
    stand_in: &std::path::Path,
    layout: &Layout,
    reload: bool,
    did_start: &mut bool,
    media_out: &mut Option<std::path::PathBuf>,
) -> utai_harness::Result<crate::application::Outcome> {
    use crate::{
        app_judge,
        application::{Page, RealPage, shell_members, shell_required},
        desktop::Desktop,
        engine, page_links,
        processes::{self, Identity, Required},
        readings, sound,
    };
    use serde_json::json;
    use std::{
        fs,
        io::Write,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    use utai_harness::{
        Deadline,
        client::{self, Client},
        end::{self, ManagedProcess},
        members::HeldMembers,
        plan::Program,
        process::{PreparedStart, command_line, filtered_environment},
        run::{PreparedRun, RunFolder},
    };
    use utai_ipc::pipe::PipeSuffix;
    let overall = Deadline::after(
        "held page case",
        "page loss before core reconnect",
        Duration::from_secs(240),
    );
    let started = Instant::now();
    let root =
        fs::canonicalize(root).map_err(|error| overall.os("GetFullPathNameW held root", error))?;
    let root_text = root
        .to_str()
        .ok_or_else(|| overall.fail("UTF-8 app root required"))?;
    if !stand_in.is_file() {
        return Err(overall.fail(
            "stand-in-core.exe missing beside slice-e2e; run tools/ci/run_drill_kit.py --work WORK",
        ));
    }
    let helper = fs::canonicalize(stand_in)
        .map_err(|error| overall.os("GetFullPathNameW stand-in", error))?;
    if helper.starts_with(&root) {
        return Err(overall.fail("stand-in-core must be outside ROOT because its own start handle owns it outside the app job"));
    }
    let folder = RunFolder::assembled(&root, &overall)?;
    let media = folder.media.clone();
    *media_out = Some(media.clone());
    let run = folder.run.as_str().to_string();
    let description = &layout.description;
    let engine = description
        .engine
        .as_ref()
        .ok_or_else(|| overall.fail("shell engine missing"))?;
    let shell_program = layout.exe_path(&root);
    let guardian_program = root.join("UtaiEditor.exe");
    let mut required = vec![Required {
        name: "UtaiEditor.exe".into(),
        minimum: 1,
    }];
    required.extend(shell_required(description));
    for process in processes::snapshot().map_err(|error| overall.fail(error.to_string()))? {
        if process.image.as_ref().is_ok_and(|image| {
            processes::relative(image, root_text, root_text)
                .ok()
                .flatten()
                .is_some()
        }) {
            return Err(overall.fail("app root contains a live process before held-page start"));
        }
    }
    let mut desktop = Desktop::create(&run).map_err(|error| overall.fail(error.to_string()))?;
    let mut shell = Program::new(shell_program, "shell", "shell");
    shell.args = layout.args.clone();
    shell.stdout = layout.stdout;
    shell.connects = false;
    shell.start_event = "shell.policies".into();
    shell.ready_event = Some("window.opened".into());
    shell.ready_timeout_ms = 45_000;
    let prepared = PreparedRun::new(
        folder,
        &guardian_program,
        vec![shell],
        true,
        overall.clone(),
    )?;
    let mut app = prepared.start_with(|start| {
        Ok(crate::launch::prepared(start, Some(&desktop.hidden_name), &overall)?.process)
    })?;
    *did_start = true;
    let mut page = RealPage::default();
    let mut helpers = Vec::<ManagedProcess>::new();
    let mut held_sets = Vec::new();
    let mut checks = Vec::new();
    let mut findings = Vec::new();
    let mut elapsed = None;
    let mut pre_end = Vec::new();
    let mut shell_pid = 0;
    let mut shell_start = 0;
    let mut completed = false;
    let mut types = Vec::new();
    let now_ms = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |value| value.as_millis() as i64)
    };
    let mut ending = now_ms();
    let action = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
        || -> utai_harness::Result<()> {
            let mut guardian =
                Client::connect(&app.folder.run, PipeSuffix::Guardian, "guardian", &overall)?;
            let starts = app.logs("guardian", &overall)?;
            let fields = &starts
                .iter()
                .find(|line| {
                    line.value["evt"] == "proc.started" && line.value["f"]["instance"] == "shell"
                })
                .ok_or_else(|| overall.fail("shell start identity missing"))?
                .value["f"];
            shell_pid = fields["pid"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| overall.fail("shell pid missing"))?;
            shell_start = fields["processStartTime"]
                .as_str()
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| overall.fail("shell creation time missing"))?;
            app.wait_event(
                "shell",
                "core.unreachable",
                |_| true,
                &overall.capped(
                    "initial core absence",
                    "core.unreachable",
                    Duration::from_secs(10),
                ),
            )?;
            let start_helper = |number: u32| -> utai_harness::Result<ManagedProcess> {
                let args = vec!["--run-id".into(), run.clone().into()];
                let start = PreparedStart {
                    program: helper.clone(),
                    command_line: command_line(helper.as_os_str(), &args),
                    args,
                    environment: filtered_environment(std::env::vars_os(), false),
                    current_dir: root.clone(),
                    stdout: fs::File::create_new(
                        media.join(format!("stand-in.{number}.stdout.log")),
                    )
                    .map_err(|error| overall.os("CreateFileW stand-in stdout", error))?,
                    stderr: fs::File::create_new(
                        media.join(format!("stand-in.{number}.stderr.log")),
                    )
                    .map_err(|error| overall.os("CreateFileW stand-in stderr", error))?,
                };
                let process =
                    crate::launch::prepared(start, Some(&desktop.hidden_name), &overall)?.process;
                ManagedProcess::watch(process, &overall)
            };
            helpers.push(start_helper(1)?);
            app.wait_event(
                "shell",
                "core.connected",
                |line| line["f"]["generation"] == 1,
                &overall,
            )?;
            let handles = page.attach(&media, shell_pid, Some(&desktop.hidden_name), &overall)?;
            let main = handles
                .first()
                .ok_or_else(|| overall.fail("main handle missing"))?
                .clone();
            let sync = overall.capped(
                "main before commands",
                "measured page clock",
                Duration::from_secs(30),
            );
            clock(&mut page, &main, &sync)?;
            page.press(&main, "open-window", &mut guardian, &overall)?;
            app.wait_event(
                "shell",
                "window.opened",
                |line| line["f"]["window"] == "w2",
                &overall,
            )?;
            let handles = page.windows(shell_pid, 2, &overall)?;
            let mut second = None;
            for handle in &handles {
                let window = readings::window(&page.read(handle, "window", &overall)?)
                    .map_err(|error| overall.fail(error.to_string()))?;
                if window.id == "w2" {
                    second = Some(handle.clone());
                }
            }
            let second = second.ok_or_else(|| overall.fail("w2 handle missing"))?;
            let sync = overall.capped(
                "w2 ready",
                "clock sync before held request",
                Duration::from_secs(30),
            );
            clock(&mut page, &second, &sync)?;
            let held = HeldMembers::capture(
                &mut guardian,
                &shell_members(description, engine.floor),
                &overall,
            )?;
            held_sets.push(held);
            let before = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
            let answer = guardian
                .call::<utai_protocol::methods::DiagJobMembersMethod>(
                    &utai_protocol::types::Empty {},
                    &overall,
                )?
                .value;
            let after = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
            let guardian_identity = Identity {
                pid: app.guardian.process().pid,
                start: app
                    .guardian
                    .process()
                    .creation_time(&overall)?
                    .parse()
                    .map_err(|_| overall.fail("guardian identity invalid"))?,
            };
            let request = processes::Request {
                root: root_text,
                base: root_text,
                guardian: guardian_identity,
                shell: Identity {
                    pid: shell_pid,
                    start: shell_start,
                },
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
            let lists = processes::lists(
                &before,
                &after,
                root_text,
                root_text,
                request.shell,
                &required,
            )
            .map_err(|error| overall.fail(error.to_string()))?;
            let mut renderers = Vec::new();
            if reload {
                for process in lists
                    .tree
                    .iter()
                    .filter(|process| process.name.eq_ignore_ascii_case(engine.image))
                {
                    let start = process.start.map_err(|error| {
                        overall.fail(format!("{} OS {}", error.call, error.number))
                    })?;
                    let kind = match engine::process_type(process.pid, start) {
                        Ok(kind) => kind,
                        Err(error) => {
                            checks.push(Check::new(
                                "HELD_ENGINE_QUERY",
                                Status::CouldNotJudge,
                                error.to_string(),
                            ));
                            return Ok(());
                        }
                    };
                    types.push(json!({"pid":process.pid,"start":start.to_string(),"type":kind}));
                    if kind.as_deref() == Some("renderer") {
                        renderers.push(Identity {
                            pid: process.pid,
                            start,
                        });
                    }
                }
                if renderers.is_empty() {
                    checks.push(Check::new(
                        "HELD_RENDERERS",
                        Status::CouldNotJudge,
                        "no renderer identity was collected",
                    ));
                    return Ok(());
                }
            }
            end::through_handle(helpers[0].process(), 0, &overall)?;
            app.wait_event(
                "shell",
                "core.lost",
                |line| line["f"]["generation"] == 1,
                &overall,
            )?;
            let press = page.press(&second, "play", &mut guardian, &overall)?;
            let freq = client::hello(&overall)?.qpc_frequency as u64;
            let since_press = || -> utai_harness::Result<i128> {
                let now = client::qpc(&overall)?;
                Ok(sound::counter_ns(now as u64, freq)
                    .map_err(|error| overall.fail(error.to_string()))?
                    - sound::counter_ns(press as u64, freq)
                        .map_err(|error| overall.fail(error.to_string()))?)
            };
            // The press returns when the control was invoked, before the page has sent its request. Ending the page
            // then leaves no held request to drop, so wait until the page shows the request without an answer, and a
            // little longer, which makes it likely to wait in the shell. Whether it did is judged from the old page's
            // end counts; a request answered while core is away (a failure read within four seconds) is a finding.
            let sent = overall.capped(
                "held request",
                "page shows its request without an answer",
                Duration::from_secs(2),
            );
            let mut in_flight = String::new();
            while in_flight != "1" && !sent.remaining().is_zero() {
                in_flight = page.read(&second, "in-flight", &overall)?;
                if in_flight != "1" {
                    let _ = sent.pause();
                }
            }
            if in_flight != "1" {
                let failure = page.read(&second, "failure", &overall)?;
                checks.push(answered(&failure, since_press()?).unwrap_or_else(|| {
                    Check::new(
                        "HELD_REQUEST_SENT",
                        Status::CouldNotJudge,
                        format!("the page showed {in_flight:?} requests without an answer, not one, within two seconds"),
                    )
                }));
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
            // A request that the shell refuses at once is not counted at the page's end either: look once more.
            let failure = page.read(&second, "failure", &overall)?;
            if let Some(check) = answered(&failure, since_press()?) {
                checks.push(check);
                return Ok(());
            }
            // When the kit first saw the old w2 page's end, if that was before the last renderer end.
            let mut seen_end = None;
            if reload {
                // Newest first: w2 opened after main, so its renderer is the newer one and the held page ends at once.
                renderers.sort_by_key(|identity| std::cmp::Reverse(identity.start));
                // The shell writes one loss line per window; lines from before the first end do not count.
                let losses = |lines: &[Line]| {
                    lines
                        .iter()
                        .filter(|line| {
                            line.value["evt"] == "shell.rendererGone"
                                && line.value["f"]["kind"] == "renderProcessExited"
                        })
                        .count()
                };
                let losses_before = losses(&app.logs("shell", &overall)?);
                for (ended, process) in renderers.iter().enumerate() {
                    if ended > 0 {
                        // One at a time, so that this case tests held requests and nothing else: renderers of
                        // covered windows that end close together are the stacked-reload case's (drill-kit.md). The
                        // next one ends after as many new loss lines as renderers ended so far, and one second more.
                        // Without them after five seconds (a renderer that serves no window, or a slow shell) the
                        // ends go on, and the old w2 page's end is judged below as before.
                        let reported = overall.capped(
                            "renderer ends",
                            "shell.rendererGone for each ended renderer",
                            Duration::from_secs(5),
                        );
                        while !reported.remaining().is_zero() {
                            let lines = app.logs("shell", &reported)?;
                            if seen_end.is_none()
                                && lines.iter().any(|line| {
                                    line.value["evt"] == "page.replaced"
                                        && line.value["f"]["view"] == "w2:1"
                                })
                            {
                                seen_end = Some(client::qpc(&reported)?);
                            }
                            if losses(&lines) >= losses_before + ended {
                                break;
                            }
                            let _ = reported.pause();
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    end::by_guardian(
                        &mut guardian,
                        process.pid,
                        &process.start.to_string(),
                        Some(1),
                        &overall,
                    )?;
                }
            } else {
                page.close(
                    &second,
                    Identity {
                        pid: shell_pid,
                        start: shell_start,
                    },
                    &mut guardian,
                    &overall,
                )?;
            }
            let drop_wait = overall.capped(
                "held page end",
                "old w2 page-end event",
                Duration::from_secs(5),
            );
            let dropped = if reload {
                app.wait_event(
                    "shell",
                    "page.replaced",
                    |line| line["f"]["view"] == "w2:1",
                    &drop_wait,
                )
            } else {
                app.wait_event(
                    "shell",
                    "window.closed",
                    |line| line["f"]["window"] == "w2",
                    &drop_wait,
                )
            };
            let arrival = match seen_end {
                Some(arrival) => arrival,
                None => client::qpc(&overall)?,
            };
            elapsed = Some(
                sound::counter_ns(arrival as u64, freq)
                    .map_err(|error| overall.fail(error.to_string()))?
                    - sound::counter_ns(press as u64, freq)
                        .map_err(|error| overall.fail(error.to_string()))?,
            );
            if let Err(error) = dropped
                && elapsed.is_some_and(|elapsed| elapsed <= 4_000_000_000)
            {
                return Err(error);
            }
            helpers.push(start_helper(2)?);
            app.wait_event(
                "shell",
                "core.connected",
                |line| line["f"]["generation"] == 2,
                &overall,
            )?;
            let ready = overall.capped(
                "main after reconnect",
                "measured page clock",
                Duration::from_secs(30),
            );
            clock(&mut page, &main, &ready)?;
            page.press(&main, "play", &mut guardian, &overall)?;
            let playing = overall.capped(
                "main after held page",
                "playing reading from notice",
                Duration::from_secs(15),
            );
            loop {
                if matches!(
                    readings::transport(&page.read(&main, "transport", &playing)?)
                        .map_err(|error| playing.fail(error.to_string()))?,
                    readings::Transport::Known {
                        state: readings::State::Playing,
                        ..
                    }
                ) {
                    break;
                }
                playing.pause()?;
            }
            held_sets.push(HeldMembers::capture(
                &mut guardian,
                &shell_members(description, 2),
                &overall,
            )?);
            pre_end = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
            ending = now_ms();
            page.close(
                &main,
                Identity {
                    pid: shell_pid,
                    start: shell_start,
                },
                &mut guardian,
                &overall,
            )?;
            app.wait_event(
                "guardian",
                "proc.ended",
                |line| {
                    line["f"]["pid"].as_u64() == Some(u64::from(shell_pid))
                        && line["f"]["exitCode"] == "0x00000000"
                },
                &overall,
            )?;
            if app.guardian.process().wait(&overall)? != 0 {
                return Err(overall.fail("guardian did not exit zero after shell close"));
            }
            completed = true;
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
            "held-page case panicked",
        )),
    }
    let cleanup = Deadline::after(
        "held cleanup",
        "owned processes and evidence",
        Duration::from_secs(20),
    );
    if app.guardian.process().exit_code(&cleanup)?.is_none() {
        ending = now_ms();
        app.end(&cleanup)?;
    }
    if let Err(error) = page.finish(&cleanup) {
        findings.push(utai_harness::finding::Finding::new(
            "DRIVER_END",
            error.to_string(),
        ));
    }
    for helper in &helpers {
        end::through_handle(helper.process(), 0, &cleanup)?;
    }
    for held in &held_sets {
        let survivors = held.wait_ended(&HeldMembers::after_guardian_deadline(&cleanup))?;
        findings.extend(utai_harness::smoke::survivor_findings(
            &survivors
                .iter()
                .map(|member| member.identity())
                .collect::<Vec<_>>(),
        ));
    }
    let remaining = processes::scan_until_empty(
        root_text,
        root_text,
        &required,
        &Deadline::after(
            "held root scan",
            "no app process remains",
            Duration::from_secs(10),
        ),
    )
    .map_err(|error| cleanup.fail(error.to_string()))?;
    let guardian_identity = Identity {
        pid: app.guardian.process().pid,
        start: app
            .guardian
            .process()
            .creation_time(&cleanup)?
            .parse()
            .map_err(|_| cleanup.fail("guardian identity invalid"))?,
    };
    let request = processes::Request {
        root: root_text,
        base: root_text,
        guardian: guardian_identity,
        shell: Identity {
            pid: shell_pid,
            start: shell_start,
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
    findings.extend(shell_only_audit(&root, &app, &cleanup)?);
    let filtered: Vec<_> = lines
        .iter()
        .filter(|line| {
            !(line.value["evt"] == "core.lost" && line.value["f"]["generation"] == 1)
                && !(reload
                    && line.value["evt"] == "shell.rendererGone"
                    && line.value["f"]["kind"] == "renderProcessExited")
        })
        .cloned()
        .collect();
    findings.extend(app_judge::events(&filtered, ending));
    let (pins, versions) =
        app_judge::engine_checks(&lines, root_text, env!("CARGO_PKG_VERSION"), &engine.pins);
    checks.extend(pins);
    if completed {
        checks.extend(judge(&lines, reload, elapsed));
    }
    let mut sizes = Vec::new();
    let mut link_rows = Vec::new();
    let mut page_records = Vec::new();
    let mut not_asked = vec![
        "core and audio logs: shell-only plan",
        "test client to core: stand-in serves shell only",
        "sound: no audio process",
        "byte budget: no tap",
    ];
    let reached = !checks.iter().any(|check| check.code == "HELD_REQUEST_SENT");
    if completed && reached && elapsed.is_some_and(|elapsed| elapsed <= 4_000_000_000) {
        let pages = if reload {
            vec![
                page_links::PageExpected::new("main", 1, 1, &["shell.qpcSync", "shell.openWindow"]),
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
                page_links::PageExpected::new("w2", 1, 1, &["shell.qpcSync", "transport.command"]),
                page_links::PageExpected::new("w2", 1, 2, &["shell.qpcSync"]),
            ]
        } else {
            vec![
                page_links::PageExpected::new(
                    "main",
                    1,
                    1,
                    &[
                        "shell.qpcSync",
                        "shell.openWindow",
                        "transport.command",
                        "transport.stateChanged",
                    ],
                ),
                page_links::PageExpected::new("w2", 1, 1, &["shell.qpcSync", "transport.command"]),
            ]
        };
        let judged = stand_in_verdict(
            &lines,
            &helpers,
            StandInExpected {
                first_helper: &["session.hello"],
                later_helpers: &[
                    "session.hello",
                    "transport.command",
                    "transport.stateChanged",
                ],
                guardian: if reload {
                    &["session.hello", "diag.jobMembers", "diag.kill"]
                } else {
                    &["session.hello", "diag.jobMembers"]
                },
                pages,
                unexpected_peer: (
                    "HELD_UNEXPECTED_PEER",
                    "shell counts name neither owned stand-in identity",
                ),
            },
            held_sets
                .iter()
                .map(|held| held.members.len())
                .max()
                .unwrap_or(0) as u64,
            &cleanup,
        )?;
        sizes = judged.sizes;
        link_rows = judged.links;
        page_records = judged.pages;
        findings.extend(judged.findings);
    } else {
        not_asked.push(if reached {
            "final link/page verdict: held interval could not be established"
        } else {
            "final link/page verdict: the held request had not reached the shell"
        });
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
    let mut result = json!({"runId":run,"case":if reload{"held-reload"}else{"held-close"},"exitCode":exit_code,"checks":checks.iter().map(|check|json!({"code":check.code,"result":match check.status{Status::Pass=>"pass",Status::Finding=>"finding",Status::CouldNotJudge=>"could not judge"},"detail":check.detail})).collect::<Vec<_>>(),"findings":findings.iter().map(|finding|finding.json()).collect::<Vec<_>>(),"notAsked":not_asked,"heldElapsedNsUpperBound":elapsed.map(|value|value.to_string()),"timingBasis":"program arrival of old page-end log line","seconds":{"heldCase":started.elapsed().as_secs_f64()},"sizes":sizes,"links":link_rows,"pages":page_records,"pinVersions":versions,"processTypes":types,"survivors":remaining.iter().map(|process|json!({"pid":process.pid,"start":process.start.ok().map(|value|value.to_string())})).collect::<Vec<_>>()});
    app_judge::record_shell(&mut result, description.name);
    let mut file = fs::File::create_new(media.join("result.json"))
        .map_err(|error| cleanup.os("CreateFileW held result", error))?;
    file.write_all(
        serde_json::to_string_pretty(&result)
            .map_err(|_| cleanup.fail("encode held result"))?
            .as_bytes(),
    )
    .map_err(|error| cleanup.os("WriteFile held result", error))?;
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

/// The log audit of a shell-only start: the guardian's and the shell's own logs, and the guardian's and the shell's
/// streams. The held and stacked cases share it.
pub(crate) fn shell_only_audit(
    root: &std::path::Path,
    app: &utai_harness::run::App,
    wait: &utai_harness::Deadline,
) -> utai_harness::Result<Vec<utai_harness::finding::Finding>> {
    use utai_harness::audit;
    let mut process_logs = Vec::new();
    for (name, event) in [
        ("guardian", "guardian.started"),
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
    }
    let streams = vec![
        audit::guardian_stream(root, "stdout", &app.folder.run, wait)?,
        audit::guardian_stream(root, "stderr", &app.folder.run, wait)?,
        audit::child_stream(
            root,
            "shell",
            &app.folder.run,
            audit::StreamPolicy::Shell,
            wait,
        )?,
    ];
    Ok(audit::check(&process_logs, &streams))
}

/// What the final link and page verdict of a start with the stand-in core expects.
pub(crate) struct StandInExpected<'a> {
    /// The methods that the first stand-in link must carry.
    pub first_helper: &'a [&'a str],
    /// The methods that each later stand-in link must carry.
    pub later_helpers: &'a [&'a str],
    /// The methods of the guardian-test link.
    pub guardian: &'a [&'a str],
    pub pages: Vec<crate::page_links::PageExpected>,
    /// The code and detail of a shell count that names no owned stand-in identity.
    pub unexpected_peer: (&'static str, &'static str),
}
/// The size rows, link rows, page records and findings of that verdict.
pub(crate) struct StandInVerdict {
    pub sizes: Vec<serde_json::Value>,
    pub links: Vec<serde_json::Value>,
    pub pages: Vec<serde_json::Value>,
    pub findings: Vec<utai_harness::finding::Finding>,
}
/// The final link and page verdict of a start whose core is the stand-in: the shell's core link is judged as the
/// `shell<->stand-in-core` pair under the core-shell rule. `members` is the largest held member count. The held and
/// stacked cases share it.
pub(crate) fn stand_in_verdict(
    lines: &[Line],
    helpers: &[utai_harness::end::ManagedProcess],
    expected: StandInExpected,
    members: u64,
    wait: &utai_harness::Deadline,
) -> utai_harness::Result<StandInVerdict> {
    use crate::page_links;
    use utai_harness::{
        finding::Finding,
        verdict::{self, ExpectedEnd, Pair},
    };
    let pair = Pair::new("shell", "stand-in-core");
    let mut table = page_links::table();
    let rule = table[&Pair::new("core", "shell")].clone();
    table.insert(pair.clone(), rule);
    let mut ends_expected = Vec::new();
    for (index, helper) in helpers.iter().enumerate() {
        let mut end = ExpectedEnd::new("shell", "stand-in-core", "shell", helper.process().pid);
        end.required = Some(page_links::required(if index == 0 {
            expected.first_helper
        } else {
            expected.later_helpers
        }));
        ends_expected.push(end);
    }
    let mut guardian_end = ExpectedEnd::new("guardian", "test", "guardian", std::process::id());
    guardian_end.required = Some(page_links::required(expected.guardian));
    ends_expected.push(guardian_end);
    let pages =
        page_links::read(lines, &expected.pages).map_err(|error| wait.fail(error.to_string()))?;
    let mut ends = verdict::read(lines, &ends_expected);
    let mut findings = Vec::new();
    for end in &mut ends {
        if end.pair.as_ref() == Some(&Pair::new("core", "shell")) {
            if helpers
                .iter()
                .any(|helper| end.peer_pid == Some(helper.process().pid))
            {
                end.pair = Some(pair.clone());
            } else {
                let (code, detail) = expected.unexpected_peer;
                findings.push(Finding::new(code, detail));
            }
        }
    }
    ends_expected.extend(pages.expected);
    ends.extend(pages.ends);
    findings.extend(pages.findings);
    let judged = verdict::judge(
        &ends,
        &ends_expected,
        &table,
        &verdict::Context {
            tap_frames: 0,
            path_json_bytes: 0,
            members,
        },
        wait,
    )?;
    findings.extend(
        judged
            .findings
            .into_iter()
            .filter(|finding| finding.code != "LINK_BUDGET_INPUT"),
    );
    Ok(StandInVerdict {
        sizes: judged.rows,
        links: judged.links,
        pages: pages.records,
        findings,
    })
}
