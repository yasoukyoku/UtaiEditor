// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads from the registry, for the log, the WebView2 policies that choose the runtime, the data folder or the browser
//! arguments. None is refused. The variables that the guardian and engine.rs set hide those for the runtime folder, the
//! data folder and the browser arguments. The other four choose among installed runtimes, and a runtime given by its
//! folder goes before that, as Microsoft says of the release policies. For DowngradeVersion this is inferred and not
//! measured. If a policy did move the runtime, pins.rs would refuse the engine by its version or by the folder of its
//! files.
//!
//! Six of the seven names are in the linked loader (WebView2LoaderStatic.lib of webview2-com-sys 0.39.1). The seventh,
//! DowngradeVersion, is only in the module of the runtime that the loader loads (EmbeddedBrowserWebView.dll of 158).
//! Each name is a key whose values are named after a program, or "*" for every program. The application id
//! (AppUserModelID) of the process is accepted too; the shell sets none, and would have to look for it here if it ever
//! did.
use crate::log;
use serde_json::{Value, json};
use utai_log::Level;
use utai_protocol::types::{Hive, Policy, PolicyEffect};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR};

const HIVES: [(Hive, HKEY); 2] = [
    (Hive::HKLM, HKEY_LOCAL_MACHINE),
    (Hive::HKCU, HKEY_CURRENT_USER),
];
const ROOT: &str = r"Software\Policies\Microsoft\Edge\WebView2";
/// Each policy with the setting of the shell that it is about, or none.
const NAMES: [(&str, PolicyEffect); 7] = [
    ("BrowserExecutableFolder", PolicyEffect::RuntimeFolder),
    ("UserDataFolder", PolicyEffect::UserDataFolder),
    ("AdditionalBrowserArguments", PolicyEffect::BrowserArgs),
    // These four choose among installed runtimes, and the shell uses none of those.
    ("ReleaseChannels", PolicyEffect::None),
    ("ChannelSearchKind", PolicyEffect::None),
    ("ReleaseChannelPreference", PolicyEffect::None),
    ("DowngradeVersion", PolicyEffect::None),
];

/// Logs every policy value found and returns them for the report on the engine. `program` is the file name of this
/// program.
pub fn report(program: &str) -> Vec<Policy> {
    let (level, fields, policies) = event(read_from(ROOT, program));
    log::event_at("shell.policies", level, fields);
    policies
}

/// The event also comes when nothing could be read, because it is the first one in the shell's log file: tests and the
/// drill kit wait for it. A key that cannot be read is no reason to refuse, because its policies would not be either.
fn event(read: Result<Vec<Policy>, String>) -> (Level, Value, Vec<Policy>) {
    match read {
        Ok(policies) => (Level::Info, json!({"policies": policies}), policies),
        Err(reason) => {
            let fields = json!({"policies": [], "reason": reason});
            (Level::Warn, fields, Vec::new())
        }
    }
}

