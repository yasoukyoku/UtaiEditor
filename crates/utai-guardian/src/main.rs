// SPDX-License-Identifier: GPL-3.0-or-later
//! The guardian starts first, owns the job's only handle, and exits last.
#![windows_subsystem = "windows"]
mod crash;
mod current;
mod error_mode;
mod hang;
#[cfg(feature = "diag")]
mod inject;
mod interface;
mod news;
mod plan;
mod report;
mod restart;
mod runtime;
mod runtime_access;
mod server;
mod stop;
mod tree;
use report::NotStarted;
use runtime::Failure;
use std::{ffi::OsString, io::Write, path::PathBuf};
use utai_crash::shutdown::{self, ShutdownLevel};
use utai_ipc::RunId;

struct Options {
    /// Without it the app root names one ([`current::plan`]).
    plan: Option<PathBuf>,
    app_root: PathBuf,
    run: RunId,
}
fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Options, String> {
    let mut args = args.into_iter();
    let (mut plan, mut app_root, mut run) = (None, None, None);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or("option needs a value")?;
        match flag.to_str() {
            Some("--plan") if plan.is_none() => plan = Some(PathBuf::from(value)),
            Some("--app-root") if app_root.is_none() => app_root = Some(PathBuf::from(value)),
            Some("--run-id") if run.is_none() => {
                run = Some(
                    RunId::parse(value.to_str().ok_or("invalid run id")?)
                        .map_err(str::to_string)?,
                )
            }
            _ => return Err("unknown or repeated option".into()),
        }
    }
    let app_root = match app_root {
        Some(root) => root,
        None => std::env::current_exe()
            .map_err(|_| "cannot locate guardian executable")?
            .parent()
            .ok_or("guardian executable has no folder")?
            .into(),
    };
    if !app_root.is_absolute() {
        return Err("--app-root must be absolute".into());
    }
    // Windows allows such a path, but the children and the logs get it as a text.
    if app_root.to_str().is_none() {
        return Err("the path of the app root is not valid Unicode".into());
    }
    let run = match run {
        Some(run) => run,
        None => RunId::generate().map_err(|_| "run id generation failed")?,
    };
    Ok(Options {
        plan,
        app_root,
        run,
    })
}
fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.next_if(|first| first == "--report").is_some() {
        let capture = utai_crash::start(utai_crash::Start::from_environment());
        std::process::exit(report::run(&capture));
    }
    // Before anything else: every child inherits the error mode (ADR-0027 item 1). There is no socket, because the
    // guardian is the one that writes the dumps of the others and has nobody to write its own.
    let capture = utai_crash::start(utai_crash::Start { socket: None });
    // Early, as in a program with windows. If it fails, the log says so when the shell asks for its windows.
    let _ = report::take_part();
    // Not above: the report window goes with the interface.
    let level = ShutdownLevel::set(shutdown::GUARDIAN);
    let outcome = match parse(args) {
        Ok(options) => runtime::run(options, &capture, level),
        Err(reason) => {
            // For whoever gave them. There is no log yet, and the window has nothing of it for a user.
            let _ = writeln!(std::io::stderr(), "{reason}");
            Err(Failure::NotStarted(NotStarted {
                error: None,
                incomplete: false,
                root: std::env::current_exe()
                    .ok()
                    .and_then(|exe| exe.parent().map(Into::into)),
                shared: None,
            }))
        }
    };
    match outcome {
        Ok(()) => return,
        Err(Failure::NotStarted(not_started)) => not_started.tell(),
        Err(Failure::Child) => {}
    }
    std::process::exit(1);
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;
    #[test]
    fn options_are_strict_and_each_has_a_default() {
        // As a double-click starts it.
        let parsed = parse([]).unwrap();
        assert_eq!(parsed.plan, None);
        let me = std::env::current_exe().unwrap();
        assert_eq!(parsed.app_root, me.parent().unwrap());
        let root = std::env::temp_dir();
        let parsed = parse([
            OsString::from("--app-root"),
            root.clone().into(),
            "--run-id".into(),
            "0123456789abcdef0123456789abcdef".into(),
            "--plan".into(),
            "plan.json".into(),
        ])
        .unwrap();
        assert_eq!(parsed.plan, Some(PathBuf::from("plan.json")));
        assert_eq!(parsed.app_root, root);
        // Half of a surrogate pair, which Windows allows in a name.
        let odd = root.join(OsString::from_wide(&[0xd800]));
        assert!(parse(["--app-root".into(), odd.into()]).is_err());
        for args in [
            vec!["--plan"],
            vec!["plan.json"],
            vec!["--unknown", "value"],
            vec!["--plan", "plan.json", "--unknown", "value"],
            vec!["--plan", "one", "--plan", "two"],
            vec!["--plan", "plan.json", "--app-root"],
        ] {
            assert!(parse(args.into_iter().map(OsString::from)).is_err());
        }
        assert!(
            parse([
                "--plan".into(),
                "plan.json".into(),
                "--app-root".into(),
                "relative".into()
            ])
            .is_err()
        );
        assert!(
            parse([
                "--plan".into(),
                "plan.json".into(),
                "--run-id".into(),
                "0123456789ABCDEF0123456789ABCDEF".into()
            ])
            .is_err()
        );
    }
}
