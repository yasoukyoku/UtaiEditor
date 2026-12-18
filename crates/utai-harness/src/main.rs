// SPDX-License-Identifier: GPL-3.0-or-later
use std::{ffi::OsString, io::Write, path::PathBuf, process::ExitCode};
use utai_harness::smoke::{self, Options};

fn arguments(args: impl IntoIterator<Item = OsString>) -> Result<Options, &'static str> {
    let mut args = args.into_iter();
    let (mut programs, mut runs, mut audio, mut frames, mut keep) = (None, None, None, None, false);
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--keep") if !keep => keep = true,
            Some("--programs") if programs.is_none() => {
                programs = Some(PathBuf::from(
                    args.next().ok_or("--programs needs a folder")?,
                ))
            }
            Some("--runs") if runs.is_none() => {
                runs = Some(PathBuf::from(
                    args.next().ok_or("--runs needs a parent folder")?,
                ))
            }
            Some("--audio") if audio.is_none() => {
                audio = Some(PathBuf::from(args.next().ok_or("--audio needs a program")?))
            }
            Some("--frames") if frames.is_none() => {
                let value = args.next().ok_or("--frames needs a count")?;
                let digits = value
                    .to_str()
                    .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
                    .ok_or("--frames needs ASCII decimal digits")?;
                frames = Some(
                    digits
                        .parse::<u64>()
                        .map_err(|_| "--frames needs ASCII decimal digits")?,
                );
            }
            _ => {
                return Err(
                    "unknown or repeated argument; use --programs FOLDER --runs PARENT [--audio EXE] [--frames COUNT] [--keep]",
                );
            }
        }
    }
    Ok(Options {
        programs: programs.ok_or("--programs is required")?,
        runs: runs.ok_or("--runs is required")?,
        audio,
        frames: frames.unwrap_or(smoke::DEFAULT_FRAMES),
        keep,
    })
}
fn main() -> ExitCode {
    let mut stdout = std::io::stdout().lock();
    let options = match arguments(std::env::args_os().skip(1)) {
        Ok(options) => options,
        Err(error) => {
            let _ = writeln!(stdout, "COULD_NOT_BEGIN: {error}");
            return ExitCode::from(3);
        }
    };
    match smoke::run(options) {
        Ok(outcome) => {
            if stdout
                .write_all(smoke::render(&outcome.result).as_bytes())
                .is_err()
            {
                return ExitCode::from(3);
            }
            if let Some(warning) = outcome.cleanup_warning {
                let _ = writeln!(stdout, "{warning}");
            }
            ExitCode::from(outcome.exit_code)
        }
        Err(error) => {
            let _ = writeln!(stdout, "COULD_NOT_BEGIN: {error}");
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arguments_require_explicit_program_and_run_parents() {
        assert!(arguments([]).is_err());
        assert!(arguments(["--programs", "bin"].map(OsString::from)).is_err());
        let options = arguments(
            [
                "--programs",
                "bin",
                "--runs",
                "runs",
                "--frames",
                "960000",
                "--keep",
            ]
            .map(OsString::from),
        )
        .unwrap();
        assert_eq!(options.frames, 960000);
        assert!(options.keep);
        assert!(
            arguments(
                ["--programs", "bin", "--runs", "runs", "--keep", "--keep"].map(OsString::from)
            )
            .is_err()
        );
    }
}