/// Every policy value found. `affects` says which setting of the shell a value is about if it names this program or every
/// one, and none otherwise. For a policy that is about no setting it is always none. It does not say that the value has
/// an effect.
fn read_from(root: &str, program: &str) -> Result<Vec<Policy>, String> {
    let mut found = Vec::new();
    for (hive, key) in HIVES {
        for (name, setting) in &NAMES {
            let path = format!(r"{root}\{name}");
            for (target, value) in values(key, &path)? {
                let names_us = target == "*" || target.eq_ignore_ascii_case(program);
                found.push(Policy {
                    hive: hive.clone(),
                    name: format!("{name}:{target}"),
                    value,
                    affects: if names_us {
                        setting.clone()
                    } else {
                        PolicyEffect::None
                    },
                });
            }
        }
    }
    Ok(found)
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by values() and is closed only here.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn values(hive: HKEY, path: &str) -> Result<Vec<(String, Value)>, String> {
    let failed = |step: &str, code: u32| format!("{step} {path}: system error {code}");
    let mut key = HKEY::default();
    // SAFETY: the path is a null-terminated string and the out pointer is valid for the call.
    let opened = unsafe { RegOpenKeyExW(hive, &HSTRING::from(path), None, KEY_READ, &mut key) };
    if opened == ERROR_FILE_NOT_FOUND {
        return Ok(Vec::new());
    }
    if opened != ERROR_SUCCESS {
        return Err(failed("open", opened.0));
    }
    let key = Key(key);
    let mut found = Vec::new();
    // A value name has at most 16383 characters. Policy values are short; a longer one is reported without its data.
    let mut name = vec![0u16; 16384];
    let mut data = vec![0u8; 65536];
    loop {
        let (mut name_length, mut data_length) = (name.len() as u32, data.len() as u32);
        let mut kind = 0;
        // SAFETY: both buffers outlive the call and their lengths are passed with them.
        let code = unsafe {
            RegEnumValueW(
                key.0,
                found.len() as u32,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_length,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut data_length),
            )
        };
        if code == ERROR_NO_MORE_ITEMS {
            return Ok(found);
        }
        let value = match code {
            ERROR_SUCCESS => json_value(REG_VALUE_TYPE(kind), &data[..data_length as usize]),
            windows::Win32::Foundation::ERROR_MORE_DATA => {
                json!(format!("({data_length} bytes)"))
            }
            other => return Err(failed("read", other.0)),
        };
        let target = String::from_utf16_lossy(&name[..name_length as usize]);
        found.push((target, value));
    }
}

