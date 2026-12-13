// SPDX-License-Identifier: GPL-3.0-or-later
//! Explicit Windows environment blocks, including hidden drive entries.
use crate::{Error, Result};
use std::{
    cmp::Ordering,
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
};
use windows_sys::Win32::{
    Globalization::CompareStringOrdinal,
    System::Environment::{FreeEnvironmentStringsW, GetEnvironmentStringsW},
};

#[derive(Default, Clone)]
pub struct Environment {
    pub remove_names: Vec<OsString>,
    pub remove_prefixes: Vec<OsString>,
    pub set: Vec<(OsString, OsString)>,
}
fn compare(a: &[u16], b: &[u16]) -> Ordering {
    // SAFETY: Explicit lengths describe both live UTF-16 slices. Inputs to this
    // module are bounded by Windows' environment/command size limits.
    match unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) }
    {
        1 => Ordering::Less,
        3 => Ordering::Greater,
        _ => Ordering::Equal,
    }
}
pub fn names_equal(a: &OsStr, b: &OsStr) -> bool {
    compare(
        &a.encode_wide().collect::<Vec<_>>(),
        &b.encode_wide().collect::<Vec<_>>(),
    ) == Ordering::Equal
}
pub fn name_starts_with(name: &OsStr, prefix: &OsStr) -> bool {
    let name: Vec<_> = name.encode_wide().collect();
    let prefix: Vec<_> = prefix.encode_wide().collect();
    name.len() >= prefix.len() && compare(&name[..prefix.len()], &prefix) == Ordering::Equal
}
pub fn parent_environment() -> Result<Vec<(OsString, OsString)>> {
    // SAFETY: Windows allocates a double-NUL-terminated environment snapshot.
    let raw = unsafe { GetEnvironmentStringsW() };
    if raw.is_null() {
        return Err(Error::last("GetEnvironmentStringsW"));
    }
    let mut result = Vec::new();
    let mut offset = 0;
    // SAFETY: Each scan stops at the terminator within the Windows allocation.
    unsafe {
        while *raw.add(offset) != 0 {
            let begin = offset;
            while *raw.add(offset) != 0 {
                offset += 1;
            }
            let entry = std::slice::from_raw_parts(raw.add(begin), offset - begin);
            if let Some(split) = entry
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, c)| **c == b'=' as u16)
                .map(|(i, _)| i)
            {
                result.push((
                    OsString::from_wide(&entry[..split]),
                    OsString::from_wide(&entry[split + 1..]),
                ));
            }
            offset += 1;
        }
    }
    // SAFETY: This is the unique allocation returned by GetEnvironmentStringsW.
    unsafe {
        FreeEnvironmentStringsW(raw);
    }
    Ok(result)
}
impl Environment {
    pub fn build(&self) -> Result<Vec<u16>> {
        self.build_from(parent_environment()?)
    }
    pub fn build_from(&self, parent: Vec<(OsString, OsString)>) -> Result<Vec<u16>> {
        let mut entries: Vec<(OsString, OsString)> = Vec::new();
        for (name, value) in parent {
            if !name.to_string_lossy().starts_with('=')
                && (self.remove_names.iter().any(|n| names_equal(&name, n))
                    || self
                        .remove_prefixes
                        .iter()
                        .any(|p| name_starts_with(&name, p)))
            {
                continue;
            }
            if let Some(index) = entries.iter().position(|(n, _)| names_equal(n, &name)) {
                entries.remove(index);
            }
            entries.push((name, value));
        }
        for (name, value) in &self.set {
            let key: Vec<_> = name.encode_wide().collect();
            if key.is_empty()
                || key.contains(&0)
                || key.contains(&(b'=' as u16))
                || value.encode_wide().any(|c| c == 0)
            {
                return Err(Error::invalid("environment block"));
            }
            entries.retain(|(n, _)| !names_equal(n, name));
            entries.push((name.clone(), value.clone()));
        }
        entries.sort_by(|(a, _), (b, _)| {
            compare(
                &a.encode_wide().collect::<Vec<_>>(),
                &b.encode_wide().collect::<Vec<_>>(),
            )
        });
        let mut block = Vec::new();
        for (name, value) in entries {
            block.extend(name.encode_wide());
            block.push(b'=' as u16);
            block.extend(value.encode_wide());
            block.push(0);
        }
        if block.is_empty() {
            block.push(0);
        }
        block.push(0);
        Ok(block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn environment_is_sorted_case_insensitive_filtered_and_double_terminated() {
        let changes = Environment {
            remove_names: vec!["remove".into()],
            remove_prefixes: vec!["utai_".into(), "webview2_".into()],
            set: vec![("a".into(), "new".into())],
        };
        let block = changes
            .build_from(
                [
                    ("z", "last"),
                    ("A", "old"),
                    ("b", "second"),
                    ("C", "third"),
                    ("A_B", "underscore"),
                    ("AB", "letters"),
                    ("REMOVE", "gone"),
                    ("UtAi_Leak", "gone"),
                    ("WEBVIEW2_X", "gone"),
                    ("=R:", "hidden"),
                    ("middle", "caf\u{e9}"),
                ]
                .into_iter()
                .map(|(n, v)| (n.into(), v.into()))
                .collect(),
            )
            .unwrap();
        assert_eq!(
            String::from_utf16(&block).unwrap(),
            "=R:=hidden\0a=new\0AB=letters\0A_B=underscore\0b=second\0C=third\0middle=caf\u{e9}\0z=last\0\0"
        );
        assert_eq!(Environment::default().build_from(vec![]).unwrap(), [0, 0]);
        assert!(
            Environment {
                set: vec![("bad=name".into(), "value".into())],
                ..Environment::default()
            }
            .build_from(vec![])
            .is_err()
        );
    }
}
