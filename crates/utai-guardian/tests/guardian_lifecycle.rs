// SPDX-License-Identifier: GPL-3.0-or-later
#[path = "../../../workers/test-child/tests/support/debug_privilege.rs"]
mod debug_privilege;
mod support;
use serde_json::json;
use std::{
    fs,
    os::windows::process::CommandExt,
    sync::PoisonError,
    time::{Duration, Instant},
};
use support::*;
use utai_ipc::SendError;
use utai_protocol::{constants::*, runtime::decode, types::ProcEnded};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

#[test]
fn end_decoding_uses_process_handles_and_session_done() {
    let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
    let test = Test::new(60);
    let access_violation = ("0xC0000005", "STATUS_ACCESS_VIOLATION");
    let stack_overflow = ("0xC00000FD", "STATUS_STACK_OVERFLOW");
    let fast_fail = ("0xC0000409", "STATUS_STACK_BUFFER_OVERRUN");
    // How each trigger of test-child ends (docs/dev/crash-capture.md).
    let cases = [
        ("av", "accessViolation", access_violation),
        ("stack", "stackOverflow", stack_overflow),
        ("stack-thread", "stackOverflow --thread", stack_overflow),
        (
            "heap",
            "heapCorruption",
            ("0xC0000374", "STATUS_HEAP_CORRUPTION"),
        ),
        ("fast", "fastFail --code 2", fast_fail),
        ("abort", "abort", fast_fail),
        ("purecall", "purecall", fast_fail),
        ("invalid", "invalidParameter", fast_fail),
        ("cpp", "cppException", ("0xE06D7363", "MSVC_CPP_EXCEPTION")),
        ("cpp-again", "cppException --rethrow", fast_fail),
        ("cpp-thread", "cppException --thread", fast_fail),
        ("rust-abort", "rustAbort", fast_fail),
    ];
    let mut children: Vec<_> = cases
        .iter()
        .map(|(instance, trigger, _)| {
            entry(instance, &trigger.split(' ').collect::<Vec<_>>(), false)
        })
        .collect();
    // Windows changes how the heap of a program works that corrupted it three times in an hour, and it tells programs
    // apart by their path. So this process is one of a copy that never ran.
    let copies = std::env::temp_dir().join(format!(
        "uh-{}",
        &utai_ipc::RunId::generate().unwrap().as_str()[..8]
    ));
    fs::create_dir(&copies).unwrap();
    let copy = copies.join("test-child.exe");
    fs::copy(test_child(), &copy).unwrap();
    let heap = children
        .iter_mut()
        .find(|child| child["instance"] == "heap");
    heap.unwrap()["exe"] = json!(copy);
    let mut missing = entry("missing-dll", &[], false);
    missing["exe"] = json!(test_program("test-missing-dll.exe"));
    children.push(missing);
    children.push(entry("panic", &["panic"], false));
    children.push(entry("seven", &["exitCode", "7"], false));
    children.push(entry("done", &["connect", "--done-after-ms", "200"], true));
    children.push(entry(
        "silent",
        &["connect", "--exit-after-ms", "200"],
        true,
    ));
    let app = App::start(&test, children, false);
    assert!(app.process.wait(&test, Duration::from_secs(45)).success());
    for (instance, trigger, (code, name)) in cases {
        let f = ended_fields(&app, instance);
        assert_eq!(f["exitCode"], code, "{f}");
        assert_eq!(f["exitCodeName"], name, "{f}");
        assert_eq!(f["endClass"], "nativeCrash", "{f}");
        // The process came as far as the crash.
        let output = app.output(instance);
        let named = output.lines().any(|line| {
            line.strip_prefix("out trigger ")
                .and_then(|line| line.split_once(' '))
                .is_some_and(|(_, named)| named == trigger)
        });
        assert!(named, "{instance}: {output}");
    }
    let missing = ended_fields(&app, "missing-dll");
    assert_eq!(missing["exitCode"], "0xC0000135");
    assert_eq!(missing["exitCodeName"], "STATUS_DLL_NOT_FOUND");
    assert_eq!(missing["endClass"], "nativeCrash");
    // A panic is no crash of Windows, but the process ends with the code of the standard library for it. A program that
    // gives up ends with an error.
    for (instance, code, name, class) in [
        ("panic", "0x00000065", "RUST_PANIC_EXIT", "nativeCrash"),
        ("seven", "0x00000007", "unknown", "errorExit"),
    ] {
        let f = ended_fields(&app, instance);
        assert_eq!(f["exitCode"], code, "{f}");
        assert_eq!(f["exitCodeName"], name, "{f}");
        assert_eq!(f["endClass"], class, "{f}");
    }
    assert_eq!(ended_fields(&app, "done")["endClass"], "cleanExit");
    assert_eq!(ended_fields(&app, "silent")["endClass"], "silentExit");
    test.check();
    app.cleanup();
    remove_folder(&copies);
}
#[test]
fn an_end_with_a_code_that_is_neither_zero_nor_a_crash_is_an_error_exit_without_a_record() {
    let test = Test::new(60);
    let codes = [
        // Of diag.kill and of the Task Manager.
        DIAG_KILL_DEFAULT_EXIT_CODE as u32,
        // Of a program that gave up.
        7,
        // Of the shells and of the limit for a process that hangs.
        SHELL_PIN_REFUSED_EXIT as u32,
        SHELL_RUNTIME_MISSING_EXIT as u32,
        HANG_TERMINATED_EXIT as u32,
        // Ctrl+C, a debugger that ended, an end during the start, an exception of a program and -1.
        0xC000_013A,
        0xC000_0354,
        0xC000_010A,
        0xE000_0001,
        0xFFFF_FFFF,
    ];
    let names = codes.map(|code| format!("0x{code:08X}"));
    let mut children: Vec<_> = names
        .iter()
        .map(|name| entry(name, &["exitCode", name], false))
        .collect();
    children.push(entry("crash", &["exitCode", "0xC0000005"], false));
    let app = App::start(&test, children, false);
    assert!(app.process.wait(&test, Duration::from_secs(45)).success());
    for name in &names {
        let ended = ended_fields(&app, name);
        assert_eq!(ended["exitCode"], *name);
        assert_eq!(ended["endClass"], "errorExit", "{ended}");
        for field in ["noDumpReason", "dumpPath"] {
            assert!(ended.get(field).is_none(), "{ended}");
        }
        // The contract allows such an end.
        let bytes = serde_json::to_vec(&ended).unwrap();
        let (_, unknown) = decode::<ProcEnded>("ProcEnded", &bytes).unwrap();
        assert_eq!(unknown, 1, "only processStartTime is not in it");
    }
    let records = fs::read_dir(app.root.join("logs").join("crash")).unwrap();
    let records: Vec<_> = records
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(
        matches!(&records[..], [record] if record.starts_with("crash-")),
        "{records:?}"
    );
    app.cleanup();
}
#[test]
fn flood_stdout_rotates_without_blocking_and_keeps_the_final_line() {
    let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
    let test = Test::new(120);
    let started = Instant::now();
    let app = App::start(
        &test,
        vec![entry("flood", &["floodStdout", "104857600"], false)],
        false,
    );
    assert!(app.process.wait(&test, Duration::from_secs(110)).success());
    let files = app.output_files("flood");
    // About seven files were written: the chain keeps the first one and the last three.
    let indexes: Vec<u64> = files
        .iter()
        .map(|path| {
            let stem = path.file_stem().unwrap().to_str().unwrap();
            stem.rsplit('.').next().unwrap().parse().unwrap()
        })
        .collect();
    assert_eq!(indexes.len(), 1 + utai_log::LAST_FILES_KEPT, "{indexes:?}");
    assert_eq!(indexes[0], 0, "{indexes:?}");
    assert!(indexes[1] > 1, "{indexes:?}");
    assert!(
        indexes
            .windows(2)
            .skip(1)
            .all(|pair| pair[1] == pair[0] + 1)
    );
    for path in &files {
        assert!(fs::metadata(path).unwrap().len() <= LOG_ROTATION_BYTES);
    }
    let text = fs::read_to_string(files.last().unwrap()).unwrap();
    let last = text.lines().last().map(utai_log::without_time);
    assert_eq!(last, Some("out floodStdout done 104857600"));
    let f = ended_fields(&app, "flood");
    assert_eq!(
        untimed_lines(&f["lastLogLines"]).last().unwrap(),
        "out floodStdout done 104857600"
    );
    assert_eq!(
        std::path::Path::new(f["stdioLogPath"].as_str().unwrap()),
        files.last().unwrap()
    );
    println!(
        "flood stdout: bytes=104857600 files={} elapsed_ms={}",
        files.len(),
        started.elapsed().as_millis()
    );
    test.check();
    app.cleanup();
}
/// The logs of old runs go when the guardian starts, before its first child. The newest run that has ended stays, however
/// old it is, and so does every name that is not that of a log.
#[test]
fn old_logs_are_deleted_before_the_first_child_starts() {
    use std::{os::windows::fs::FileTimesExt, time::SystemTime};
    let test = Test::new(60);
    let root = new_root(|run| format!("u{}", &run.as_str()[..4]));
    let logs = root.join("logs");
    fs::create_dir(&logs).unwrap();
    let day = Duration::from_secs(24 * 60 * 60);
    for (name, days) in [
        ("guardian.0000000a.0.jsonl", 60),
        ("seven.0000000a.stdio.0.log", 61),
        ("guardian.0000000b.0.jsonl", 50),
        ("notes.jsonl", 70),
    ] {
        let file = fs::File::create(logs.join(name)).unwrap();
        file.set_len(3).unwrap();
        let time = SystemTime::now() - day * days;
        let times = fs::FileTimes::new().set_modified(time).set_created(time);
        file.set_times(times).unwrap();
    }
    let run = utai_ipc::RunId::generate().unwrap();
    let children = vec![entry("seven", &["exitCode", "7"], false)];
    let app = App::start_in(root, run, &test, children, false, &[]);
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let lines = app.logs();
    let at = |evt: &str| lines.iter().position(|line| line["evt"] == evt).unwrap();
    assert!(at("guardian.started") < at("logs.swept"));
    assert!(at("logs.swept") < at("proc.started"));
    let swept = &lines[at("logs.swept")];
    assert_eq!(swept["lvl"], "info", "{swept}");
    let f = &swept["f"];
    let numbers = [
        "deletedRuns",
        "deletedFiles",
        "deletedBytes",
        "inUse",
        "skipped",
    ]
    .map(|key| &f[key]);
    assert_eq!(numbers, [1, 2, 6, 1, 0], "{swept}");
    // This run and the newest that had ended.
    assert_eq!(f["keptRuns"], 2, "{swept}");
    assert!(f["firstSkipped"].is_null(), "{swept}");
    assert!(f["elapsedMs"].is_u64(), "{swept}");
    for name in ["guardian.0000000a.0.jsonl", "seven.0000000a.stdio.0.log"] {
        assert!(!logs.join(name).exists(), "{name}");
    }
    for name in ["guardian.0000000b.0.jsonl", "notes.jsonl"] {
        assert!(logs.join(name).is_file(), "{name}");
    }
    test.check();
    app.cleanup();
}
#[test]
fn no_breakaway_is_enforced_by_the_guardians_job() {
    let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
    let test = Test::new(60);
    let app = App::start(
        &test,
        vec![entry("breakaway", &["breakaway"], false)],
        false,
    );
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let expected = format!(
        "out job-limits 0x{:08X}",
        windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    );
    assert_eq!(
        app.output("breakaway")
            .lines()
            .find(|line| line.starts_with("out job-limits ")),
        Some(expected.as_str())
    );
    assert!(
        app.output("breakaway")
            .lines()
            .any(|l| l == "out breakaway refused 5")
    );
    app.cleanup();
}
fn environment_case(diag: bool) {
    let test = Test::new(60);
    let mut one = entry("envTest", &["printEnv"], false);
    let mut two = entry("envShell", &["printEnv"], false);
    one["env"] = json!({"PLAN_VALUE":"planned"});
    two["env"] = json!({"PLAN_VALUE":"planned"});
    two["role"] = "shell".into();
    let app = App::with_env(
        &test,
        vec![one, two],
        diag,
        &[
            ("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", "leak"),
            ("COREWEBVIEW2_TEST", "leak"),
            ("MSEDGE_DUMP_LOCATION", "leak"),
            ("edge_user_data_dir", "leak"),
            ("UTAI_TEST_LEAK", "leak"),
            ("utai_lower_leak", "leak"),
            ("webview2_lower", "leak"),
            ("ELECTRON_RUN_AS_NODE", "1"),
            ("node_options", "leak"),
            ("CHROME_CRASHPAD_PIPE_NAME", "leak"),
            ("GOOGLE_API_KEY", "leak"),
            ("SSLKEYLOGFILE", "leak"),
            ("Tz", "leak"),
            ("TZDIR", "inherited"),
            ("TEMP", "inherited-temp"),
            ("TMP", "inherited-tmp"),
            ("PASSTHROUGH_VALUE", "inherited"),
        ],
    );
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let temp = app.root.join("data").join("temp");
    let socket = temp.join(format!("c-{}.sock", &app.run.as_str()[..8]));
    for (instance, role) in [("envTest", "test"), ("envShell", "shell")] {
        let text = app.output(instance);
        let vars: std::collections::BTreeMap<_, _> = text
            .lines()
            .map(|l| l.strip_prefix("out ").unwrap().split_once('=').unwrap())
            .collect();
        for (name, path) in [
            ("TEMP", temp.clone()),
            ("TMP", temp.clone()),
            ("UTAI_CRASH_SOCKET", socket.clone()),
            ("UTAI_APP_ROOT", app.root.clone()),
            ("UTAI_DATA_ROOT", app.root.join("data")),
            ("UTAI_LOG_DIR", app.root.join("logs")),
        ] {
            assert_eq!(vars[name], path.to_str().unwrap());
        }
        assert_eq!(vars["UTAI_RUN_ID"], app.run.as_str());
        assert_eq!(vars["UTAI_ROLE"], role);
        assert_eq!(vars["UTAI_INSTANCE"], instance);
        assert_eq!(vars["UTAI_PARENT_PID"], app.process.pid().to_string());
        for (name, suffix) in [
            ("UTAI_PIPE_GUARDIAN", PIPE_GUARDIAN_SUFFIX),
            ("UTAI_PIPE_CORE", PIPE_CORE_SUFFIX),
            ("UTAI_PIPE_AUDIO", PIPE_AUDIO_SUFFIX),
        ] {
            assert_eq!(vars[name], format!("{PIPE_PREFIX}{}-{suffix}", app.run));
        }
        assert_eq!(
            vars.get("UTAI_DIAG").copied(),
            (diag && cfg!(feature = "diag")).then_some("1")
        );
        for name in [
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            "COREWEBVIEW2_TEST",
            "MSEDGE_DUMP_LOCATION",
            "edge_user_data_dir",
            "UTAI_TEST_LEAK",
            "utai_lower_leak",
            "webview2_lower",
            "ELECTRON_RUN_AS_NODE",
            "node_options",
            "CHROME_CRASHPAD_PIPE_NAME",
            "GOOGLE_API_KEY",
            "SSLKEYLOGFILE",
            "Tz",
        ] {
            assert!(!vars.contains_key(name));
        }
        assert_eq!(vars["PASSTHROUGH_VALUE"], "inherited");
        assert_eq!(vars["TZDIR"], "inherited");
        assert_eq!(vars["PLAN_VALUE"], "planned");
        if role == "shell" {
            assert_eq!(
                vars["WEBVIEW2_BROWSER_EXECUTABLE_FOLDER"],
                test_child()
                    .parent()
                    .unwrap()
                    .join("webview2")
                    .to_str()
                    .unwrap()
            );
        } else {
            assert!(!vars.contains_key("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER"));
        }
        let expected: std::collections::BTreeSet<_> = [
            "UTAI_RUN_ID",
            "UTAI_ROLE",
            "UTAI_INSTANCE",
            "UTAI_PARENT_PID",
            "UTAI_PIPE_GUARDIAN",
            "UTAI_PIPE_CORE",
            "UTAI_PIPE_AUDIO",
            "UTAI_APP_ROOT",
            "UTAI_DATA_ROOT",
            "UTAI_LOG_DIR",
            "UTAI_CRASH_SOCKET",
        ]
        .into_iter()
        .chain((diag && cfg!(feature = "diag")).then_some("UTAI_DIAG"))
        .collect();
        assert_eq!(
            vars.keys()
                .copied()
                .filter(|k| k.starts_with("UTAI_"))
                .collect::<std::collections::BTreeSet<_>>(),
            expected
        );
    }
    test.check();
    app.cleanup();
}
#[test]
fn child_environment_is_filtered_and_redirected() {
    environment_case(false);
}
#[test]
fn diagnostic_child_environment_sets_the_opt_in() {
    environment_case(true);
}
#[test]
fn the_guardian_reports_its_own_crash_capture() {
    let test = Test::new(60);
    let app = App::start(&test, vec![], false);
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let lines = app.logs();
    let captures: Vec<_> = lines
        .iter()
        .filter(|line| line["evt"] == "crash.capture")
        .collect();
    let [capture] = captures[..] else {
        panic!("{captures:?}");
    };
    assert_eq!(capture["lvl"], "info");
    // The mode that every child inherits.
    assert_eq!(capture["f"]["errorMode"], "0x8003");
    assert_eq!(capture["f"]["handler"], json!({"state": "attached"}));
    assert_eq!(capture["f"]["channel"], json!({"state": "notConfigured"}));
    assert_eq!(capture["f"]["leavesDumps"], false);
    app.cleanup();
}

