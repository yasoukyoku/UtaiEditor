// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Deadline, Result};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf};

/// What the child writes to stdout. JsonLines makes the guardian move whole event lines
/// into the child's log file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stdout {
    #[default]
    Text,
    JsonLines,
}

/// A process description also supplies readiness that the guardian cannot observe.
#[derive(Clone, Debug)]
pub struct Program {
    pub program: PathBuf,
    pub role: String,
    pub instance: String,
    pub args: Vec<String>,
    pub stdout: Stdout,
    pub environment: BTreeMap<String, String>,
    pub connects: bool,
    pub ready_timeout_ms: u64,
    pub ready_event: Option<String>,
    pub start_event: String,
    pub log_name: String,
    /// `restart` of the entry, such as `onFailure`; without it the guardian's default holds.
    pub restart: Option<String>,
    /// `heartbeatTimeoutMs` of the entry; without it the limit of the role holds.
    pub heartbeat_timeout_ms: Option<u64>,
}
impl Program {
    pub fn new(program: impl Into<PathBuf>, role: &str, instance: &str) -> Self {
        Self {
            program: program.into(),
            role: role.into(),
            instance: instance.into(),
            args: vec![],
            stdout: Stdout::Text,
            environment: BTreeMap::new(),
            connects: true,
            ready_timeout_ms: 30_000,
            ready_event: None,
            start_event: format!("{role}.started"),
            log_name: instance.into(),
            restart: None,
            heartbeat_timeout_ms: None,
        }
    }
    pub fn entry(&self, wait: &Deadline) -> Result<Value> {
        let program = self.program.to_str().ok_or_else(|| {
            wait.fail("program path is not UTF-8 and cannot be written to the plan")
        })?;
        let mut entry = json!({"role": self.role, "instance": self.instance, "exe": program,
            "args": self.args, "env": self.environment, "connects": self.connects,
            "readyTimeoutMs": self.ready_timeout_ms});
        if self.stdout == Stdout::JsonLines {
            entry["stdout"] = json!("jsonLines");
        }
        if let Some(restart) = &self.restart {
            entry["restart"] = json!(restart);
        }
        if let Some(limit) = self.heartbeat_timeout_ms {
            entry["heartbeatTimeoutMs"] = json!(limit);
        }
        Ok(entry)
    }
}
/// The caller's order is the guardian's order; readiness advances this list.
pub fn plan(programs: &[Program], wait: &Deadline) -> Result<Value> {
    let entries = programs
        .iter()
        .map(|program| program.entry(wait))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"children": entries}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stdout_written_only_for_json_lines() {
        let wait = Deadline::after("plan", "stdout", std::time::Duration::from_secs(1));
        let mut shell = Program::new("shell.exe", "shell", "shell");
        assert!(shell.entry(&wait).unwrap().get("stdout").is_none());
        shell.stdout = Stdout::JsonLines;
        assert_eq!(shell.entry(&wait).unwrap()["stdout"], "jsonLines");
    }
    #[test]
    fn restart_and_heartbeat_limit_written_only_when_set() {
        let wait = Deadline::after("plan", "restart", std::time::Duration::from_secs(1));
        let mut child = Program::new("test-child.exe", "test", "child");
        let entry = child.entry(&wait).unwrap();
        assert!(entry.get("restart").is_none());
        assert!(entry.get("heartbeatTimeoutMs").is_none());
        child.restart = Some("onFailure".into());
        child.heartbeat_timeout_ms = Some(3000);
        let entry = child.entry(&wait).unwrap();
        assert_eq!(entry["restart"], "onFailure");
        assert_eq!(entry["heartbeatTimeoutMs"], 3000);
    }
    #[test]
    fn shell_plan_preserves_guardian_order_and_nonconnecting_shell() {
        let core = Program::new("utai-core.exe", "core", "core");
        let audio = Program::new("audio.exe", "audio", "audio");
        let mut shell = Program::new("shell.exe", "shell", "shell");
        shell.connects = false;
        shell.ready_event = Some("shell.started".into());
        let wait = Deadline::after(
            "plan",
            "child descriptions",
            std::time::Duration::from_secs(1),
        );
        let value = plan(&[core, audio, shell], &wait).unwrap();
        assert_eq!(
            value["children"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["role"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["core", "audio", "shell"]
        );
        assert_eq!(value["children"][2]["connects"], false);
        assert!(value["children"][2].get("ready_event").is_none());
    }
    #[cfg(windows)]
    #[test]
    fn unrepresentable_program_paths_return_an_error_instead_of_panicking() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        let program = Program::new(
            PathBuf::from(OsString::from_wide(&[0xd800])),
            "test",
            "test",
        );
        let wait = Deadline::after(
            "plan",
            "JSON program path",
            std::time::Duration::from_secs(1),
        );
        assert!(
            plan(&[program], &wait)
                .unwrap_err()
                .detail
                .contains("program path is not UTF-8")
        );
    }
}
