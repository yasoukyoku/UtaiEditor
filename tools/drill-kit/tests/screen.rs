// SPDX-License-Identifier: GPL-3.0-or-later
//! The program `shell-screen` where it must refuse, and its script. No machine has the name that these tests give: it is
//! longer than any that the guard reads. Every program runs on a hidden desktop, so that also one with a broken guard
//! shows no window to the user and sends no key.
use serde_json::Value;
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    os::windows::{ffi::OsStringExt, io::AsHandle},
    path::{Path, PathBuf},
    time::Duration,
};
use utai_drill_kit::{
    desktop::Desktop,
    launch::{self, Mode, Spec},
};
use utai_harness::{
    Deadline,
    end::ManagedProcess,
    process::{command_line, filtered_environment},
};

fn no_machine() -> String {
    "x".repeat(300)
}

/// The exit code and all that the program writes. A program that does not end by itself is ended, and the test fails.
fn run(program: &Path, arguments: &[OsString]) -> (u32, String) {
    let wait = Deadline::after("shell-screen", "its end", Duration::from_secs(60));
    let id = utai_ipc::RunId::generate().unwrap();
    let mut desktop = Desktop::create(id.as_str()).unwrap();
    let (mut output, end) = io::pipe().unwrap();
    let started = launch::streams(
        &Spec {
            program,
            command_line: &command_line(program.as_os_str(), arguments),
            environment: &filtered_environment(std::env::vars_os(), false),
            current_dir: &kit(),
            job: None,
        },
        [
            File::open("NUL").unwrap().as_handle(),
            end.as_handle(),
            end.as_handle(),
        ],
        Some(&desktop.hidden_name),
        Mode::NoConsole,
        &wait,
    )
    .unwrap();
    // The output ends when nobody can write to it any more.
    drop(end);
    let program = ManagedProcess::watch(started.process, &wait).unwrap();
    let mut text = String::new();
    output.read_to_string(&mut text).unwrap();
    let code = program.process().wait(&wait).unwrap();
    program.check().unwrap();
    desktop.close().unwrap();
    (code, text)
}
fn screen(arguments: &[OsString]) -> (u32, Vec<Value>) {
    let (code, text) = run(env!("CARGO_BIN_EXE_shell-screen").as_ref(), arguments);
    let lines: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|error| panic!("{error}: {text}")))
        .collect();
    assert_eq!(lines.last().unwrap()["exitCode"], code, "{text}");
    (code, lines)
}

const PICTURE: [&str; 7] = [
    "picture",
    "--app-root",
    "absent",
    "--card",
    "10DE:0000",
    "--rounds",
    "2",
];

/// The app root of all but the first two is not there. It is not looked at either: the machine is asked first.
#[test]
fn no_command_for_a_test_machine_runs_on_one_that_is_not_the_named_one() {
    let name = no_machine();
    let compose = |language| vec!["compose", "--machine", &name, "--language", language];
    let ime = ["ime", "--app-root", "absent", "--shell", "tauri"];
    let ime = |language| [&ime[..], &compose(language)[1..]].concat();
    let mut alt = vec!["alt", "--app-root", "absent", "--shell", "tauri"];
    alt.extend(["--machine", &name]);
    let picture = [&PICTURE[..], &["--rehearsal", "--machine", &name]].concat();
    for arguments in [
        compose("ja"),
        compose("zh"),
        ime("ja"),
        ime("zh"),
        alt,
        picture,
    ] {
        let arguments: Vec<_> = arguments.iter().map(OsString::from).collect();
        let (code, lines) = screen(&arguments);
        assert_eq!(code, 3);
        // The refusal is the first line, so nothing was looked at or shown before it.
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0]["verdict"], "CouldNotBegin");
        let reason = lines[0]["reason"].as_str().unwrap();
        // The machine of this test can itself be a guest of Hyper-V.
        assert!(
            [
                "this is no virtual machine of Hyper-V",
                "this machine has another name"
            ]
            .contains(&reason),
            "{reason}"
        );
    }
}

/// No test gives a good day, because the run could begin then. The desktop here is a hidden one all the same.
#[test]
fn no_picture_is_taken_without_the_leave_of_the_user() {
    for day in ["2020-02-29", "9999-12-31", "today"] {
        let arguments = [&PICTURE[..], &["--i-was-told-to", day]].concat();
        let arguments: Vec<_> = arguments.iter().map(OsString::from).collect();
        let (code, lines) = screen(&arguments);
        assert_eq!((code, lines.len()), (3, 1), "{lines:?}");
        let reason = lines[0]["reason"].as_str().unwrap();
        assert!(reason.starts_with("--i-was-told-to: "), "{reason}");
    }
}

