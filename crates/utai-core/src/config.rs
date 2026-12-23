// SPDX-License-Identifier: GPL-3.0-or-later
use std::path::PathBuf;
use utai_ipc::RunId;
use utai_protocol::constants::*;

pub struct Config {
    pub run: RunId,
    pub instance: String,
    pub guardian_pipe: String,
    pub core_pipe: String,
    pub audio_pipe: String,
    pub app_root: PathBuf,
    pub data_root: PathBuf,
    pub log_dir: PathBuf,
    pub diag: bool,
}

impl Config {
    /// Reads only the guardian's environment; the caller creates the log folder.
    pub fn read() -> Result<Self, String> {
        Self::from_values(|key| std::env::var(key).ok())
    }

    pub fn from_values(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let required = |key: &str| get(key).ok_or_else(|| format!("{key} is required"));
        let run = RunId::parse(&required("UTAI_RUN_ID")?).map_err(|_| "UTAI_RUN_ID is invalid")?;
        if required("UTAI_ROLE")? != "core" {
            return Err("UTAI_ROLE must be core".into());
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
        let folder = |key| {
            let folder = PathBuf::from(required(key)?);
            if !folder.is_absolute() {
                return Err(format!("{key} must be absolute"));
            }
            Ok(folder)
        };
        let app_root = folder("UTAI_APP_ROOT")?;
        let data_root = folder("UTAI_DATA_ROOT")?;
        let log_dir = folder("UTAI_LOG_DIR")?;
        Ok(Self {
            run,
            instance,
            guardian_pipe,
            core_pipe,
            audio_pipe,
            app_root,
            data_root,
            log_dir,
            diag: cfg!(feature = "diag") && get("UTAI_DIAG").as_deref() == Some("1"),
        })
    }
}
