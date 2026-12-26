// SPDX-License-Identifier: GPL-3.0-or-later
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use utai_drill_kit::application::{self, Mode, Options, RealPage};
use utai_drill_kit::{
    Error, clock,
    leave::{self, Leave},
    processes, recorder,
    shell_layout::{self, ShellKind},
    sound,
};

const RUN_USAGE: &str = "arguments: run --app-root ROOT --leak-audio FILE [--shell tauri|electron] [--only plain|tapped|control] [--output default|null]";
const ENGINE_USAGE: &str = "arguments: engine --case browser|renderer|renderer-crash|held-reload|held-close|stacked-reload|silence|audio-playing|audio-exporting|audio-off|audio-loads|shell-playing|shell-exporting|shell-off|core-off|close-playing|close-exporting|clock-stress|clock --app-root ROOT [--shell tauri|electron]; silence also takes --unmuted --i-was-told-to YYYY-MM-DD; clock also takes --minutes 2..60 and, for shell tauri, --channel or --no-diag";
const ENGINE_CASES: &str = "arguments: engine requires --case browser, renderer, renderer-crash, held-reload, held-close, stacked-reload, silence, audio-playing, audio-exporting, audio-off, audio-loads, shell-playing, shell-exporting, shell-off, core-off, close-playing, close-exporting, clock-stress or clock";

