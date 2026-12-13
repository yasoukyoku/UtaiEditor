// SPDX-License-Identifier: GPL-3.0-or-later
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
}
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
        .any(|n| names_equal(name, std::ffi::OsStr::new(n)))
        || ["UTAI_", "WEBVIEW2_", "COREWEBVIEW2_"]
            .iter()
            .any(|p| name_starts_with(name, std::ffi::OsStr::new(p)))
}
fn instance(name: &str) -> bool {
    if !(1..=32).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    {
        return false;
    }
    let upper = name.to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str()) {
        return false;
    }
    if upper.len() == 4
        && (upper.starts_with("COM") || upper.starts_with("LPT"))
        && matches!(upper.as_bytes()[3], b'1'..=b'9')
    {
        return false;
    }
    true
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
        let mut future = entry.clone();
        future["role"] = "futureRole".into();
        assert_eq!(
            parse(vec![future]).unwrap().children[0].role.0,
            "futureRole"
        );
        assert!(parse(vec![entry.clone(), entry.clone()]).is_err());
        for value in ["CON", "nul", "COM1", "LPT9", "bad.name", ""] {
            let mut e = entry.clone();
            e["instance"] = value.into();
            assert!(parse(vec![e]).is_err());
        }
        for name in ["utai_x", "WebView2_x", "corewebview2_x", "temp", "TMP"] {
            let mut e = entry.clone();
            e["env"] = json!({name:"x"});
            assert!(parse(vec![e]).is_err());
        }
        let mut e = entry;
        e["unknown"] = true.into();
        assert!(parse(vec![e]).is_err());
        assert!(Plan::parse(br#"{"children":[],"unknown":1}"#).is_err());
    }
}
