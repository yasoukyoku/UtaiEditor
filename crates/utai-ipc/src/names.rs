// SPDX-License-Identifier: MIT OR Apache-2.0
use std::fmt;
#[cfg(windows)]
use std::io;
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RunId(String);
impl RunId {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        if value.len() == 32
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(value.into()))
        } else {
            Err("run id must be 32 lowercase hexadecimal digits")
        }
    }
    #[cfg(windows)]
    pub fn generate() -> io::Result<Self> {
        Ok(Self(crate::pipe::random_hex::<16>()?))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for RunId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}
