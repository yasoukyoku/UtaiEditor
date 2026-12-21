// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure rules over application log evidence, shared by live and saved runs.
use crate::{
    Check, Status,
    application::{Engine, PinRule},
    processes,
};
use serde_json::{Value, json};
use utai_harness::{finding::Finding, logs::Line, smoke, verdict};
pub struct LogJudgement {
    pub checks: Vec<Check>,
    pub findings: Vec<Finding>,
    pub versions: Vec<Value>,
}
pub fn ordinary_audio(lines: &[Line]) -> Check {
    Check::new(
        "AUDIO_ORDINARY",
        if lines.iter().any(|line| {
            line.value["evt"] == "audio.started" && line.value["f"].get("leakSamples").is_some()
        }) {
            Status::Finding
        } else {
            Status::Pass
        },
        "ordinary audio must not report the leaking-build flag",
    )
}
pub fn logs(
    lines: &[Line],
    processes: &[utai_harness::audit::ProcessLog],
    streams: &[utai_harness::audit::Streams],
    root: &str,
    version: &str,
    ending: i64,
    engine: Option<&Engine>,
) -> LogJudgement {
    let mut findings = utai_harness::audit::check(processes, streams);
    findings.extend(events(lines, ending));
    let mut checks = vec![startup(lines, &["core", "audio", "shell"])];
    let mut versions = Vec::new();
    if let Some(engine) = engine {
        let (found, pin_versions) = engine_checks(lines, root, version, &engine.pins);
        checks.extend(found);
        versions = pin_versions;
    }
    LogJudgement {
        checks,
        findings,
        versions,
    }
}
pub fn startup(lines: &[Line], instances: &[&str]) -> Check {
    let guardian: Vec<_> = lines
        .iter()
        .filter(|line| line.value["role"] == "guardian")
        .collect();
    let mut previous_ready = None;
    let mut valid = true;
    for instance in instances {
        let started: Vec<_> = guardian
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                line.value["evt"] == "proc.started" && line.value["f"]["instance"] == *instance
            })
            .map(|(index, _)| index)
            .collect();
        let ready = guardian.iter().position(|line| {
            line.value["evt"] == "proc.ready" && line.value["f"]["instance"] == *instance
        });
        if started.len() != 1
            || ready.is_none()
            || started
                .first()
                .zip(ready)
                .is_none_or(|(start, ready)| *start >= ready)
            || previous_ready
                .zip(started.first())
                .is_some_and(|(previous, start)| previous >= *start)
        {
            valid = false;
        }
        previous_ready = ready;
    }
    Check::new(
        "START_ORDER",
        if valid { Status::Pass } else { Status::Finding },
        "guardian starts each planned program only after the preceding program is ready",
    )
}
fn data_folders(fields: &Value, root: &str, user_data: &str) -> Check {
    let detail = "electron pin: engine, versions and data folders match the plan";
    let [
        Some(engine),
        Some(loaded),
        Some(bundled),
        Some(actual),
        Some(expected),
        Some(crash),
    ] = [
        "engine",
        "loadedVersion",
        "bundledVersion",
        "userDataFolder",
        "expectedUserDataFolder",
        "crashDumpFolder",
    ]
    .map(|key| fields[key].as_str())
    else {
        return Check::new("SHELL_PIN_FOLDERS", Status::CouldNotJudge, detail);
    };
    let planned = format!("{root}/{user_data}");
    let relative = |path| processes::relative(path, root, root).ok().flatten();
    let folder = relative(&planned);
    check(
        "SHELL_PIN_FOLDERS",
        engine == "electron"
            && loaded == bundled
            && folder.is_some()
            && relative(actual) == folder
            && relative(expected) == folder
            && processes::relative(crash, &planned, root)
                .ok()
                .flatten()
                .is_some(),
        detail,
    )
}