fn run_application(arguments: &[String]) -> Result<u8, String> {
    use std::{collections::BTreeMap, fs, io::Write};
    use utai_harness::{Deadline, run::RunFolder};
    let mut values = BTreeMap::new();
    for pair in arguments.chunks(2) {
        if pair.len() != 2
            || !matches!(
                pair[0].as_str(),
                "--app-root" | "--leak-audio" | "--only" | "--output" | "--shell"
            )
            || values.insert(pair[0].as_str(), pair[1].as_str()).is_some()
        {
            return Err(RUN_USAGE.into());
        }
    }
    let kind =
        ShellKind::parse(values.get("--shell").copied().unwrap_or("tauri")).ok_or(RUN_USAGE)?;
    let root = values
        .get("--app-root")
        .ok_or("arguments: --app-root ROOT is required")?;
    let leak = values
        .get("--leak-audio")
        .ok_or("arguments: --leak-audio FILE is required")?;
    let output = values.get("--output").copied().unwrap_or("default");
    if !matches!(output, "default" | "null") {
        return Err("arguments: --output requires default or null".into());
    }
    let modes = match values.get("--only").copied() {
        None => vec![Mode::Plain, Mode::Tapped, Mode::Control],
        Some("plain") => vec![Mode::Plain],
        Some("tapped") => vec![Mode::Tapped],
        Some("control") => vec![Mode::Control],
        _ => return Err("arguments: --only requires plain, tapped or control".into()),
    };
    let root = fs::canonicalize(root).map_err(|error| {
        format!(
            "app root: GetFullPathNameW OS {}",
            error.raw_os_error().unwrap_or(0)
        )
    })?;
    let programs = root.join("app").join(env!("CARGO_PKG_VERSION"));
    let layout = shell_layout::read(&root, env!("CARGO_PKG_VERSION"), kind)?;
    if modes.contains(&Mode::Control) && !std::path::Path::new(leak).is_file() {
        return Err("control audio is missing; build audio with diag,leak-samples in a separate debug target".into());
    }
    let run_id = utai_ipc::RunId::generate().map_err(|_| "run identifier unavailable")?;
    let run_folder = root.join(format!("drill.{run_id}"));
    fs::create_dir(&run_folder).map_err(|error| {
        format!(
            "CreateDirectoryW run summary OS {}",
            error.raw_os_error().unwrap_or(0)
        )
    })?;
    println!(
        "run {}",
        run_folder
            .strip_prefix(&root)
            .map_err(|_| "run folder is outside app root")?
            .display()
    );
    let summary = application::run_starts(&modes, &run_folder, layout.description.name, |mode| {
        let wait = Deadline::after(
            "run preparation",
            "new media folder",
            Duration::from_secs(10),
        );
        let folder = RunFolder::assembled(&root, &wait).map_err(|error| error.to_string())?;
        let media = folder.media.clone();
        let outcome = (|| -> Result<application::Outcome, String> {
            let mut capture = if mode == Mode::Plain && output == "default" {
                Some(recorder::Recorder::start().map_err(|error| {
                    format!("{error}; use --output null to rehearse without a sound device")
                })?)
            } else {
                None
            };
            let options = Options {
                mode,
                output: output.into(),
                guardian: root.join("UtaiEditor.exe"),
                core: programs.join("utai-core.exe"),
                audio: if mode == Mode::Control {
                    PathBuf::from(leak)
                } else {
                    programs.join("audio.exe")
                },
                shell: layout.exe_path(&root),
                description: layout.description.clone(),
                leave_guardian: false,
            };
            let mut page = RealPage::default();
            application::execute(
                folder,
                options,
                &mut page,
                capture
                    .as_mut()
                    .map(|capture| capture as &mut dyn application::Capture),
            )
            .map_err(|error| error.to_string())
        })();
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(error) => {
                let mut recorded = serde_json::json!({"mode":mode.name(),"exitCode":3,"checks":[{"code":"COULD_NOT_BEGIN","result":"could not judge","detail":error}],"findings":[]});
                utai_drill_kit::app_judge::record_shell(&mut recorded, layout.description.name);
                if let Ok(mut file) = fs::File::create_new(media.join("result.json")) {
                    let _ = file.write_all(recorded.to_string().as_bytes());
                }
                return Err(error);
            }
        };
        println!(
            "{} {}",
            mode.name(),
            outcome
                .media
                .strip_prefix(&root)
                .map_err(|_| "media folder is outside app root")?
                .display()
        );
        if let Some(checks) = outcome.result["checks"].as_array() {
            for check in checks {
                println!(
                    "{} {} {}",
                    check["result"].as_str().unwrap_or("could not judge"),
                    check["code"].as_str().unwrap_or("UNKNOWN"),
                    if check["numbers"].is_null() {
                        String::new()
                    } else {
                        check["numbers"].to_string()
                    }
                );
            }
        }
        if let Some(items) = outcome.result["notAsked"].as_array() {
            for item in items {
                println!("not asked {}", item.as_str().unwrap_or("check"));
            }
        }
        if let Some(findings) = outcome.result["findings"].as_array() {
            for finding in findings {
                println!(
                    "finding {} {}",
                    finding["code"].as_str().unwrap_or("UNKNOWN"),
                    finding["detail"].as_str().unwrap_or("")
                );
            }
        }
        Ok(outcome)
    });
    println!("verdict {summary}");
    Ok(summary["exitCode"].as_u64().unwrap_or(1) as u8)
}