fn refused(connection: &utai_ipc::Connection) {
    match connection.wait_ready(Some(Instant::now() + Duration::from_secs(5))) {
        Err(SendError::Error(error)) => assert_eq!(error.code, "GUARDIAN_PEER_REFUSED"),
        other => panic!("expected guardian refusal, got {other:?}"),
    }
}
#[test]
fn outside_test_clients_are_refused_without_runtime_opt_in() {
    let test = Test::new(60);
    let app = App::start(&test, vec![entry("idle", &["idle"], false)], false);
    app.started(&test, 1);
    let client = app.client(&test, "test", std::process::id());
    refused(&client);
    client.close(Duration::ZERO);
    let lines = app.until(&test, |lines| {
        lines.iter().any(|line| line["evt"] == "session.ended")
    });
    let refusal = lines
        .iter()
        .find(|line| line["evt"] == "session.refused")
        .unwrap();
    assert_eq!(refusal["lvl"], "warn");
    assert_eq!(refusal["code"], "GUARDIAN_PEER_REFUSED");
    assert_eq!(refusal["f"]["role"], "test");
    assert_eq!(refusal["f"]["instance"], "outside");
    assert_eq!(refusal["f"]["pid"], std::process::id());
    assert!(lines.iter().any(|line| line["evt"] == "session.ended"
        && line["lvl"] == "debug"
        && line.get("code").is_some()));
    app.cleanup();
}
#[cfg(not(feature = "diag"))]
#[test]
fn build_without_diag_refuses_runtime_opt_in() {
    let test = Test::new(60);
    let app = App::start(&test, vec![entry("idle", &["idle"], false)], true);
    app.started(&test, 1);
    let client = app.client(&test, "test", std::process::id());
    refused(&client);
    client.close(Duration::ZERO);
    app.cleanup();
}
#[test]
fn child_diagnostic_request_obeys_both_switches() {
    let test = Test::new(60);
    let members = ("ask-job-members", vec!["--ask-job-members"]);
    let inject = ("ask-inject", vec!["--ask-inject-after-ms", "0"]);
    for ((method, ask), diag) in [
        (members.clone(), false),
        (members, true),
        (inject.clone(), false),
        (inject, true),
    ] {
        let accepted = diag && cfg!(feature = "diag");
        // An accepted fault would end the guardian; it has tests of its own.
        if accepted && method == "ask-inject" {
            continue;
        }
        let args = [vec!["connect"], ask, vec!["--done-after-ms", "200"]].concat();
        let app = App::start(&test, vec![entry("ask", &args, true)], diag);
        assert!(app.process.wait(&test, Duration::from_secs(15)).success());
        let expected = if accepted {
            format!("out {method} ok")
        } else {
            format!("out {method} error -32601 IPC_METHOD_NOT_FOUND")
        };
        let output = app.output("ask");
        assert!(output.lines().any(|l| l == expected), "{output}");
        app.cleanup();
    }
}
fn timestamp_ms(text: &str) -> i64 {
    let n = |range: std::ops::Range<usize>| text[range].parse::<i64>().unwrap();
    let year = n(0..4);
    let month = n(5..7);
    let day = n(8..10);
    let leap = |y: i64| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = 365 * (year - 1) + (year - 1) / 4 - (year - 1) / 100
        + (year - 1) / 400
        + [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][month as usize - 1]
        + i64::from(month > 2 && leap(year))
        + day;
    let offset = (n(24..26) * 60 + n(27..29)) * if &text[23..24] == "+" { 1 } else { -1 };
    ((days * 24 + n(11..13)) * 60 + n(14..16) - offset) * 60_000 + n(17..19) * 1000 + n(20..23)
}
#[test]
fn children_start_after_readiness_or_the_readiness_deadline() {
    let test = Test::new(60);
    let children = (1..=3)
        .map(|n| {
            entry(
                &format!("c{n}"),
                &["connect", "--done-after-ms", "500"],
                true,
            )
        })
        .collect();
    let app = App::start(&test, children, false);
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let lines = app.logs();
    for n in 1..3 {
        let ready = lines
            .iter()
            .position(|v| v["evt"] == "proc.ready" && v["f"]["instance"] == format!("c{n}"))
            .unwrap();
        let started = lines
            .iter()
            .position(|v| v["evt"] == "proc.started" && v["f"]["instance"] == format!("c{}", n + 1))
            .unwrap();
        assert!(ready < started);
    }
    app.cleanup();
    let mut idle = entry("slow", &["idle"], true);
    idle["readyTimeoutMs"] = 1000.into();
    let app = App::start(
        &test,
        vec![
            idle,
            entry("next", &["connect", "--done-after-ms", "200"], true),
        ],
        false,
    );
    let lines = app.until(&test, |ls| {
        ls.iter()
            .any(|v| v["evt"] == "proc.started" && v["f"]["instance"] == "next")
    });
    let start = lines
        .iter()
        .find(|v| v["evt"] == "proc.started" && v["f"]["instance"] == "slow")
        .unwrap();
    let next = lines
        .iter()
        .find(|v| v["evt"] == "proc.started" && v["f"]["instance"] == "next")
        .unwrap();
    let elapsed =
        timestamp_ms(next["t"].as_str().unwrap()) - timestamp_ms(start["t"].as_str().unwrap());
    assert!(
        (950..=5000).contains(&elapsed),
        "readiness elapsed {elapsed}"
    );
    assert!(lines.iter().any(|v| v["evt"] == "proc.readyTimeout"));
    app.cleanup();
}
#[test]
fn start_failure_does_not_prevent_the_next_child() {
    let test = Test::new(60);
    let mut missing = entry("missing", &[], false);
    missing["exe"] = "absent-program.exe".into();
    let app = App::start(
        &test,
        vec![missing, entry("good", &["exitCode", "0"], false)],
        false,
    );
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let lines = app.logs();
    let failed = lines
        .iter()
        .find(|v| v["evt"] == "proc.startFailed")
        .unwrap();
    assert_eq!(failed["code"], "PROC_START_FAILED");
    assert_eq!(failed["f"]["call"], "CreateProcessW");
    assert_eq!(ended_fields(&app, "good")["exitCode"], "0x00000000");
    app.cleanup();
}
/// The next start waits for the process of the one before, not for the end of its output, which a grandchild can hold.
#[test]
fn the_next_child_starts_when_the_process_before_has_exited() {
    let test = Test::new(60);
    // It never becomes ready, and its grandchild keeps its output open after its end.
    let mut holder = entry("holder", &["spawnGrandchild"], true);
    holder["readyTimeoutMs"] = 60_000.into();
    let app = App::start(
        &test,
        vec![holder, entry("next", &["exitCode", "0"], false)],
        false,
    );
    let holder = app.started(&test, 1).remove(0);
    app.output_until(&test, "holder", |text| {
        text.lines().any(|line| line.starts_with("out grandchild "))
    });
    end(&holder, 7);
    let lines = app.until(&test, |lines| {
        lines
            .iter()
            .any(|v| v["evt"] == "proc.ended" && v["f"]["instance"] == "holder")
    });
    let at = |event: &str, instance: &str| {
        lines
            .iter()
            .position(|v| v["evt"] == event && v["f"]["instance"] == instance)
    };
    // Its end waited for the output until DRAIN_GRACE was over.
    let next = at("proc.started", "next").expect("the next child started");
    assert!(next < at("proc.ended", "holder").unwrap());
    assert_eq!(ended_fields(&app, "holder")["exitCode"], "0x00000007");
    app.cleanup();
}

