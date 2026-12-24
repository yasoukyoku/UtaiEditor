// SPDX-License-Identifier: GPL-3.0-or-later
//! Read the assembled shell entry without modifying the application's plan.
use crate::{application::ShellDescription, leave::Leave};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use utai_harness::plan::Stdout;

/// The title of the windows of a shell that does not mute them, and the file in the program folder that
/// `tools/dev/app_root.py` writes for such a shell.
pub const UNMUTED_TITLE: &str = "UtaiEditor (unmuted control)";
const UNMUTED_FILE: &str = "unmuted-control.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Tauri,
    Electron,
}

impl ShellKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "tauri" => Some(Self::Tauri),
            "electron" => Some(Self::Electron),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Tauri => "tauri",
            Self::Electron => "electron",
        }
    }

    fn program(self) -> &'static str {
        match self {
            Self::Tauri => "utai-ui.exe",
            Self::Electron => "electron/utai-ui.exe",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub kind: ShellKind,
    pub exe: String,
    pub args: Vec<String>,
    pub stdout: Stdout,
    pub user_data: Option<String>,
    pub description: ShellDescription,
    /// Its windows are not muted.
    pub unmuted: bool,
}

impl Layout {
    pub fn exe_path(&self, root: &Path) -> PathBuf {
        root.join(&self.exe)
    }
}

/// Refuses a shell that does not mute its windows.
pub fn read(root: &Path, version: &str, kind: ShellKind) -> Result<Layout, String> {
    read_root(root, version, kind, false)
}
/// Takes only a shell that does not mute its windows. Somebody can hear them, hence the leave.
pub fn read_unmuted(
    root: &Path,
    version: &str,
    kind: ShellKind,
    _: &Leave,
) -> Result<Layout, String> {
    read_root(root, version, kind, true)
}

fn read_root(root: &Path, version: &str, kind: ShellKind, unmuted: bool) -> Result<Layout, String> {
    let error = |what: &str| {
        format!(
            "app root: {what}; assemble it with tools/dev/app_root.py --shell {}",
            kind.name()
        )
    };
    let programs = root.join("app").join(version);
    for (path, what) in [
        (root.join("UtaiEditor.exe"), "guardian missing"),
        (programs.join("utai-core.exe"), "core missing"),
        (programs.join("audio.exe"), "audio missing"),
    ] {
        if !path.is_file() {
            return Err(error(what));
        }
    }
    let (other, marker) = match kind {
        ShellKind::Tauri => (ShellKind::Electron, "webview2/msedgewebview2.exe"),
        ShellKind::Electron => (ShellKind::Tauri, "electron/resources/app.asar"),
    };
    if !programs.join(kind.program()).is_file() {
        if programs.join(other.program()).is_file() {
            let name = other.name();
            return Err(format!("app root holds shell {name}; pass --shell {name}"));
        }
        return Err(error("shell missing"));
    }
    if !programs.join(marker).is_file() {
        return Err(error(&format!("{marker} missing")));
    }
    match (programs.join(UNMUTED_FILE).exists(), unmuted) {
        (true, false) => return Err(error("the shell does not mute its windows")),
        (false, true) => {
            return Err(error("the shell mutes its windows") + " --unmuted-control");
        }
        _ => {}
    }
    let bytes = fs::read(programs.join("plan.json")).map_err(|_| error("cannot read plan.json"))?;
    let plan: Value = serde_json::from_slice(&bytes).map_err(|_| error("invalid plan.json"))?;
    let mut shells = plan["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|child| child["role"] == "shell");
    let shell = shells
        .next()
        .filter(|_| shells.next().is_none())
        .ok_or_else(|| error("plan.json needs exactly one shell"))?;
    let exe = format!("app/{version}/{}", kind.program());
    if shell["exe"] != exe {
        return Err(error("wrong shell exe in plan.json"));
    }
    let args = match shell.get("args") {
        None => &[][..],
        Some(Value::Array(args)) => args.as_slice(),
        _ => return Err(error("invalid shell args in plan.json")),
    };
    let (description, user_data) = match kind {
        ShellKind::Tauri => {
            if !args.is_empty() || shell.get("stdout").is_some_and(|value| value != "text") {
                return Err(error("wrong shell args or stdout in plan.json"));
            }
            (ShellDescription::tauri(), None)
        }
        ShellKind::Electron => {
            let [Value::String(arg)] = args else {
                return Err(error("expected one shell argument in plan.json"));
            };
            if shell["stdout"] != "jsonLines" {
                return Err(error("expected jsonLines shell stdout in plan.json"));
            }
            let data = arg
                .strip_prefix("--user-data-dir=")
                .filter(|data| {
                    data.strip_prefix("webview/electron-").is_some_and(|major| {
                        !major.is_empty() && major.bytes().all(|b| b.is_ascii_digit())
                    })
                })
                .ok_or_else(|| error("invalid shell data folder in plan.json"))?;
            (ShellDescription::electron(data.into()), Some(data.into()))
        }
    };
    Ok(Layout {
        kind,
        exe,
        args: description.args.clone(),
        stdout: description.stdout,
        user_data,
        description,
        unmuted,
    })
}
