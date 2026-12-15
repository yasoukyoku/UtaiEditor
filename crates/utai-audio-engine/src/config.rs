// SPDX-License-Identifier: GPL-3.0-or-later
use std::{fmt::Write, path::PathBuf};
use utai_ipc::RunId;
use utai_protocol::constants::*;

pub struct Config {
    pub run: RunId,
    pub instance: String,
    pub guardian_pipe: String,
    pub core_pipe: String,
    pub audio_pipe: String,
    pub log_dir: PathBuf,
    pub diag: bool,
    pub output: OutputKind,
    pub tap: Option<PathBuf>,
}

impl Config {
    /// Reads only the guardian's environment; the caller creates the log folder.
    pub fn read() -> Result<Self, String> {
        let mut config = Self::from_values(|key| std::env::var(key).ok())?;
        config.arguments(std::env::args_os().skip(1))?;
        Ok(config)
    }

    pub fn from_values(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let required = |key: &str| get(key).ok_or_else(|| format!("{key} is required"));
        let run = RunId::parse(&required("UTAI_RUN_ID")?).map_err(|_| "UTAI_RUN_ID is invalid")?;
        if required("UTAI_ROLE")? != "audio" {
            return Err("UTAI_ROLE must be audio".into());
        }
        let instance = required("UTAI_INSTANCE")?;
        if !(1..=32).contains(&instance.len())
            || !instance
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("UTAI_INSTANCE is invalid".into());
        }
        let pipe = |key, suffix| {
            let value = required(key)?;
            if value != format!("{PIPE_PREFIX}{run}-{suffix}") {
                return Err(format!("{key} does not match UTAI_RUN_ID"));
            }
            Ok(value)
        };
        let guardian_pipe = pipe("UTAI_PIPE_GUARDIAN", PIPE_GUARDIAN_SUFFIX)?;
        let core_pipe = pipe("UTAI_PIPE_CORE", PIPE_CORE_SUFFIX)?;
        let audio_pipe = pipe("UTAI_PIPE_AUDIO", PIPE_AUDIO_SUFFIX)?;
        let log_dir = PathBuf::from(required("UTAI_LOG_DIR")?);
        if !log_dir.is_absolute() {
            return Err("UTAI_LOG_DIR must be absolute".into());
        }
        Ok(Self {
            output: OutputKind::Default,
            tap: None,
            run,
            instance,
            guardian_pipe,
            core_pipe,
            audio_pipe,
            log_dir,
            diag: cfg!(feature = "diag") && get("UTAI_DIAG").as_deref() == Some("1"),
        })
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputKind {
    Default,
    Null,
}
impl Config {
    fn arguments(&mut self, args: impl Iterator<Item = std::ffi::OsString>) -> Result<(), String> {
        let mut args = args;
        let mut output = false;
        while let Some(flag) = args.next() {
            match flag.to_str() {
                Some("--output") if !output => {
                    output = true;
                    self.output = match args.next().as_deref().and_then(|v| v.to_str()) {
                        Some("default") => OutputKind::Default,
                        Some("null") => OutputKind::Null,
                        _ => return Err("--output requires default or null".into()),
                    };
                }
                Some("--tap") if self.diag && self.tap.is_none() => {
                    let path = PathBuf::from(args.next().ok_or("--tap requires an absolute path")?);
                    if !path.is_absolute() {
                        return Err("--tap requires an absolute path".into());
                    }
                    self.tap = Some(path);
                }
                Some("--tap") if !self.diag => {
                    return Err("--tap is unavailable because diagnostics are off".into());
                }
                _ => {
                    return Err(format!(
                        "unknown or unavailable audio argument: {}",
                        as_given(&flag)
                    ));
                }
            }
        }
        Ok(())
    }
}
/// Printable ASCII (0x20-0x7E) stays as given; every other character, and on Windows an unpaired
/// surrogate, becomes a `\u{..}` escape of its code point.
fn as_given(argument: &std::ffi::OsStr) -> String {
    let mut text = String::new();
    let mut push = |point: u32| match u8::try_from(point) {
        Ok(byte @ 0x20..=0x7e) => text.push(char::from(byte)),
        _ => {
            let _ = write!(text, "\\u{{{point:x}}}");
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        for unit in char::decode_utf16(argument.encode_wide()) {
            push(unit.map_or_else(|e| u32::from(e.unpaired_surrogate()), u32::from));
        }
    }
    #[cfg(not(windows))]
    for c in argument.to_string_lossy().chars() {
        push(u32::from(c));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_argument_keeps_printable_ascii_and_escapes_the_rest() {
        let run = "0123456789abcdef0123456789abcdef";
        let values = [
            ("UTAI_RUN_ID", run.to_owned()),
            ("UTAI_ROLE", "audio".to_owned()),
            ("UTAI_INSTANCE", "audio-test".to_owned()),
            (
                "UTAI_PIPE_GUARDIAN",
                format!("{PIPE_PREFIX}{run}-{PIPE_GUARDIAN_SUFFIX}"),
            ),
            (
                "UTAI_PIPE_CORE",
                format!("{PIPE_PREFIX}{run}-{PIPE_CORE_SUFFIX}"),
            ),
            (
                "UTAI_PIPE_AUDIO",
                format!("{PIPE_PREFIX}{run}-{PIPE_AUDIO_SUFFIX}"),
            ),
            (
                "UTAI_LOG_DIR",
                std::env::current_dir()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            ),
        ];
        let mut config = Config::from_values(|key| {
            values
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.clone())
        })
        .unwrap();
        let given = "dir\\x \"q\" 'r' ~\t\u{e9}\u{3042}\u{7f}";
        let error = config
            .arguments(std::iter::once(std::ffi::OsString::from(given)))
            .unwrap_err();
        assert_eq!(
            error,
            "unknown or unavailable audio argument: dir\\x \"q\" 'r' ~\\u{9}\\u{e9}\\u{3042}\\u{7f}"
        );
        assert!(error.is_ascii());
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let unpaired = std::ffi::OsString::from_wide(&[0x61, 0xd800, 0x5c]);
            assert_eq!(as_given(&unpaired), "a\\u{d800}\\");
        }
    }
}