#[test]
fn a_test_can_tell_a_running_child_what_to_do() {
    let test = Test::new(60);
    let app = App::start(&test, vec![commanded("told")], false);
    for command in ["silent", "beat", "busy 1000", "silent", "done"] {
        app.command(&test, "told", command);
    }
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    assert_eq!(ended_fields(&app, "told")["endClass"], "cleanExit");
    app.cleanup();
}

/// Each captured line has the time at which the guardian read it, not one time for its stream.
#[test]
fn each_captured_line_has_the_time_at_which_it_was_read() {
    let test = Test::new(60);
    let app = App::start(&test, vec![commanded("timed")], false);
    // The child prints the first line before this returns and the second one after the wait.
    app.command(&test, "timed", "beat");
    std::thread::sleep(Duration::from_millis(300));
    app.command(&test, "timed", "done");
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let logs = app.logs();
    let time = |event: &str| {
        let line = logs
            .iter()
            .find(|v| v["evt"] == event && v["f"]["instance"] == "timed");
        timestamp_ms(line.unwrap()["t"].as_str().unwrap())
    };
    let (started, ended) = (time("proc.started"), time("proc.ended"));
    let output = app.timed_output("timed");
    let mut commands = Vec::new();
    for line in output.lines() {
        let time = line.get(..utai_log::TIMESTAMP_BYTES);
        assert!(time.is_some_and(utai_log::is_timestamp), "{output}");
        let read = timestamp_ms(&line[..utai_log::TIMESTAMP_BYTES]);
        let within = started <= read && read <= ended;
        assert!(within, "{started} {ended} {output}");
        if utai_log::without_time(line).starts_with("out command ") {
            commands.push(read);
        }
    }
    assert_eq!(commands.len(), 2, "{output}");
    assert!(commands[1] - commands[0] >= 300, "{output}");
    app.cleanup();
}