fn engine_case(arguments: &[String]) -> Result<u8, String> {
    let (flags, arguments): (Vec<_>, Vec<_>) =
        arguments.iter().partition(|name| *name == "--unmuted");
    let mut root = None;
    let mut case = None;
    let mut kind = None;
    let mut told = None;
    let mut minutes = None;
    let (mut channel, mut no_diag) = (false, false);
    let mut rest = arguments.iter();
    while let Some(name) = rest.next() {
        match name.as_str() {
            "--channel" if !channel => channel = true,
            "--no-diag" if !no_diag => no_diag = true,
            name => {
                let value = rest.next().ok_or(ENGINE_USAGE)?;
                match name {
                    "--app-root" if root.is_none() => root = Some(PathBuf::from(value)),
                    "--shell" if kind.is_none() => {
                        kind = Some(ShellKind::parse(value).ok_or(ENGINE_USAGE)?)
                    }
                    "--case" if case.is_none() => case = Some(value.as_str()),
                    leave::ARGUMENT if told.is_none() => told = Some(value.as_str()),
                    "--minutes" if minutes.is_none() => {
                        let value = value.parse().ok().filter(|value| (2..=60).contains(value));
                        minutes = Some(value.ok_or(ENGINE_USAGE)?);
                    }
                    _ => return Err(ENGINE_USAGE.into()),
                }
            }
        }
    }
    // The case is known before the layout is read, so that a wrong case is refused the same way in every root.
    let case = match case {
        Some(
            case @ ("browser" | "renderer" | "renderer-crash" | "held-reload" | "held-close"
            | "stacked-reload" | "silence" | "audio-playing" | "audio-exporting"
            | "audio-off" | "audio-loads" | "shell-playing" | "shell-exporting"
            | "shell-off" | "core-off" | "close-playing" | "close-exporting"
            | "clock-stress" | "clock"),
        ) => case,
        _ => return Err(ENGINE_CASES.into()),
    };
    let without_methods = kind == Some(ShellKind::Electron) || no_diag;
    if (case != "clock" && (minutes.is_some() || channel || no_diag))
        || (channel && without_methods)
        || (no_diag && kind == Some(ShellKind::Electron))
    {
        return Err(ENGINE_USAGE.into());
    }
    let leave = match (flags.len(), told, case) {
        (0, None, _) => None,
        (1, Some(day), "silence") => Some(Leave::given(day)?),
        _ => return Err(ENGINE_USAGE.into()),
    };
    let root = root.ok_or("arguments: engine requires --app-root ROOT")?;
    let version = env!("CARGO_PKG_VERSION");
    let kind = kind.unwrap_or(ShellKind::Tauri);
    let layout = match &leave {
        Some(leave) => shell_layout::read_unmuted(&root, version, kind, leave),
        None => shell_layout::read(&root, version, kind),
    }?;
    // The case that needs the program starts only when it is there.
    let beside = |name: &str| -> Result<PathBuf, String> {
        let executable = std::env::current_exe().map_err(|error| {
            format!(
                "GetModuleFileNameW OS {}",
                error.raw_os_error().unwrap_or(0)
            )
        })?;
        let folder = executable.parent().ok_or("program folder missing")?;
        let program = folder.join(format!("{name}.exe"));
        if !program.is_file() {
            return Err(format!(
                "{name}.exe missing beside slice-e2e; build it into the same folder with cargo build --locked -p utai-{name}"
            ));
        }
        Ok(program)
    };
    let stand_in = || beside("stand-in-core");
    let writer = || beside("test-child");
    let outcome = match case {
        "browser" => utai_drill_kit::engine::run_browser(&root, &layout),
        "renderer" => utai_drill_kit::engine::run_renderer(&root, &layout),
        "renderer-crash" => utai_drill_kit::crash::run(&root, &layout),
        "stacked-reload" => utai_drill_kit::stacked::run(&root, &stand_in()?, &layout),
        "silence" => utai_drill_kit::silence::run(&root, &layout),
        "audio-playing" | "audio-exporting" | "audio-off" | "audio-loads" => {
            utai_drill_kit::audio_ends::run(case, &root, &layout)
        }
        "shell-playing" | "shell-exporting" => {
            utai_drill_kit::interface::run_ended(case, &root, &writer()?, &layout)
        }
        "shell-off" | "core-off" | "close-playing" | "close-exporting" => {
            utai_drill_kit::interface::run(case, &root, &layout)
        }
        "clock-stress" => clock::run_stress(&root, &writer()?, &layout),
        "clock" => {
            let options = clock::Options {
                minutes: minutes.unwrap_or(10),
                channel,
                no_diag,
            };
            clock::run_course(&root, &writer()?, &layout, options)
        }
        _ => utai_drill_kit::held::run(&root, &stand_in()?, &layout, case == "held-reload"),
    }
    .map_err(|error| error.to_string())?;
    println!(
        "{case} {}",
        outcome
            .media
            .file_name()
            .ok_or("media basename missing")?
            .to_string_lossy()
    );
    if let Some(checks) = outcome.result["checks"].as_array() {
        for check in checks {
            // The stacked case names the round, its order and the window of each check, the crash case the window.
            println!("{}", utai_drill_kit::check_line(check));
        }
    }
    if let Some(items) = outcome.result["notAsked"].as_array() {
        for item in items {
            println!("not asked {}", item.as_str().unwrap_or("check"));
        }
    }
    for line in utai_drill_kit::finding_lines(&outcome.result) {
        println!("{line}");
    }
    Ok(outcome.exit_code)
}

