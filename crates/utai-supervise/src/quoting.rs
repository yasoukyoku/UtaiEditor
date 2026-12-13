// SPDX-License-Identifier: GPL-3.0-or-later
use crate::{Error, Result};
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::Path};

/// Quote one argument according to CommandLineToArgvW's backslash/quote rules.
/// Always quoting also makes the executable's first argument unambiguous.
pub fn quote(argument: &OsStr) -> Result<Vec<u16>> {
    let mut out = vec![b'"' as u16];
    let mut slashes = 0;
    for c in argument.encode_wide() {
        if c == 0 {
            return Err(Error::invalid("command line"));
        }
        if c == b'\\' as u16 {
            slashes += 1;
            continue;
        }
        if c == b'"' as u16 {
            out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2 + 1));
        } else {
            out.extend(std::iter::repeat_n(b'\\' as u16, slashes));
        }
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    out.push(b'"' as u16);
    Ok(out)
}
pub fn command_line(exe: &Path, args: &[std::ffi::OsString]) -> Result<Vec<u16>> {
    if !exe.is_absolute() {
        return Err(Error::invalid("absolute executable path"));
    }
    let mut out = quote(exe.as_os_str())?;
    for arg in args {
        out.push(b' ' as u16);
        out.extend(quote(arg)?);
    }
    out.push(0);
    if out.len() > 32767 {
        return Err(Error::invalid("command line length"));
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting_preserves_empty_quotes_backslashes_and_unicode() {
        for (arg, expected) in [
            ("", "\"\""),
            ("a b", "\"a b\""),
            ("a\"b", "\"a\\\"b\""),
            ("end\\", "\"end\\\\\""),
            (r#"a\"b"#, r#""a\\\"b""#),
            (r"a\b", r#""a\b""#),
            (r"a b\", r#""a b\\""#),
            ("caf\u{e9}", "\"caf\u{e9}\""),
        ] {
            assert_eq!(
                String::from_utf16(&quote(OsStr::new(arg)).unwrap()).unwrap(),
                expected
            );
        }
        assert!(quote(OsStr::new("bad\0arg")).is_err());
        let exe = std::env::temp_dir()
            .join("folder with spaces")
            .join("child.exe");
        let args: [std::ffi::OsString; 2] = ["one two".into(), r"last\".into()];
        let mut expected: Vec<_> = format!(r#""{}" "one two" "last\\""#, exe.display())
            .encode_utf16()
            .collect();
        expected.push(0);
        assert_eq!(command_line(&exe, &args).unwrap(), expected);
        assert!(command_line(Path::new("relative.exe"), &[]).is_err());
    }
}