#[test]
fn a_program_that_is_not_ours_can_start_others() {
    let test = Test::new(60);
    let tree = third_party("tree", &["tree", "2", "clearMode"]);
    let app = App::start(&test, vec![tree], false);
    // The mode that the guardian handed down over three processes, without the flag that the last one takes away.
    let output = app.output_until(&test, "tree", |text| {
        text.lines().any(|line| line == "out error-mode 0x8001")
    });
    let mut pids: Vec<_> = (0..=2)
        .rev()
        .zip(output.lines())
        .map(|(depth, line)| {
            let pid = line.strip_prefix(&format!("out tree {depth} "));
            pid.unwrap_or_else(|| panic!("{output}")).to_owned()
        })
        .collect();
    pids.sort_unstable();
    pids.dedup();
    assert_eq!(pids.len(), 3, "{output}");
    app.cleanup();
}

/// A process that refuses the guardian is one failure in the log, and the pass goes on to the others.
#[test]
fn a_process_that_refuses_the_guardian_does_not_keep_the_others_from_the_flag() {
    // The guardian has no more privileges than this process.
    debug_privilege::give_up();
    let test = Test::new(60);
    let children = vec![
        third_party("closed", &["refuse"]),
        third_party("cleared", &["clearMode"]),
    ];
    let app = App::start(&test, children, false);
    app.output_until(&test, "closed", |text| {
        text.lines().any(|line| line.starts_with("out refuse "))
    });
    // The second one took the flag away twice and got it back each time. The second repair came a look after the first,
    // long after the first child refused, which it does right at its start.
    app.output_until(&test, "cleared", |text| {
        let modes = text.lines().filter(|l| l.starts_with("out error-mode "));
        modes.count() == 4
    });
    let lines = app.logs();
    let closed = lines
        .iter()
        .find(|v| v["evt"] == "proc.started" && v["f"]["instance"] == "closed")
        .unwrap();
    let failed: Vec<_> = lines
        .iter()
        .filter(|v| v["evt"] == "proc.errorModeFailed")
        .map(|v| &v["f"])
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["pid"], closed["f"]["pid"]);
    let error = &failed[0]["error"]["params"];
    assert_eq!(error["call"], "OpenProcess error mode");
    assert_eq!(error["os_error"], 5);
    app.cleanup();
}