#[test]
fn wrong_arguments_are_refused() {
    let name = no_machine();
    let mut rows: Vec<Vec<OsString>> = [
        &[][..],
        &["compose"],
        &["compose", "--language", "ja"],
        &["compose", "--machine", &name],
        &["compose", "--machine", &name, "--language", "en"],
        &["facts", "--pid"],
        &["facts", "--pid", "x"],
        &["facts", "--machine", &name],
        &["ime", "--machine", &name, "--language", "ja"],
        &["alt", "--machine", &name, "--app-root", "absent"],
        &PICTURE,
    ]
    .iter()
    .map(|row| row.iter().map(OsString::from).collect())
    .collect();
    // Half of a pair of UTF-16, which no string of Rust can hold.
    rows.push(vec!["facts".into(), OsString::from_wide(&[0xD800])]);
    for arguments in rows {
        let (code, lines) = screen(&arguments);
        assert_eq!((code, lines.len()), (3, 1), "{arguments:?}");
        let reason = lines[0]["reason"].as_str().unwrap();
        assert!(reason.starts_with("arguments:"), "{reason}");
    }
}

#[test]
fn facts_reads_every_fact_and_compares_the_named_process() {
    let own = std::process::id().to_string();
    // No program has the id 0, so its level cannot be read.
    for (pid, good) in [(own.as_str(), Value::Bool(true)), ("0", Value::Null)] {
        let (code, mut lines) = screen(&["facts", "--pid", pid].map(OsString::from));
        lines.pop();
        let names: Vec<_> = lines.iter().map(|line| line["fact"].as_str()).collect();
        let expected = [
            "session",
            "lock",
            "desktop",
            "inputMethod",
            "inputMethod",
            "integrity",
        ];
        assert_eq!(names, expected.map(Some));
        assert_eq!(lines[5]["good"], good, "{}", lines[5]);
        // The hidden desktop never gets the input. This fact alone would stop `compose`. Windows does not say which
        // desktop gets it while nobody is connected to the session, and then the session is not as it must be.
        let unknown = lines[2]["good"].is_null() && lines[0]["good"] == false;
        assert!(unknown || lines[2]["good"] == false, "{lines:?}");
        assert_eq!(code, 1);
    }
}

/// A new folder with this text as its script.
fn script_folder(name: &str, script: &str) -> PathBuf {
    let folder =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("run.ps1"), script).unwrap();
    folder
}
fn run_script(folder: &Path) -> (u32, String) {
    let wait = Deadline::after("script", "the folder of Windows", Duration::from_secs(5));
    let powershell = utai_drill_kit::driver::powershell(&wait).unwrap();
    let options = "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File";
    let mut arguments: Vec<OsString> = options.split(' ').map(OsString::from).collect();
    arguments.push(folder.join("run.ps1").into());
    run(&powershell, &arguments)
}
fn script() -> String {
    fs::read_to_string(kit().join("screen/run.ps1")).unwrap()
}

