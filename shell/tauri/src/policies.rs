// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads the WebView2 policies of the registry that the loader honours. The names are those that the linked loader
//! (WebView2LoaderStatic.lib of webview2-com-sys 0.39.1) holds; each is a key whose values are named after a program,
//! or "*" for every program. The loader also accepts the application id (AppUserModelID) of the process; the shell sets
//! none, and would have to look for it here if it ever did.
use serde_json::{Value, json};
use utai_protocol::types::{Hive, Policy, PolicyEffect};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PWSTR};

const HIVES: [(Hive, HKEY); 2] = [
    (Hive::HKLM, HKEY_LOCAL_MACHINE),
    (Hive::HKCU, HKEY_CURRENT_USER),
];
const ROOT: &str = r"Software\Policies\Microsoft\Edge\WebView2";
const NAMES: [(&str, PolicyEffect); 6] = [
    ("BrowserExecutableFolder", PolicyEffect::RuntimeFolder),
    ("UserDataFolder", PolicyEffect::UserDataFolder),
    ("AdditionalBrowserArguments", PolicyEffect::BrowserArgs),
    // These three choose among installed runtimes, which an explicit runtime folder rules out.
    ("ReleaseChannels", PolicyEffect::None),
    ("ChannelSearchKind", PolicyEffect::None),
    ("ReleaseChannelPreference", PolicyEffect::None),
];

/// Every policy value found, with its effect on the program with this file name.
pub fn read(program: &str) -> Result<Vec<Policy>, String> {
    read_from(ROOT, program)
}

fn read_from(root: &str, program: &str) -> Result<Vec<Policy>, String> {
    let mut found = Vec::new();
    for (hive, key) in HIVES {
        for (name, effect) in &NAMES {
            let path = format!(r"{root}\{name}");
            for (target, value) in values(key, &path)? {
                let applies = target == "*" || target.eq_ignore_ascii_case(program);
                found.push(Policy {
                    hive: hive.clone(),
                    name: format!("{name}:{target}"),
                    value,
                    affects: if applies {
                        effect.clone()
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
    fn a_policy_counts_when_it_names_this_program_or_all() {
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
            ]
        );
    }

    #[test]
    fn the_policies_of_the_machine_and_of_the_user_are_read() {
        // Written out, because the loader's own names are what counts: a slip here would hide every policy.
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
