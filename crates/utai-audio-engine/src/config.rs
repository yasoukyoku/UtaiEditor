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

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputKind {
    Default,
    Null,
    Id(String),
    NullFixed {
        rate: u32,
        channels: u16,
        mask: u32,
        fail_after: Option<u32>,
    },
}
const OUTPUT_ARGUMENT: &str = "--output requires default, null or id:<endpoint id>";
impl OutputKind {
    pub fn as_log(&self) -> String {
        match self {
            Self::Default => "default".into(),
            Self::Null => "null".into(),
            Self::Id(id) => format!("id:{id}"),
            Self::NullFixed {
                rate,
                channels,
                mask,
                fail_after,
            } => {
                let mut text = format!("null:{rate}:{channels}:0x{mask:X}");
                if let Some(count) = fail_after {
                    let _ = write!(text, ":fail{count}");
                }
                text
            }
        }
    }
    pub fn is_device(&self) -> bool {
        matches!(self, Self::Default | Self::Id(_))
    }
    pub fn follows_rate(&self) -> bool {
        matches!(self, Self::Null)
    }
    fn parse(value: Option<&str>, diag: bool) -> Result<Self, String> {
        let Some(value) = value else {
            return Err(OUTPUT_ARGUMENT.into());
        };
        if value.starts_with("null:") && !diag {
            return Err(
                "--output null:<rate>:<channels> is unavailable because diagnostics are off".into(),
            );
        }
        match value {
            "default" => return Ok(Self::Default),
            "null" => return Ok(Self::Null),
            _ => {}
        }
        if let Some(id) = value.strip_prefix("id:") {
            return if (1..=512).contains(&id.len())
                && id.bytes().all(|b| (0x20..=0x7e).contains(&b))
            {
                Ok(Self::Id(id.into()))
            } else {
                Err(OUTPUT_ARGUMENT.into())
            };
        }
        let invalid = || OUTPUT_ARGUMENT.to_owned();
        let parts: Vec<_> = value.split(':').collect();
        if !diag || parts[0] != "null" || !(3..=5).contains(&parts.len()) {
            return Err(invalid());
        }
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(parts[1]) || !digits(parts[2]) {
            return Err(invalid());
        }
        let rate = parts[1].parse::<u32>().map_err(|_| invalid())?;
        let channels = parts[2].parse::<u16>().map_err(|_| invalid())?;
        if !(8000..=384000).contains(&rate) || !(1..=8).contains(&channels) {
            return Err(invalid());
        }
        let mask = if let Some(mask) = parts.get(3) {
            let hex = mask
                .strip_prefix("0x")
                .filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(invalid)?;
            let mask = u32::from_str_radix(hex, 16).map_err(|_| invalid())?;
            if mask != 0 && mask.count_ones() != u32::from(channels) {
                return Err(invalid());
            }
            mask
        } else {
            utai_audio_device::default_mask(channels)
        };
        let fail_after = if let Some(fail) = parts.get(4) {
            Some(
                fail.strip_prefix("fail")
                    .filter(|n| digits(n))
                    .and_then(|n| n.parse::<u32>().ok())
                    .filter(|n| (1..=100000).contains(n))
                    .ok_or_else(invalid)?,
            )
        } else {
            None
        };
        Ok(Self::NullFixed {
            rate,
            channels,
            mask,
            fail_after,
        })
    }
}
impl Config {
    fn arguments(&mut self, args: impl Iterator<Item = std::ffi::OsString>) -> Result<(), String> {
        let mut args = args;
        let mut output = false;
        while let Some(flag) = args.next() {
            match flag.to_str() {
                Some("--output") if !output => {
                    output = true;
                    self.output = OutputKind::parse(
                        args.next().as_deref().and_then(|v| v.to_str()),
                        self.diag,
                    )?;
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
    fn output_forms_and_errors() {
        assert_eq!(
            serde_json::to_value(OutputKind::Default).unwrap(),
            "default"
        );
        assert_eq!(serde_json::to_value(OutputKind::Null).unwrap(), "null");
        assert_eq!(
            OutputKind::parse(Some("default"), false).unwrap(),
            OutputKind::Default
        );
        assert_eq!(
            OutputKind::parse(Some("null"), false).unwrap(),
            OutputKind::Null
        );
        for id in ["a".to_owned(), "! ~".into(), "x".repeat(512)] {
            let value = format!("id:{id}");
            let kind = OutputKind::parse(Some(&value), false).unwrap();
            assert_eq!(kind, OutputKind::Id(id));
            assert_eq!(kind.as_log(), value);
        }
        for value in [
            None,
            Some("bad"),
            Some("id:"),
            Some("id:\n"),
            Some("id:\u{e9}"),
            Some("null:bad:2"),
        ] {
            assert_eq!(OutputKind::parse(value, true).unwrap_err(), OUTPUT_ARGUMENT);
        }
        assert!(OutputKind::parse(Some(&format!("id:{}", "x".repeat(513))), true).is_err());
        for value in ["null:", "null:48000:2", "null:bad:2:bad:fail0"] {
            assert_eq!(
                OutputKind::parse(Some(value), false).unwrap_err(),
                "--output null:<rate>:<channels> is unavailable because diagnostics are off"
            );
        }
        for (value, rate, channels, mask, fail_after) in [
            ("null:8000:1", 8000, 1, 4, None),
            ("null:384000:8:0x63F", 384000, 8, 0x63f, None),
            ("null:48000:6:0x0", 48000, 6, 0, None),
            ("null:48000:2:0x3:fail200", 48000, 2, 3, Some(200)),
            ("null:48000:2:0x3:fail100000", 48000, 2, 3, Some(100000)),
        ] {
            assert_eq!(
                OutputKind::parse(Some(value), true).unwrap(),
                OutputKind::NullFixed {
                    rate,
                    channels,
                    mask,
                    fail_after
                }
            );
        }
        for value in [
            "null:7999:2",
            "null:+48000:2",
            "null:48000:+2",
            "null:+48000:+2",
            "null:48000:2:0x3:fail+200",
            "null::2",
            "null:48000:",
            "null:48000:2:0x3:fail",
            "null:384001:2",
            "null:48000:0",
            "null:48000:9",
            "null:48000:2:",
            "null:48000:2:0X3",
            "null:48000:2:0x1",
            "null:48000:2:0x100000000",
            "null:48000:2:fail1",
            "null:48000:2:0x3:fail0",
            "null:48000:2:0x3:fail100001",
            "null:48000:2:0x3:fail1:extra",
        ] {
            assert_eq!(
                OutputKind::parse(Some(value), true).unwrap_err(),
                OUTPUT_ARGUMENT,
                "{value}"
            );
        }
        assert_eq!(
            OutputKind::NullFixed {
                rate: 48000,
                channels: 2,
                mask: 3,
                fail_after: Some(200)
            }
            .as_log(),
            "null:48000:2:0x3:fail200"
        );
    }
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