/// Everything that the script wants, but with another program under the name of `shell-screen`. That one can send no key,
/// so the script may run without its question about the machine, and without other lines that a test does not want.
///
/// `slice-e2e` refuses every command of `shell-screen` with 3. The command interpreter of Windows runs the given line
/// where the script names the machine, and otherwise it finds nothing to do and ends with 0.
fn rounds_folder(name: &str, line: Option<&str>, wants: impl Fn(&str) -> bool) -> PathBuf {
    let (program, machine) = match line {
        None => (env!("CARGO_BIN_EXE_slice-e2e").into(), "made up".into()),
        Some(line) => (
            std::env::var_os("ComSpec").unwrap(),
            format!("made up\" /d /c {line} & rem \""),
        ),
    };
    let (question, rest): (Vec<_>, Vec<_>) = script()
        .lines()
        .map(str::to_string)
        .partition(|line| line.starts_with("Assert-Value "));
    assert_eq!(question.len(), 2);
    let rest: Vec<_> = rest.into_iter().filter(|line| wants(line)).collect();
    let folder = script_folder(name, &rest.join("\r\n"));
    fs::copy(program, folder.join("shell-screen.exe")).unwrap();
    fs::write(folder.join("machine.txt"), machine).unwrap();
    let write = |path: &str, text: &str| {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("pages/lyric/index.html", "lyric");
    write("pages/gates/index.html", "gates");
    write("electron/app/1.2.3/ui/old/index.html", "another page");
    write("electron/logs/core.jsonl", "log");
    write("electron/media.1/result.json", "result");
    write("electron/media.1/source.wav", "sound");
    folder
}

/// Here a run that must be refused, or that must not judge, is the only one.
#[test]
fn a_run_of_the_script_is_good_only_with_the_code_that_it_must_have() {
    for (index, (line, only, expected)) in [
        (None, "picture-refused", 0),
        (Some(""), "picture-refused", 1),
        (Some(""), "facts", 0),
        (None, "picture-rehearsal", 3),
        // A rehearsal has its code also if its controls failed.
        (Some("exit 4"), "picture-rehearsal", 4),
        (
            Some("echo it ended with Pass& exit 4"),
            "picture-rehearsal",
            0,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let runs = |line: &str| line.contains("Invoke-Screen") && !line.starts_with("function");
        let folder = rounds_folder(&format!("code-{index}"), line, |line| {
            !runs(line) || line.contains(&format!("'{only}'"))
        });
        let (code, text) = run_script(&folder);
        assert_eq!(code, expected, "{only}: {text}");
        let ended = text.lines().filter(|line| line.contains(" ended with "));
        assert_eq!(ended.count(), 1, "{text}");
        fs::remove_dir_all(folder).unwrap();
    }
}

/// No run does anything here, so the output shows what the script starts, with which page, and what it keeps.
#[test]
fn the_script_gives_each_round_its_page_and_keeps_the_results() {
    let folder = rounds_folder("rounds", None, |_| true);
    let (code, text) = run_script(&folder);
    let steps: Vec<_> = text
        .lines()
        .map(|line| line.split(": could not begin").next().unwrap())
        .collect();
    let ended = |name: &str| format!("{name} ended with 3");
    let mut expected = ["facts", "compose-ja", "compose-zh"].map(ended).to_vec();
    expected.push("app roots here: 1 electron".into());
    for (round, page) in [("trial", "lyric"), ("control", "gates"), ("full", "lyric")] {
        expected.push(format!("electron has the page {page}"));
        expected.extend(["ja", "zh"].map(|it| ended(&format!("ime-electron-{it}-{round}"))));
        if round == "trial" {
            expected.push(ended("alt-electron"));
        }
    }
    expected.push("electron has the page gates".into());
    expected.extend(["picture-refused", "picture-rehearsal"].map(ended));
    assert_eq!(
        (code, steps),
        (3, expected.iter().map(String::as_str).collect())
    );

    let kept = |path: &str| fs::read_to_string(folder.join(path)).ok();
    assert!(
        kept("out/ime-electron-zh-full.txt")
            .unwrap()
            .contains("could not begin")
    );
    assert_eq!(kept("out/electron/logs/core.jsonl").as_deref(), Some("log"));
    let result = kept("out/electron/media.1/result.json");
    assert_eq!(result.as_deref(), Some("result"));
    assert_eq!(kept("out/electron/media.1/source.wav"), None);
    let page = kept("electron/app/1.2.3/ui/index.html");
    assert_eq!(page.as_deref(), Some("gates"));
    assert!(!folder.join("electron/app/1.2.3/ui/old").exists());
    fs::remove_dir_all(folder).unwrap();
}

/// The second root holds no application, so the script stops after the first runs with the first root.
#[test]
fn a_script_that_stops_keeps_its_results_and_its_findings() {
    for (found, expected) in [(0, 3), (1, 1)] {
        let line = format!("exit {found}");
        let folder = rounds_folder(&format!("stops-{found}"), Some(&line), |_| true);
        fs::create_dir(folder.join("tauri")).unwrap();
        let (code, text) = run_script(&folder);
        assert_eq!(code, expected, "{text}");
        let last = format!("ime-electron-zh-trial ended with {found}");
        assert!(text.contains(&last), "{text}");
        assert!(!text.contains("electron has the page gates"), "{text}");
        let result = fs::read_to_string(folder.join("out/electron/media.1/result.json"));
        assert_eq!(result.unwrap(), "result");
        fs::remove_dir_all(folder).unwrap();
    }
}

/// The copy of the script has no program beside it, so that a script that forgot to ask would still change nothing.
#[test]
fn the_script_refuses_a_machine_that_is_not_the_named_one() {
    let folder = script_folder("screen", &script());
    for name in [no_machine(), String::new()] {
        fs::write(folder.join("machine.txt"), name).unwrap();
        let (code, text) = run_script(&folder);
        assert_eq!(
            (code, text.trim()),
            (
                3,
                "could not begin: this is not the named machine (VirtualMachineName)"
            )
        );
        assert!(!folder.join("out").exists());
    }
    fs::remove_dir_all(folder).unwrap();
}

/// The scripts count too, because `slice-e2e` holds one of them and runs it. Upper and lower case do not, because they are
/// the same to PowerShell.
#[test]
fn only_one_module_of_the_kit_can_send_input() {
    let mut folders = ["src", "driver", "screen"]
        .map(|name| kit().join(name))
        .to_vec();
    let mut senders = Vec::new();
    let mut read = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            read += 1;
            let text = fs::read_to_string(&path).unwrap().to_lowercase();
            let sends = [
                "sendinput",
                "sendkeys",
                "keybd_event",
                "mouse_event",
                "injecttouchinput",
                "injectsyntheticpointerinput",
            ]
            .iter()
            .any(|name| text.contains(name));
            if sends {
                senders.push(path);
            }
        }
    }
    assert!(read > 10);
    assert_eq!(senders, [kit().join("src").join("screen").join("keys.rs")]);
}

fn kit() -> PathBuf {
    env!("CARGO_MANIFEST_DIR").into()
}