pub fn pins(lines: &[Line], root: &str, version: &str, rule: &PinRule) -> (Vec<Check>, Vec<Value>) {
    let reports: Vec<_> = lines
        .iter()
        .filter(|line| line.value["evt"] == "shell.pinCheck")
        .collect();
    if reports.is_empty() {
        return (
            vec![Check::new(
                "SHELL_PIN_MISSING",
                Status::CouldNotJudge,
                "shell engine pin report is missing",
            )],
            vec![],
        );
    }
    let runtime = format!("{root}/app/{version}/webview2");
    let mut checks = Vec::new();
    let mut versions = Vec::new();
    for report in reports {
        let fields = &report.value["f"];
        checks.push(Check::new(
            "SHELL_PIN_OK",
            if fields["ok"] == true {
                Status::Pass
            } else {
                Status::Finding
            },
            "shell.pinCheck ok must be true",
        ));
        match rule {
            PinRule::DataFolder { user_data } => checks.push(data_folders(fields, root, user_data)),
            PinRule::ModulePaths => {
                let paths = fields["loadedModulePaths"].as_array();
                let good = paths.is_some_and(|paths| {
                    !paths.is_empty()
                        && paths.iter().all(|path| {
                            path.as_str().is_some_and(|path| {
                                processes::relative(path, &runtime, root)
                                    .ok()
                                    .flatten()
                                    .is_some()
                            })
                        })
                });
                checks.push(Check::new(
                    "SHELL_PIN_PATHS",
                    if good {
                        Status::Pass
                    } else if paths.is_none() {
                        Status::CouldNotJudge
                    } else {
                        Status::Finding
                    },
                    "engine module images lie in app/version/webview2",
                ));
            }
        }
        versions.push(json!({"engine":fields["engine"],"loadedVersion":fields["loadedVersion"],"bundledVersion":fields["bundledVersion"]}));
    }
    (checks, versions)
}

/// The checks of the shell's engine in the log of one start: the pins, and for shell B, whose pin rule is its data
/// folder, `accessibility` beside them. The log judgement of the application runs and the engine cases, the crash case,
/// the held cases and each stacked round all ask through this one function, so that its test covers what each of them
/// asks; that the crash case, the held cases and the stacked rounds call it shows only in their live runs.
pub fn engine_checks(
    lines: &[Line],
    root: &str,
    version: &str,
    rule: &PinRule,
) -> (Vec<Check>, Vec<Value>) {
    let (mut checks, versions) = pins(lines, root, version, rule);
    if matches!(rule, PinRule::DataFolder { .. }) {
        checks.push(accessibility(lines));
    }
    (checks, versions)
}

/// Shell B turns on the pages' accessibility tree itself, once the engine is ready and before its first window; the
/// kit gives it no switch. The shell's first `shell.accessibility` line must come before its first `window.opened`
/// and name `nativeAPIs` and `webContents` among its `features`; the platform may have turned on more. A start that
/// opened no window cannot show that order and fails too. The detail carries the features that were read.
pub fn accessibility(lines: &[Line]) -> Check {
    const CODE: &str = "SHELL_ACCESSIBILITY";
    let shell: Vec<_> = lines
        .iter()
        .filter(|line| line.value["role"] == "shell")
        .collect();
    let Some(at) = shell
        .iter()
        .position(|line| line.value["evt"] == "shell.accessibility")
    else {
        return Check::new(
            CODE,
            Status::Finding,
            "the shell logged no shell.accessibility; it must name nativeAPIs and webContents before the first window.opened",
        );
    };
    let line = shell[at];
    let features = &line.value["f"]["features"];
    let held = ["nativeAPIs", "webContents"].iter().all(|needed| {
        features.as_array().is_some_and(|features| {
            features
                .iter()
                .any(|feature| feature.as_str() == Some(*needed))
        })
    });
    let opened = shell
        .iter()
        .position(|line| line.value["evt"] == "window.opened");
    let (first, order) = match opened {
        None => (false, "with no window.opened"),
        Some(opened) if at < opened => (true, "before the first window.opened"),
        Some(_) => (false, "after the first window.opened"),
    };
    check(
        CODE,
        first && held,
        &format!(
            "shell.accessibility at {}:{} {order}, features {features}; it must come before the first window.opened and name nativeAPIs and webContents",
            line.file, line.number
        ),
    )
}