/// The flag is 0x2. The flag 0x1 has to stay as the process set it, although it reads the other way round from outside.
#[test]
fn every_process_of_the_job_gets_back_the_flag_against_error_reports() {
    let test = Test::new(60);
    let modes = [
        ("inherited", &["clearMode"][..], ["0x8001", "0x8003"]),
        ("one", &["clearMode", "0x1"], ["0x0001", "0x0003"]),
        (
            "none",
            &["tree", "2", "clearMode", "0x0"],
            ["0x0000", "0x0002"],
        ),
    ];
    let children = modes.map(|(instance, args, _)| third_party(instance, args));
    let app = App::start(&test, children.into(), false);
    for (instance, _, mode) in modes {
        // The process takes the flag away a second time, as a web engine did.
        app.output_until(&test, instance, |text| {
            let seen: Vec<_> = text
                .lines()
                .filter_map(|line| line.strip_prefix("out error-mode "))
                .collect();
            assert!([mode, mode].concat().starts_with(&seen), "{text}");
            seen.len() == 4
        });
    }
    let lines = app.logs();
    // Six repairs in three processes of one image. A headless console host has a line of its own if it needed one.
    let repaired = lines.iter().filter(|line| {
        line["evt"] == "proc.errorModeRepaired" && line["f"]["imageName"] == "test-third-party.exe"
    });
    assert_eq!(repaired.count(), 1);
    assert!(!lines.iter().any(|v| v["evt"] == "proc.errorModeFailed"));
    app.cleanup();
}

#[test]
fn a_child_can_hand_over_its_log_on_stdout() {
    let event =
        r#"{"t":"now","lvl":"info","evt":"a.b","msg":"\u00e9 caf_"}"#.replace('_', "\u{e9}");
    let test = Test::new(60);
    let mut children = vec![];
    for (instance, stdout) in [("own", "jsonLines"), ("plain", "text")] {
        let mut child = entry(instance, &["printLines", &event, "text"], false);
        child["stdout"] = stdout.into();
        children.push(child);
    }
    let app = App::start(&test, children, false);
    assert!(app.process.wait(&test, Duration::from_secs(15)).success());
    let own = app
        .root
        .join("logs")
        .join(format!("own.{}.0.jsonl", &app.run.as_str()[..8]));
    assert_eq!(fs::read_to_string(own).unwrap(), format!("{event}\n"));
    assert_eq!(app.output("own"), "out text\n");
    let plain = app
        .root
        .join("logs")
        .join(format!("plain.{}.0.jsonl", &app.run.as_str()[..8]));
    assert!(!plain.exists());
    assert_eq!(app.output("plain"), format!("out {event}\nout text\n"));
    app.cleanup();
}