fn list(arguments: &[String]) -> Result<(), Error> {
    if arguments.len() != 2 || arguments[0] != "--app-root" {
        return Err(Error::data("arguments", "list --app-root ROOT"));
    }
    let root = &arguments[1];
    if !std::path::Path::new(root).is_dir() {
        return Err(Error::data("list arguments", "an existing app-root folder"));
    }
    let base = std::env::current_dir().map_err(|error| {
        Error::os(
            "list",
            "GetCurrentDirectoryW",
            error.raw_os_error().unwrap_or(0) as u32,
        )
    })?;
    let base = base.to_string_lossy();
    let before = processes::snapshot()?;
    let after = processes::snapshot()?;
    let shell = processes::find_shell(&before, &after, root, &base)
        .unwrap_or(processes::Identity { pid: 0, start: 0 });
    let required = ["msedgewebview2.exe", "utai-ui.exe"].map(|name| processes::Required {
        name: name.into(),
        minimum: 0,
    });
    let lists = processes::lists(&before, &after, root, &base, shell, &required)?;
    for (name, rows) in [("tree", lists.tree), ("root", lists.root)] {
        println!("{name}: {} processes", rows.len());
        for process in rows {
            let path = process
                .image
                .as_ref()
                .ok()
                .and_then(|image| processes::relative(image, root, &base).ok().flatten())
                .unwrap_or_else(|| "<outside-root-or-unreadable>".into());
            let start = process
                .start
                .map(|value| value.to_string())
                .unwrap_or_else(|error| format!("{} OS {}", error.call, error.number));
            println!("pid {} start {start} image {path}", process.pid);
        }
    }
    Ok(())
}

fn record(arguments: &[String]) -> Result<(), Error> {
    let mut seconds = None;
    let mut out = None;
    for pair in arguments.chunks(2) {
        if pair.len() != 2 {
            return Err(Error::data("arguments", "record --seconds N --out DIR"));
        }
        match pair[0].as_str() {
            "--seconds" if seconds.is_none() => {
                seconds = pair[1]
                    .parse::<u64>()
                    .ok()
                    .filter(|value| (1..=3600).contains(value))
            }
            "--out" if out.is_none() => out = Some(PathBuf::from(&pair[1])),
            _ => return Err(Error::data("arguments", "record --seconds N --out DIR")),
        }
    }
    let (Some(seconds), Some(out)) = (seconds, out) else {
        return Err(Error::data(
            "arguments",
            "record --seconds N (1..3600) --out DIR",
        ));
    };
    if out.exists() {
        return Err(Error::data("record output", "a new output folder"));
    }
    let mut capture = recorder::Recorder::start()?;
    let until = Instant::now() + Duration::from_secs(seconds);
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
    let recording = capture.finish()?;
    recorder::write(&recording, &out)?;
    println!("{}", sound::summary(&recording)?);
    Ok(())
}

fn main() {
    std::panic::set_hook(Box::new(|_| {
        eprintln!("slice run panicked; held-handle cleanup is active")
    }));
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let result = match arguments.split_first() {
        Some((command, arguments)) if command == "record" => record(arguments)
            .map(|()| 0)
            .map_err(|error| error.to_string()),
        Some((command, arguments)) if command == "list" => list(arguments)
            .map(|()| 0)
            .map_err(|error| error.to_string()),
        Some((command, arguments)) if command == "run" => run_application(arguments),
        Some((command, arguments)) if command == "engine" => engine_case(arguments),
        Some((command, arguments)) if command == "crash" => utai_drill_kit::matrix::run(arguments),
        _ => Err("arguments: slice-e2e record, list, run, engine or crash is required".to_string()),
    };
    match result {
        Ok(code) => std::process::exit(i32::from(code)),
        Err(error) => {
            println!("could not begin: {error}");
            std::process::exit(3);
        }
    }
}