pub fn events(lines: &[Line], ending_unix_ms: i64) -> Vec<Finding> {
    let mut findings = smoke::event_findings(lines, ending_unix_ms);
    for line in lines {
        let event = line.value["evt"].as_str().unwrap_or("");
        let before = line.value["t"]
            .as_str()
            .and_then(verdict::timestamp_ms)
            .is_none_or(|time| time - 62_135_596_800_000 <= ending_unix_ms);
        let lost = matches!(
            event,
            "core.lost"
                | "core.notSent"
                | "page.batchesLost"
                | "page.messageDropped"
                | "page.notReached"
        ) || (event == "shell.rendererGone"
            && matches!(
                line.value["f"]["kind"].as_str(),
                Some("browserProcessExited" | "renderProcessExited")
            ));
        if (event == "shell.uiAudioEmitted" || (before && lost))
            && !findings.iter().any(|finding| {
                finding.file.as_deref() == Some(&line.file) && finding.line == Some(line.number)
            })
        {
            findings.push(
                Finding::new(
                    if event == "shell.uiAudioEmitted" {
                        "SHELL_UI_AUDIO"
                    } else {
                        "SHELL_LINK_LOSS"
                    },
                    "unexpected shell or page event",
                )
                .location(&line.file, line.number, "evt"),
            );
        }
    }
    findings
}

pub fn guardian_cleanup(activity_succeeded: bool, still_running: bool) -> Check {
    Check::new(
        "GUARDIAN_LEFT_ALIVE",
        if activity_succeeded && still_running {
            Status::Finding
        } else {
            Status::Pass
        },
        "guardian is still running after successful activity",
    )
}

pub fn playing_failure(audio: &[Line], failure: &str) -> Option<Check> {
    if let Some(line) = audio
        .iter()
        .find(|line| line.value["evt"] == "stream.openFailed")
    {
        let code = line.value["code"]
            .as_str()
            .or_else(|| line.value["f"]["error"]["code"].as_str())
            .unwrap_or("not reported");
        return Some(Check::new(
            "SOUND_OPEN_FAILED",
            Status::Finding,
            format!(
                "stream.openFailed code {code} at {}:{}",
                line.file, line.number
            ),
        ));
    }
    if failure != "none" {
        let code = crate::readings::failure(failure)
            .ok()
            .flatten()
            .map_or_else(|| "unreadable failure code".into(), |value| value.code);
        return Some(Check::new(
            "PAGE_PLAY_FAILED",
            Status::Finding,
            format!("page failure code {code} while waiting for playing"),
        ));
    }
    None
}
/// Different links, details, keys and identities must retain their evidence.
pub fn deduplicate(findings: &mut Vec<Finding>) {
    let mut unique = Vec::new();
    findings.retain(|finding| {
        if unique.contains(finding) {
            false
        } else {
            unique.push(finding.clone());
            true
        }
    });
}

/// Last planned timeout plus a margin, measured from guardian launch.
pub fn readiness_limit_ms(programs: &[utai_harness::plan::Program]) -> u64 {
    programs.iter().fold(15_000_u64, |total, program| {
        total.saturating_add(program.ready_timeout_ms)
    })
}

/// A plain guardian is missing build evidence, before child readiness is awaited.
pub fn diagnostic_build(lines: &[Line]) -> Option<Check> {
    lines
        .iter()
        .find(|line| {
            line.value["evt"] == "guardian.started" && line.value["f"]["diagnostics"] == false
        })
        .map(|_| {
            Check::new(
                "COULD_NOT_BEGIN",
                Status::CouldNotJudge,
                "guardian.started diagnostics is false; rebuild guardian with --features diag",
            )
        })
}

pub fn start_exit(checks: &[Check], findings: &[Finding]) -> u8 {
    if checks.iter().any(|check| check.code == "COULD_NOT_BEGIN") {
        3
    } else if !findings.is_empty() || checks.iter().any(|check| check.status == Status::Finding) {
        1
    } else if checks
        .iter()
        .any(|check| check.status == Status::CouldNotJudge)
    {
        4
    } else {
        0
    }
}

/// Identify a planned child without readiness and link to its retained raw log evidence.
pub fn not_ready(programs: &[utai_harness::plan::Program], lines: &[Line], error: &str) -> Check {
    let ended = lines
        .iter()
        .skip_while(|line| line.value["evt"] != "guardian.started")
        .find(|line| {
            matches!(
                line.value["evt"].as_str(),
                Some("proc.ended" | "proc.readyTimeout")
            ) && programs
                .iter()
                .any(|program| line.value["f"]["instance"] == program.instance)
        });
    let child = ended
        .and_then(|line| line.value["f"]["instance"].as_str())
        .or_else(|| {
            programs
                .iter()
                .find(|program| {
                    program.ready_event.as_ref().is_some_and(|event| {
                        !lines.iter().any(|line| {
                            line.value["role"] == program.role && line.value["evt"] == *event
                        })
                    })
                })
                .map(|program| program.instance.as_str())
        })
        .unwrap_or("guardian");
    let mut check = Check::new(
        "APP_NOT_READY",
        Status::Finding,
        format!(
            "planned child {child} did not become ready: {error}; last lines in startup-failure.json"
        ),
    );
    check.numbers = json!({"child":child,"ended":ended.map(|line|json!({"file":line.file,"line":line.number,"exitCode":line.value["f"]["exitCode"]})),"lastLines":lines.iter().filter(|line|line.value["role"]==child).rev().take(10).map(|line|json!({"file":line.file,"line":line.number,"event":line.value["evt"]})).collect::<Vec<_>>(),"evidence":"startup-failure.json"});
    check
}

