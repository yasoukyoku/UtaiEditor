// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::{Value, json};

/// Public result data is codes and locations, never rejected log text or paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub code: String,
    pub link: Option<String>,
    pub end: Option<String>,
    pub method: Option<String>,
    pub file: Option<String>,
    pub line: Option<usize>,
    pub key: Option<String>,
    pub code_point: Option<String>,
    pub detail: String,
}
impl Finding {
    pub fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            link: None,
            end: None,
            method: None,
            file: None,
            line: None,
            key: None,
            code_point: None,
            detail: detail.into(),
        }
    }
    pub fn location(mut self, file: &str, line: usize, key: &str) -> Self {
        self.file = Some(file.into());
        self.line = Some(line);
        self.key = Some(key.into());
        self
    }
    pub fn json(&self) -> Value {
        json!({"code":self.code,"link":self.link,"end":self.end,"method":self.method,
            "file":self.file,"line":self.line,"key":self.key,"codePoint":self.code_point,"detail":self.detail})
    }
}