/// Only a shell with the engine's folder beside it has that folder checked, each time before it starts.
#[test]
fn the_folder_of_the_web_engine_is_checked_before_the_shell_starts() {
    let test = Test::new(60);
    let run = utai_ipc::RunId::generate().unwrap();
    let root = std::env::temp_dir().join(format!("ue-{}", &run.as_str()[..8]));
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(root.join("webview2").join("locales")).unwrap();
    fs::write(root.join("webview2").join("engine.dll"), "engine").unwrap();
    let program = root.join("test-child.exe");
    fs::copy(test_child(), &program).unwrap();
    for start in 0..3 {
        if start == 2 {
            let denied = std::process::Command::new("icacls")
                .arg(root.join("webview2").join("engine.dll"))
                .args(["/deny", "*S-1-15-2-1:(RX)"])
                // With a console of its own, so that a Ctrl+C in that of the tests cannot end it.
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .unwrap();
            assert!(denied.status.success(), "{denied:?}");
        }
        let mut other = entry("other", &["exitCode", "0"], false);
        let mut shell = entry("shell", &["exitCode", "0"], false);
        let mut plain = entry("plain", &["exitCode", "0"], false);
        other["exe"] = json!(program);
        shell["exe"] = json!(program);
        for shell in [&mut shell, &mut plain] {
            shell["role"] = "shell".into();
        }
        let app = App::start(&test, vec![other, shell, plain], false);
        assert!(app.process.wait(&test, Duration::from_secs(15)).success());
        let lines = app.logs();
        let checks: Vec<_> = (0..lines.len())
            .filter(|&i| lines[i]["evt"] == "shell.runtimeAccess")
            .collect();
        assert_eq!(checks.len(), 1, "start {start}");
        let check = &lines[checks[0]]["f"];
        assert_eq!(check["folder"], json!(root.join("webview2")));
        assert_eq!(check["entries"], 3);
        assert_eq!(check["failed"], u32::from(start == 2));
        if start > 0 {
            assert_eq!(check["granted"], 0);
        }
        let started = lines
            .iter()
            .position(|v| v["evt"] == "proc.started" && v["f"]["instance"] == "shell")
            .unwrap();
        assert!(checks[0] < started);
        let failed: Vec<_> = lines
            .iter()
            .filter(|v| v["evt"] == "guardian.failed")
            .collect();
        assert_eq!(failed.len(), usize::from(start == 2));
        if let Some(failed) = failed.first() {
            assert_eq!(failed["code"], "SHELL_RUNTIME_ACL_FAILED");
            let params = &failed["f"]["error"]["params"];
            assert_eq!(
                params["path"],
                json!(root.join("webview2").join("engine.dll"))
            );
            assert_eq!(params["os_error"], 5);
        }
        app.cleanup();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn executable_without_a_parent_is_storage_corrupt() {
    let test = Test::new(60);
    let mut child = entry("root", &[], false);
    let executable = std::env::current_exe().unwrap();
    child["exe"] = json!(executable.ancestors().last().unwrap());
    let app = App::start(&test, vec![child], false);
    assert_eq!(
        app.process.wait(&test, Duration::from_secs(10)).code(),
        Some(1)
    );
    let lines = app.logs();
    assert!(lines.iter().any(|line| line["code"] == "STORAGE_CORRUPT"));
    assert!(!lines.iter().any(|line| line["evt"] == "proc.started"));
    app.cleanup();
}

#[cfg(feature = "diag")]
mod diagnostics {
    use super::*;
    use serde_json::Value;
    use utai_ipc::{Connection, Decoder, Endpoint, Envelope, Event, Frame, Id, Transport};
    use utai_protocol::methods::*;
    use utai_protocol::types::*;
    #[test]
    fn link_counts_cover_normal_killed_and_outside_sessions() {
        for end in ["closed", "open", "killed"] {
            let test = Test::new(60);
            let app = App::start(
                &test,
                vec![
                    entry(
                        "connected",
                        if end == "killed" {
                            &["connect"][..]
                        } else {
                            &["connect", "--done-after-ms", "1500"][..]
                        },
                        true,
                    ),
                    entry("idle", &["idle"], false),
                ],
                true,
            );
            let started = app.started(&test, 2);
            let child = started
                .iter()
                .find(|entry| entry["instance"] == "connected")
                .unwrap();
            let idle = started
                .iter()
                .find(|entry| entry["instance"] == "idle")
                .unwrap();
            let child_pid = child["pid"].as_u64().unwrap() as u32;
            app.until(&test, |lines| {
                lines
                    .iter()
                    .any(|line| line["evt"] == "proc.ready" && line["f"]["pid"] == child_pid)
            });
            let client = app.client(&test, "test", std::process::id());
            ready(&client);
            let refused_client = app.client(&test, "worker", std::process::id());
            refused(&refused_client);
            refused_client.close(Duration::ZERO);
            if end == "killed" {
                request::<DiagKillMethod>(
                    &client,
                    &DiagKill {
                        pid: child_pid,
                        process_start_time: child["processStartTime"].as_str().unwrap().into(),
                        exit_code: Some("1".into()),
                    },
                )
                .unwrap();
            }
            if end == "closed" {
                client.close(Duration::ZERO);
                app.until(&test, |lines| {
                    lines.iter().any(|line| {
                        line["evt"] == "link.stats" && line["f"]["peerPid"] == std::process::id()
                    })
                });
                assert!(
                    app.process.alive(),
                    "guardian must still run after reporting the closed test session"
                );
            }
            let second = (end == "closed").then(|| {
                let client = app.client(&test, "test", std::process::id());
                ready(&client);
                client
            });
            let killing = second.as_ref().unwrap_or(&client);
            let answered = kill_last(
                killing,
                idle["pid"].as_u64().unwrap() as u32,
                idle["processStartTime"].as_str().unwrap(),
            );
            let own = killing.stats().by_method["diag.kill"].clone();
            assert!(app.process.wait(&test, Duration::from_secs(15)).success());
            let lines = app.logs();
            // The link of `killing` was open to the end; it too is counted before the last line.
            assert_eq!(
                lines.last().unwrap()["evt"],
                "guardian.exiting",
                "end path {end}"
            );
            let reports: Vec<_> = lines
                .iter()
                .filter(|line| line["evt"] == "link.stats")
                .collect();
            assert_eq!(
                reports.len(),
                if end == "closed" { 3 } else { 2 },
                "end path {end}: {reports:?}"
            );
            for pid in [child_pid, std::process::id()] {
                let matching: Vec<_> = reports
                    .iter()
                    .filter(|line| line["f"]["peerPid"] == pid)
                    .collect();
                assert_eq!(
                    matching.len(),
                    if pid == std::process::id() && end == "closed" {
                        2
                    } else {
                        1
                    },
                    "end path {end}, peer pid {pid}"
                );
                for line in matching {
                    assert_eq!(line["lvl"], "info");
                    assert_eq!(line["f"]["peer"], "test");
                    let expected: std::collections::BTreeSet<_> = [
                        "peer",
                        "peerPid",
                        "stats",
                        "unsentFrames",
                        "inboundWaits",
                        "discardedEvents",
                        "panickedThreads",
                        "uncountedFrames",
                        "uncountedBytes",
                    ]
                    .into_iter()
                    .collect();
                    assert_eq!(
                        line["f"]
                            .as_object()
                            .unwrap()
                            .keys()
                            .map(String::as_str)
                            .collect::<std::collections::BTreeSet<_>>(),
                        expected
                    );
                }
            }
            if end != "killed" {
                let child = reports
                    .iter()
                    .find(|line| line["f"]["peerPid"] == child_pid)
                    .unwrap();
                let row = &child["f"]["stats"]["byMethod"]["session.done"];
                assert_eq!(row["msgsIn"], 1, "child session.done count");
                assert!(row["bytesIn"].as_u64().unwrap() > 0);
            }
            let diagnostic = reports
                .iter()
                .find(|line| {
                    line["f"]["peerPid"] == std::process::id()
                        && line["f"]["stats"]["byMethod"].get("diag.kill").is_some()
                })
                .unwrap();
            let row = &diagnostic["f"]["stats"]["byMethod"]["diag.kill"];
            assert_eq!(
                row["msgsIn"],
                if end == "killed" { 2 } else { 1 },
                "test diag.kill count"
            );
            assert_eq!(row["bytesIn"], own.bytes_out);
            if answered {
                assert_eq!(row["msgsOut"], own.msgs_in);
                assert_eq!(row["bytesOut"], own.bytes_in);
                assert_eq!(row["maxBytes"], own.max_bytes);
            }
            if let Some(second) = second {
                second.close(Duration::ZERO);
            }
            client.close(Duration::ZERO);
            app.cleanup();
        }
    }
    fn members(client: &Connection) -> Vec<JobMember> {
        let result = request::<DiagJobMembersMethod>(client, &Empty {}).unwrap();
        assert!(result.skipped.is_empty(), "{:?}", result.skipped);
        for member in &result.members {
            let name = member.image_name.as_ref().expect("image name is available");
            assert!(
                !name.is_empty() && !name.contains(['\\', '/']),
                "only a basename is returned"
            );
            assert!(member.private_bytes.is_some());
            assert!(member.errors.is_empty(), "{:?}", member.errors);
        }
        result.members
    }
    fn kill_member(client: &Connection, pid: u32, start: &str) {
        assert!(
            request::<DiagKillMethod>(
                client,
                &DiagKill {
                    pid,
                    process_start_time: start.into(),
                    exit_code: Some("1".into())
                }
            )
            .unwrap()
            .killed
        );
    }
    /// Ends the last child. The guardian then exits, and its answer may not leave any more; true if it came.
    fn kill_last(client: &Connection, pid: u32, start: &str) -> bool {
        let kill = DiagKill {
            pid,
            process_start_time: start.into(),
            exit_code: Some("1".into()),
        };
        match request_or_end::<DiagKillMethod>(client, &kill) {
            Ok(answer) => {
                assert!(answer.unwrap().killed);
                true
            }
            Err(_) => false,
        }
    }
    fn wait_member_ended(pid: u32, start: &str) {
        let until = Instant::now() + Duration::from_secs(10);
        while alive(pid, start) {
            assert!(Instant::now() < until, "nested job member exit deadline");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn nested_job_members_are_listed_killable_and_end_with_the_guardian() {
        for end in ["member", "guardian"] {
            let test = Test::new(60);
            let app = App::start(
                &test,
                vec![entry("parent", &["spawnNestedGrandchild"], false)],
                true,
            );
            let parent = app.started(&test, 1);
            let (pid, start) = grandchild(&app, &test, "parent");
            let client = app.client(&test, "test", std::process::id());
            ready(&client);
            let listed = members(&client);
            let member = listed
                .iter()
                .find(|member| member.pid == pid)
                .expect("nested grandchild listed");
            assert_eq!(member.process_start_time, start);
            assert_eq!(member.image_name.as_deref(), Some("test-child.exe"));
            let parent_member = listed
                .iter()
                .find(|member| member.pid == parent[0]["pid"].as_u64().unwrap() as u32)
                .expect("nested parent listed");
            assert_eq!(parent_member.image_name.as_deref(), Some("test-child.exe"));
            if end == "member" {
                kill_member(&client, pid, &start);
                wait_member_ended(pid, &start);
                assert!(alive(
                    parent[0]["pid"].as_u64().unwrap() as u32,
                    parent[0]["processStartTime"].as_str().unwrap()
                ));
            } else {
                app.stop();
                wait_member_ended(pid, &start);
                wait_member_ended(
                    parent[0]["pid"].as_u64().unwrap() as u32,
                    parent[0]["processStartTime"].as_str().unwrap(),
                );
            }
            client.close(Duration::ZERO);
            app.cleanup();
        }
    }
    #[test]
    fn killing_a_parent_closes_only_its_nested_job() {
        for mode in ["spawnNestedGrandchild", "spawnGrandchild"] {
            let test = Test::new(60);
            let app = App::start(
                &test,
                vec![
                    entry("parent", &[mode], false),
                    entry("idle", &["idle"], false),
                ],
                true,
            );
            let started = app.started(&test, 2);
            let parent = started
                .iter()
                .find(|row| row["instance"] == "parent")
                .unwrap();
            let (pid, start) = grandchild(&app, &test, "parent");
            let client = app.client(&test, "test", std::process::id());
            ready(&client);
            assert!(members(&client).iter().any(|member| member.pid == pid));
            let parent_pid = parent["pid"].as_u64().unwrap() as u32;
            let parent_start = parent["processStartTime"].as_str().unwrap();
            kill_member(&client, parent_pid, parent_start);
            wait_member_ended(parent_pid, parent_start);
            if mode == "spawnNestedGrandchild" {
                wait_member_ended(pid, &start);
            } else {
                assert!(alive(pid, &start));
                kill_member(&client, pid, &start);
                wait_member_ended(pid, &start);
            }
            let idle = started
                .iter()
                .find(|row| row["instance"] == "idle")
                .unwrap();
            kill_last(
                &client,
                idle["pid"].as_u64().unwrap() as u32,
                idle["processStartTime"].as_str().unwrap(),
            );
            assert!(app.process.wait(&test, Duration::from_secs(10)).success());
            client.close(Duration::ZERO);
            app.cleanup();
        }
    }
    fn tree(test: &Test) -> App {
        let app = App::start(
            test,
            vec![
                entry("connected", &["connect"], true),
                entry("parent", &["spawnGrandchild"], false),
                entry("idle", &["idle"], false),
            ],
            true,
        );
        app.started(test, 3);
        grandchild(&app, test, "parent");
        app
    }
    #[test]
    fn job_members_and_console_checks_include_the_whole_tree() {
        let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
        let test = Test::new(60);
        let app = tree(&test);
        let client = app.client(&test, "test", std::process::id());
        ready(&client);
        let listed = members(&client);
        let mut identities: Vec<_> = app
            .started(&test, 3)
            .iter()
            .map(|f| {
                (
                    f["pid"].as_u64().unwrap() as u32,
                    f["processStartTime"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        identities.push(grandchild(&app, &test, "parent"));
        for (pid, start) in &identities {
            assert!(listed.iter().any(|m| m.pid == *pid
                && m.process_start_time == *start
                && m.in_our_job
                && m.in_any_job));
            assert_eq!(
                listed
                    .iter()
                    .find(|m| m.pid == *pid)
                    .unwrap()
                    .image_name
                    .as_deref(),
                Some("test-child.exe")
            );
        }
        let idle = app.output_until(&test, "idle", |s| s.contains("out console-window none\n"));
        assert!(!idle.contains("present"));
        let parent = app.output_until(&test, "parent", |s| {
            s.lines()
                .filter(|l| *l == "out console-window none")
                .count()
                >= 2
        });
        assert!(!parent.contains("present"));
        let mut visible = Vec::<u32>::new();
        unsafe extern "system" fn window(
            hwnd: windows_sys::Win32::Foundation::HWND,
            param: isize,
        ) -> i32 {
            let mut pid = 0;
            // SAFETY: EnumWindows supplies a live window and pid is writable.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                    hwnd, &mut pid,
                );
            }
            // SAFETY: Query only; EnumWindows keeps the callback's window valid.
            if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) } != 0 {
                // SAFETY: param points to this test's Vec for the duration of enumeration.
                unsafe {
                    (&mut *(param as *mut Vec<u32>)).push(pid);
                }
            }
            1
        }
        // SAFETY: Callback uses the live vector exclusively until enumeration returns.
        assert_ne!(
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows(
                    Some(window),
                    (&mut visible as *mut Vec<u32>) as isize,
                )
            },
            0,
            "EnumWindows: {}",
            std::io::Error::last_os_error()
        );
        assert!(!listed.iter().any(|m| visible.contains(&m.pid)));
        client.close(Duration::ZERO);
        app.cleanup();
    }
    #[test]
    fn killing_the_guardian_ends_members_and_preserves_an_outside_control() {
        let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
        let test = Test::new(60);
        let control = test.external(&["idle"], 0).unwrap();
        let app = tree(&test);
        let client = app.client(&test, "test", std::process::id());
        ready(&client);
        let mut listed = members(&client);
        assert!(!listed.is_empty());
        app.stop();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            test.check();
            // Once gone, never open that pid again: it can be reused.
            listed.retain(|m| alive(m.pid, &m.process_start_time));
            if listed.is_empty() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "job members survived guardian death"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(control.alive());
        client.close(Duration::ZERO);
        app.cleanup();
    }
    #[test]
    fn diagnostic_kill_checks_identity_membership_and_exit_code() {
        let test = Test::new(60);
        let app = tree(&test);
        let client = app.client(&test, "test", std::process::id());
        ready(&client);
        let outside = test.external(&["idle"], 0).unwrap();
        let identities = app.started(&test, 3);
        let child = identities.iter().find(|f| f["instance"] == "idle").unwrap();
        let pid = child["pid"].as_u64().unwrap() as u32;
        let start = child["processStartTime"].as_str().unwrap().to_owned();
        let (grand_pid, grand_start) = grandchild(&app, &test, "parent");
        for (target, time, code, expected) in [
            (
                outside.pid(),
                outside.start(),
                "0xE0000001",
                "DIAG_TARGET_NOT_IN_JOB",
            ),
            (pid, "0".into(), "0xE0000001", "DIAG_TARGET_MISMATCH"),
            (grand_pid, "0".into(), "0xE0000001", "DIAG_TARGET_MISMATCH"),
            (pid, start.clone(), "banana", "DIAG_EXIT_CODE_INVALID"),
            (pid, start.clone(), "", "DIAG_EXIT_CODE_INVALID"),
        ] {
            let failure = request::<DiagKillMethod>(
                &client,
                &DiagKill {
                    pid: target,
                    process_start_time: time,
                    exit_code: Some(code.into()),
                },
            )
            .unwrap_err();
            assert_eq!(failure.data.code, expected);
            assert!(outside.alive());
            assert!(alive(pid, &start));
            assert!(alive(grand_pid, &grand_start));
        }
        // A number is a malformed request, and not a request without a code.
        let reply = raw_request(
            &app,
            &test,
            "diag.kill",
            json!({"pid":pid,"processStartTime":start,"exitCode":1}),
        );
        assert_eq!(reply["error"]["code"], -32602, "{reply}");
        assert_eq!(reply["error"]["data"]["code"], "IPC_FRAME_MALFORMED");
        assert!(alive(pid, &start));
        for (target, time) in [(grand_pid, grand_start.clone()), (pid, start.clone())] {
            assert!(
                request::<DiagKillMethod>(
                    &client,
                    &DiagKill {
                        pid: target,
                        process_start_time: time,
                        exit_code: Some("0xE0000001".into())
                    }
                )
                .unwrap()
                .killed
            );
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while alive(grand_pid, &grand_start) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        app.until(&test, |ls| {
            ls.iter()
                .any(|v| v["evt"] == "proc.ended" && v["f"]["instance"] == "idle")
        });
        assert_eq!(ended_fields(&app, "idle")["exitCode"], "0xE0000001");
        assert!(outside.alive());
        client.close(Duration::ZERO);
        app.cleanup();
    }
    #[test]
    fn a_kill_without_an_exit_code_uses_the_default() {
        let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
        let test = Test::new(60);
        let app = tree(&test);
        let identities = app.started(&test, 3);
        // As in every optional field, null counts as absent.
        for (instance, exit_code) in [("idle", None), ("connected", Some(Value::Null))] {
            let child = identities
                .iter()
                .find(|f| f["instance"] == instance)
                .unwrap();
            let mut params =
                json!({"pid":child["pid"],"processStartTime":child["processStartTime"]});
            if let Some(value) = exit_code {
                params["exitCode"] = value;
            }
            let reply = raw_request(&app, &test, "diag.kill", params);
            assert_eq!(reply["result"]["killed"], true, "{reply}");
            app.until(&test, |ls| {
                ls.iter()
                    .any(|v| v["evt"] == "proc.ended" && v["f"]["instance"] == instance)
            });
            let ended = ended_fields(&app, instance);
            assert_eq!(ended["exitCode"], "0x00000001");
            assert_eq!(ended["exitCodeName"], "unknown");
            assert_eq!(ended["endClass"], "errorExit", "{ended}");
        }
        app.cleanup();
    }
    #[test]
    fn a_test_can_make_the_guardian_crash() {
        for (fault, code) in [
            (Fault::AccessViolation, 0xC000_0005_u32),
            (Fault::FastFail, 0xC000_0409),
        ] {
            let test = Test::new(60);
            let app = App::start(&test, vec![entry("idle", &["idle"], false)], true);
            let idle = app.started(&test, 1).remove(0);
            let client = app.client(&test, "test", std::process::id());
            ready(&client);
            let name = json!(fault);
            // The answer has 100 ms to leave, and the link ends either way.
            if let Ok(answer) = request_or_end::<DiagInjectMethod>(&client, &DiagInject { fault }) {
                assert!(answer.unwrap().armed);
            }
            let status = app.process.wait(&test, Duration::from_secs(15));
            assert_eq!(status.code(), Some(code as i32), "{name}");
            wait_member_ended(
                idle["pid"].as_u64().unwrap() as u32,
                idle["processStartTime"].as_str().unwrap(),
            );
            let lines = app.logs();
            let injected: Vec<_> = lines
                .iter()
                .filter(|line| line["evt"] == "diag.injected")
                .map(|line| line["f"].clone())
                .collect();
            assert_eq!(injected, [json!({"fault": name})]);
            // It did not end on its own terms, and nobody writes a dump of it: the first dump makes the folder.
            assert!(lines.iter().all(|line| line["evt"] != "guardian.exiting"));
            assert!(!app.root.join("logs").join("crash").exists());
            client.close(Duration::ZERO);
            app.cleanup();
        }
    }
    /// The crash matrix leaves such a child with programs that would run on if nobody ended them.
    #[test]
    fn a_child_can_end_the_guardian_and_the_others_after_a_time() {
        let test = Test::new(60);
        let timer = ["connect", "--ask-inject-after-ms", "300"];
        let children = vec![
            entry("idle", &["idle"], false),
            entry("timer", &timer, true),
        ];
        let app = App::start(&test, children, true);
        let children = app.started(&test, 2);
        let from = Instant::now();
        let status = app.process.wait(&test, Duration::from_secs(15));
        assert_eq!(status.code(), Some(0xC000_0005_u32 as i32));
        // The timer starts after the handshake, which comes after `proc.started`.
        assert!(from.elapsed() >= Duration::from_millis(300));
        for child in children {
            wait_member_ended(
                child["pid"].as_u64().unwrap() as u32,
                child["processStartTime"].as_str().unwrap(),
            );
        }
        app.cleanup();
    }
    #[test]
    fn a_fault_that_the_guardian_does_not_have_is_refused() {
        let test = Test::new(60);
        let app = App::start(&test, vec![entry("idle", &["idle"], false)], true);
        app.started(&test, 1);
        for params in [json!({"fault":"hang"}), json!({"fault":null}), json!({})] {
            let reply = raw_request(&app, &test, "diag.inject", params);
            assert_eq!(reply["error"]["code"], -32602, "{reply}");
            assert_eq!(reply["error"]["data"]["code"], "IPC_FRAME_MALFORMED");
        }
        // Longer than an armed fault would need.
        std::thread::sleep(Duration::from_millis(500));
        assert!(app.process.alive());
        assert!(app.logs().iter().all(|line| line["evt"] != "diag.injected"));
        app.cleanup();
    }
    /// Sends `params` as they are in a session of its own and returns the whole answer.
    fn raw_request(app: &App, test: &Test, method: &str, params: Value) -> Value {
        let mut parts = app.stream(test).into_parts();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut endpoint = Endpoint::new(MAX_MESSAGE_BYTES as usize, 0, "test", Some("guardian"));
        let wire = endpoint
            .send_request::<SessionHelloMethod>(Id::Number(0), &hello("test", std::process::id()))
            .unwrap();
        parts.writer.write_all(&wire, Some(deadline)).unwrap();
        let mut buffer = [0; 65536];
        loop {
            let n = parts.reader.read(&mut buffer, Some(deadline)).unwrap();
            assert!(n > 0);
            let events = endpoint.feed(&buffer[..n]);
            if events
                .iter()
                .any(|e| matches!(e, Event::Message(Envelope::Response { .. })))
            {
                break;
            }
        }
        let body =
            serde_json::to_vec(&json!({"jsonrpc":"2.0","id":7,"method":method,"params":params}))
                .unwrap();
        parts
            .writer
            .write_all(&Frame::Json(body).encode(), Some(deadline))
            .unwrap();
        let mut decoder = Decoder::new(MAX_MESSAGE_BYTES as usize, "guardian");
        loop {
            let n = parts.reader.read(&mut buffer, Some(deadline)).unwrap();
            assert!(n > 0);
            for frame in decoder.feed(&buffer[..n]) {
                if let Frame::Json(body) = frame.unwrap() {
                    let reply: Value = serde_json::from_slice(&body).unwrap();
                    if reply["id"] == 7 {
                        parts.closer.close();
                        return reply;
                    }
                }
            }
        }
    }
    #[test]
    fn hello_rejects_another_pid_and_an_outside_core() {
        let test = Test::new(60);
        let app = App::start(&test, vec![entry("idle", &["idle"], false)], true);
        app.started(&test, 1);
        for (role, pid) in [("test", app.process.pid()), ("core", std::process::id())] {
            let client = app.client(&test, role, pid);
            refused(&client);
            client.close(Duration::ZERO);
        }
        app.cleanup();
    }
    #[test]
    fn two_guardians_have_disjoint_job_members() {
        let _heavy = HEAVY.lock().unwrap_or_else(PoisonError::into_inner);
        let test = Test::new(60);
        let a = App::start(&test, vec![entry("a", &["idle"], false)], true);
        let b = App::start(&test, vec![entry("b", &["idle"], false)], true);
        let a_pid = a.started(&test, 1)[0]["pid"].as_u64().unwrap() as u32;
        let b_pid = b.started(&test, 1)[0]["pid"].as_u64().unwrap() as u32;
        let ca = a.client(&test, "test", std::process::id());
        let cb = b.client(&test, "test", std::process::id());
        ready(&ca);
        ready(&cb);
        let ma = members(&ca);
        let mb = members(&cb);
        assert!(ma.iter().any(|m| m.pid == a_pid));
        assert!(!ma.iter().any(|m| m.pid == b_pid));
        assert!(mb.iter().any(|m| m.pid == b_pid));
        assert!(!mb.iter().any(|m| m.pid == a_pid));
        ca.close(Duration::ZERO);
        cb.close(Duration::ZERO);
        a.cleanup();
        b.cleanup();
    }
}