fn json_value(kind: REG_VALUE_TYPE, data: &[u8]) -> Value {
    match kind {
        REG_SZ | REG_EXPAND_SZ => {
            let units: Vec<u16> = data
                .as_chunks()
                .0
                .iter()
                .map(|&unit| u16::from_le_bytes(unit))
                .take_while(|&u| u != 0)
                .collect();
            json!(String::from_utf16_lossy(&units))
        }
        REG_DWORD if data.len() == 4 => {
            json!(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
        }
        other => json!(format!("(type {}, {} bytes)", other.0, data.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of the policy keys under a key of this test in HKCU; the real policy keys are never written.
    struct TestRoot(String);
    impl TestRoot {
        fn new(name: &str) -> Self {
            Self(format!(
                r"Software\utai-policies-test-{}-{name}",
                std::process::id()
            ))
        }
        fn set(&self, policy: &str, target: &str, kind: REG_VALUE_TYPE, data: &[u8]) {
            let path = HSTRING::from(format!(r"{}\{policy}", self.0));
            // SAFETY: the strings and the data outlive the call and the length is passed with the data.
            let code = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &path,
                    &HSTRING::from(target),
                    kind.0,
                    Some(data.as_ptr().cast()),
                    data.len() as u32,
                )
            };
            assert_eq!(code, ERROR_SUCCESS);
        }
    }
    impl Drop for TestRoot {
        fn drop(&mut self) {
            // SAFETY: a null-terminated path to the key of this test.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str())) };
        }
    }
    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    #[test]
    fn a_policy_is_about_a_setting_when_it_names_this_program_or_all() {
        let root = TestRoot::new("targets");
        root.set("BrowserExecutableFolder", "*", REG_SZ, &wide("other"));
        root.set("UserDataFolder", "UTAI-ui.exe", REG_SZ, &wide("data"));
        root.set(
            "AdditionalBrowserArguments",
            "utai-ui.exe",
            REG_SZ,
            &wide("--x"),
        );
        root.set(
            "AdditionalBrowserArguments",
            "other.exe",
            REG_SZ,
            &wide("--y"),
        );
        root.set("ReleaseChannels", "*", REG_DWORD, &1u32.to_le_bytes());
        root.set(
            "DowngradeVersion",
            "utai-ui.exe",
            REG_SZ,
            &wide("157.0.1.2"),
        );
        let found: Vec<_> = read_from(&root.0, "utai-ui.exe")
            .unwrap()
            .into_iter()
            .map(|p| (p.hive, p.name, p.value, p.affects))
            .collect();
        let row = |name: &str, value: Value, effect| (Hive::HKCU, name.to_string(), value, effect);
        assert_eq!(
            found,
            [
                row(
                    "BrowserExecutableFolder:*",
                    json!("other"),
                    PolicyEffect::RuntimeFolder
                ),
                row(
                    "UserDataFolder:UTAI-ui.exe",
                    json!("data"),
                    PolicyEffect::UserDataFolder
                ),
                row(
                    "AdditionalBrowserArguments:utai-ui.exe",
                    json!("--x"),
                    PolicyEffect::BrowserArgs
                ),
                row(
                    "AdditionalBrowserArguments:other.exe",
                    json!("--y"),
                    PolicyEffect::None
                ),
                row("ReleaseChannels:*", json!(1), PolicyEffect::None),
                row(
                    "DowngradeVersion:utai-ui.exe",
                    json!("157.0.1.2"),
                    PolicyEffect::None
                ),
            ]
        );
    }

    #[test]
    fn the_event_says_what_was_found_or_why_nothing_could_be_read() {
        let root = TestRoot::new("event");
        root.set("UserDataFolder", "utai-ui.exe", REG_SZ, &wide("data"));
        let (level, fields, policies) = event(read_from(&root.0, "utai-ui.exe"));
        assert_eq!(json!(level), "info");
        let found = json!([{
            "hive": "HKCU",
            "name": "UserDataFolder:utai-ui.exe",
            "value": "data",
            "affects": "userDataFolder",
        }]);
        assert_eq!(fields, json!({"policies": found}));
        assert_eq!(json!(policies), found);

        // Windows takes no name of a key that is longer than 255 characters.
        let too_long = "x".repeat(300);
        let (level, fields, policies) = event(read_from(&too_long, "utai-ui.exe"));
        assert_eq!(json!(level), "warn");
        assert_eq!(fields["policies"], json!([]));
        // The number of the system's error, without its text.
        let reason = fields["reason"].as_str().unwrap();
        let begin = format!(r"open {too_long}\BrowserExecutableFolder: system error ");
        let number = reason.strip_prefix(&begin).unwrap();
        assert!(number.parse::<u32>().is_ok(), "{reason}");
        assert!(policies.is_empty());
    }

    #[test]
    fn the_policies_of_the_machine_and_of_the_user_are_read() {
        // Written out, because the names in the loader and the runtime are what counts: a slip would hide a policy.
        assert_eq!(ROOT, r"Software\Policies\Microsoft\Edge\WebView2");
        assert_eq!(
            NAMES.map(|(name, _)| name),
            [
                "BrowserExecutableFolder",
                "UserDataFolder",
                "AdditionalBrowserArguments",
                "ReleaseChannels",
                "ChannelSearchKind",
                "ReleaseChannelPreference",
                "DowngradeVersion",
            ]
        );
        assert_eq!(
            HIVES.map(|(hive, key)| (hive, key.0)),
            [
                (Hive::HKLM, HKEY_LOCAL_MACHINE.0),
                (Hive::HKCU, HKEY_CURRENT_USER.0)
            ]
        );
        // Every Windows has this key and this value, so it shows that the machine's hive can be read.
        let version = values(
            HKEY_LOCAL_MACHINE,
            r"Software\Microsoft\Windows NT\CurrentVersion",
        );
        let major = |(name, _): &(String, Value)| name == "CurrentMajorVersionNumber";
        let found = version.unwrap().into_iter().find(major);
        assert_eq!(found.map(|(_, value)| value), Some(json!(10)));
    }

    #[test]
    fn no_keys_mean_no_policies_and_odd_values_are_still_reported() {
        let root = TestRoot::new("odd");
        assert_eq!(read_from(&root.0, "utai-ui.exe"), Ok(Vec::new()));
        root.set("UserDataFolder", "*", REG_BINARY, &[1, 2, 3]);
        root.set(
            "BrowserExecutableFolder",
            "*",
            REG_SZ,
            &wide(&"x".repeat(40_000)),
        );
        let found = read_from(&root.0, "utai-ui.exe").unwrap();
        let shown: Vec<_> = found
            .iter()
            .map(|p| (p.value.clone(), p.affects.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                (json!("(80002 bytes)"), PolicyEffect::RuntimeFolder),
                (json!("(type 3, 3 bytes)"), PolicyEffect::UserDataFolder),
            ]
        );
    }
}
