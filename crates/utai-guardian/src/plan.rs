// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{hang::SHORTEST_LIMIT_MS, restart::Restart};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
};
use utai_protocol::{constants::READINESS_TIMEOUT_MS, types::Role};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub children: Vec<Entry>,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Entry {
    pub role: Role,
    pub instance: String,
    pub exe: PathBuf,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub connects: bool,
    #[serde(default = "timeout")]
    pub ready_timeout_ms: u64,
    /// Instead of the limit of the role, for tests and diagnosis.
    pub heartbeat_timeout_ms: Option<u64>,
    #[serde(default)]
    pub stdout: Stdout,
    /// Whether a process of it is started again after it failed (ADR-0030 item 1); a hang also ends it (ADR-0013 item 27).
    /// Only a child that connects can have `onFailure`. In the plans of the product audio and the shell have it.
    #[serde(default)]
    pub restart: Restart,
}
impl Entry {
    /// The report process, which no plan has. `exe` is the program of the guardian. Its limit is short: the program runs
    /// already, and until this process is ready the user has no window and no word.
    pub fn report(exe: PathBuf) -> Self {
        Self {
            role: Role(Role::REPORT.into()),
            instance: REPORT_NAME.into(),
            exe,
            args: vec!["--report".into()],
            env: BTreeMap::new(),
            connects: yes(),
            ready_timeout_ms: 10_000,
            heartbeat_timeout_ms: None,
            stdout: Stdout::Text,
            restart: Restart::OnFailure,
        }
    }
}
/// What a child writes to stdout.
#[derive(Deserialize, Clone, Copy, Default, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Stdout {
    #[default]
    Text,
    /// Finished lines of its own log, for a child that has no access to files.
    JsonLines,
}
/// Variables that no child inherits and no plan may set: our own, and those that change how a web engine, its graphics
/// layer or its script host starts (ADR-0015 item 8 names those of WebView2; its runtime is built from Edge and reads
/// some of Edge's own). The Tauri shell refuses those of WebView2 and Edge itself as well, for a start without the
/// guardian.
pub const REMOVED_PREFIXES: [&str; 10] = [
    "UTAI_",
    "WEBVIEW2_",
    "COREWEBVIEW2_",
    "MSEDGE_",
    "EDGE_",
    "ELECTRON_",
    "NODE_",
    "CHROME_",
    "GOOGLE_",
    "ANGLE_",
];
/// TZ would give the local times in the log of one child another zone.
pub const REMOVED_NAMES: [&str; 7] = [
    "BREAKPAD_DUMP_LOCATION",
    "OPENSSL_CONF",
    "SSLKEYLOGFILE",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
    "TZ",
    "UV_THREADPOOL_SIZE",
];
fn yes() -> bool {
    true
}
fn timeout() -> u64 {
    READINESS_TIMEOUT_MS
}
pub fn reserved_env(name: &str) -> bool {
    use utai_supervise::environment::{name_starts_with, names_equal};
    let name = std::ffi::OsStr::new(name);
    ["TEMP", "TMP"]
        .iter()
        .chain(&REMOVED_NAMES)
        .any(|n| names_equal(name, std::ffi::OsStr::new(n)))
        || REMOVED_PREFIXES
            .iter()
            .any(|p| name_starts_with(name, std::ffi::OsStr::new(p)))
}
/// The names of the guardian itself and of its report process, whose log files a child of such a name would share.
const OWN_NAMES: [&str; 2] = ["guardian", REPORT_NAME];
const REPORT_NAME: &str = "report";
fn instance(name: &str) -> bool {
    !OWN_NAMES.iter().any(|own| name.eq_ignore_ascii_case(own))
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        && utai_storage::check_name(name).is_ok()
}
impl Plan {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let plan: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        let mut names = HashSet::new();
        for child in &plan.children {
            // Role is an extensible contract string. Only NUL is forbidden here
            // because this value must also enter the Windows environment block.
            if child.role.0.contains('\0') {
                return Err("plan role contains NUL".into());
            }
            if !instance(&child.instance) || !names.insert(child.instance.to_ascii_uppercase()) {
                return Err("plan instance is invalid or duplicated".into());
            }
            if child.exe.as_os_str().is_empty()
                || child.exe.to_string_lossy().contains('\0')
                || child.args.iter().any(|s| s.contains('\0'))
            {
                return Err("plan executable or argument is invalid".into());
            }
            if child.env.iter().any(|(name, value)| {
                reserved_env(name)
                    || name.is_empty()
                    || name.contains(['=', '\0'])
                    || value.contains('\0')
            }) {
                return Err("plan environment names a reserved or invalid variable".into());
            }
            if std::time::Instant::now()
                .checked_add(std::time::Duration::from_millis(child.ready_timeout_ms))
                .is_none()
            {
                return Err("readiness timeout is too large".into());
            }
            if (child.heartbeat_timeout_ms).is_some_and(|limit| limit < SHORTEST_LIMIT_MS) {
                return Err("heartbeat timeout is shorter than 3000 ms".into());
            }
            // A child without a link cannot say goodbye, so each of its ends would be a failure and start it again.
            if child.restart == Restart::OnFailure && !child.connects {
                return Err("restart onFailure needs a child that connects".into());
            }
        }
        Ok(plan)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn plan_defaults_and_validation() {
        let entry = json!({"role":"test", "instance":"t1", "exe":"test-child.exe"});
        let parse =
            |children| Plan::parse(&serde_json::to_vec(&json!({"children":children})).unwrap());
        let plan = parse(vec![entry.clone()]).unwrap();
        assert!(plan.children[0].connects);
        assert_eq!(plan.children[0].ready_timeout_ms, READINESS_TIMEOUT_MS);
        assert_eq!(plan.children[0].stdout, Stdout::Text);
        for (value, stdout) in [("text", Stdout::Text), ("jsonLines", Stdout::JsonLines)] {
            let mut e = entry.clone();
            e["stdout"] = value.into();
            assert_eq!(parse(vec![e]).unwrap().children[0].stdout, stdout);
        }
        assert_eq!(plan.children[0].heartbeat_timeout_ms, None);
        assert_eq!(plan.children[0].restart, Restart::Never);
        for (value, restart) in [
            ("never", Some(Restart::Never)),
            ("onFailure", Some(Restart::OnFailure)),
            ("onfailure", None),
            ("always", None),
        ] {
            let mut e = entry.clone();
            e["restart"] = value.into();
            let parsed = parse(vec![e]).map(|plan| plan.children[0].restart);
            assert_eq!(parsed.ok(), restart, "{value}");
        }
        // A child without a link can never end cleanly, so it cannot be started again after its failures only.
        for (restart, accepted) in [("never", true), ("onFailure", false)] {
            let mut e = entry.clone();
            e["restart"] = restart.into();
            e["connects"] = false.into();
            assert_eq!(parse(vec![e]).is_ok(), accepted, "{restart}");
        }
        for (value, accepted) in [(3000, true), (2999, false), (1001, false), (0, false)] {
            let mut e = entry.clone();
            e["heartbeatTimeoutMs"] = value.into();
            let limit = parse(vec![e]).map(|plan| plan.children[0].heartbeat_timeout_ms);
            assert_eq!(limit.ok(), accepted.then_some(Some(value)));
        }
        let mut other = entry.clone();
        other["stdout"] = "jsonlines".into();
        assert!(parse(vec![other]).is_err());
        let mut future = entry.clone();
        future["role"] = "futureRole".into();
        assert_eq!(
            parse(vec![future]).unwrap().children[0].role.0,
            "futureRole"
        );
        assert!(parse(vec![entry.clone(), entry.clone()]).is_err());
        for value in [
            "CON", "nul", "COM1", "LPT9", "bad.name", "", "guardian", "Guardian", "report",
        ] {
            let mut e = entry.clone();
            e["instance"] = value.into();
            assert!(parse(vec![e]).is_err());
        }
        for name in [
            "temp",
            "TMP",
            "electron_x",
            "Node_x",
            "chrome_x",
            "google_x",
            "tz",
            "angle_x",
            "utai_x",
            "WebView2_x",
            "corewebview2_x",
            "MsEdge_x",
            "edge_x",
            // Written out, so that a name lost from the list shows here.
            "BREAKPAD_DUMP_LOCATION",
            "OPENSSL_CONF",
            "SSLKEYLOGFILE",
            "ssl_cert_dir",
            "SSL_CERT_FILE",
            "UV_THREADPOOL_SIZE",
        ] {
            let mut e = entry.clone();
            e["env"] = json!({name:"x"});
            assert!(parse(vec![e]).is_err());
        }
        let mut e = entry;
        e["unknown"] = true.into();
        assert!(parse(vec![e]).is_err());
        assert!(Plan::parse(br#"{"children":[],"unknown":1}"#).is_err());
    }
    /// The plans that tools/dev/app_root.py writes for the two shells, which the assembled application uses;
    /// tools/ci/tests/test_app_root.py checks that the file holds what it writes.
    #[test]
    fn the_plans_of_a_development_app_root_are_accepted() {
        let plans: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/app-root-plans.json")).unwrap();
        for (shell, stdout) in [("tauri", Stdout::Text), ("electron", Stdout::JsonLines)] {
            let plan = Plan::parse(&serde_json::to_vec(&plans[shell]).unwrap()).unwrap();
            let last = plan.children.last().unwrap();
            assert_eq!(last.role.0, "shell", "{shell}");
            assert_eq!(last.stdout, stdout, "{shell}");
            assert_eq!(last.ready_timeout_ms, 300_000, "{shell}");
            // The sound and the interface come back by themselves. Core stays off after an end.
            let restarts = [Restart::Never, Restart::OnFailure, Restart::OnFailure];
            assert!(plan.children.iter().all(|child| child.connects), "{shell}");
            assert!(
                plan.children.iter().map(|child| child.restart).eq(restarts),
                "{shell}"
            );
        }
    }
}