pub fn start_expectation(mode: &str, result: &Value) -> bool {
    if result["exitCode"] == 3 {
        return false;
    }
    if mode == "control" {
        return result["checks"].as_array().is_some_and(|checks| {
            checks
                .iter()
                .any(|check| check["code"] == "CONTROL_LEAK" && check["result"] == "pass")
        });
    }
    result["findings"].as_array().is_some_and(Vec::is_empty)
        && !result["checks"]
            .as_array()
            .is_some_and(|checks| checks.iter().any(|check| check["result"] == "finding"))
}
pub fn record_shell(result: &mut Value, name: &str) {
    result["shell"] = json!(name);
}
pub fn run_summary(starts: &[Value], shell: &str) -> Value {
    let exits: Vec<_> = starts
        .iter()
        .map(|start| start["exitCode"].as_u64().unwrap_or(4))
        .collect();
    let exit = if exits.contains(&1) {
        1
    } else if exits.contains(&3) {
        3
    } else if exits.contains(&4) {
        4
    } else {
        0
    };
    let mut summary = json!({"starts":starts,"expectationMet":!starts.is_empty() && starts.iter().all(|start|start["expectationMet"]==true),"exitCode":exit});
    record_shell(&mut summary, shell);
    summary
}

fn check(code: &'static str, good: bool, detail: &str) -> Check {
    Check::new(
        code,
        if good { Status::Pass } else { Status::Finding },
        detail,
    )
}
pub fn page_windows(ids: &std::collections::BTreeSet<String>) -> Check {
    check(
        "PAGE_WINDOWS",
        *ids == std::collections::BTreeSet::from(["main".into(), "w2".into(), "w3".into()]),
        "three pages identify main, w2 and w3",
    )
}
pub fn engine_images(
    tree: &[processes::Process],
    shell: processes::Identity,
    image: &str,
    runtime: &str,
    root: &str,
) -> Check {
    let mut count = 0;
    let mut inside = true;
    for process in tree
        .iter()
        .filter(|p| processes::engine_process(p, shell, image))
    {
        count += 1;
        inside &= process.image.as_ref().is_ok_and(|path| {
            processes::relative(path, runtime, root)
                .ok()
                .flatten()
                .is_some()
        });
    }
    check(
        "ENGINE_IMAGES",
        count > 0 && inside,
        &format!("all engine images must lie in bundled runtime (count {count})"),
    )
}
pub fn page_reading(code: &'static str, text: &str) -> Check {
    let good = match code {
        "PAGE_PLAYING" | "ENGINE_PAGE_PLAYING" => crate::application::is_playing(text),
        "PAGE_STOPPED" => text == "stopped at frame 0",
        "PAGE_EXPORT" => crate::application::is_export_complete(text),
        "PAGE_FAILURE" => text == "none",
        _ => false,
    };
    check(code, good, "page reading matches the expected state")
}
pub fn tap_export(tap: &utai_harness::wav::Wav, export: &utai_harness::wav::Wav) -> Check {
    check(
        "TAP_EXPORT_BITS",
        tap.rate == export.rate && tap.bits.iter().zip(&export.bits).all(|(a, b)| a == b),
        "tap and export agree wherever both contain frames",
    )
}
pub fn windows_ended(windows: &[crate::desktop::Window], shell: u32) -> Check {
    check(
        "WINDOWS_ENDED",
        windows.iter().all(|window| window.pid != shell),
        "no shell window remains after guardian end",
    )
}
pub fn window_handle(
    before: &[String],
    after: &[String],
    old: &crate::readings::Window,
    new: &crate::readings::Window,
) -> Check {
    check(
        "ENGINE_WINDOW_HANDLE",
        before == after && old == new,
        "renderer reload preserves the handle, window id, kind and parameters",
    )
}
