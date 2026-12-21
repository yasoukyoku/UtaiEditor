// SPDX-License-Identifier: GPL-3.0-or-later
//! The settings of the user, one JSON file below the app root. Core alone writes it and knows no key. Every request
//! reads the file again, so an edit by hand counts at once and no old copy can be written back over it.
use crate::runtime::{app_error, write_log};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::{
    Value, json,
    value::{RawValue, to_raw_value},
};
use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt, fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use utai_errors::ErrorCode;
use utai_log::{Level, Logger};
use utai_protocol::{
    runtime,
    types::{ErrorObject, SettingsResult, SettingsSetAside},
};
use utai_storage::{Failure, NotWritten, PATIENCE, Read, Slot, Waited};
use windows_sys::Win32::Foundation::{ERROR_FILE_TOO_LARGE, ERROR_SHARING_VIOLATION};

const FILE: &str = r"config\settings.json";
/// Rises only when an older program would misread the file; a new key never raises it.
const FORMAT: u32 = 1;
/// An answer with the whole file has to fit into a message.
const MAX_BYTES: usize = 256 * 1024;
/// The most containers that nest in one setting. The contract allows 100 in a free JSON value, and in an answer the
/// map of all settings is the outermost one. Pages refuse an answer with more.
const MAX_NESTING: usize = 99;
/// How long no request waits for the file after a wait that ended without success. Core answers everything on one
/// thread, so many requests for a file that stays held must not each take the whole wait.
const NO_WAIT: Duration = Duration::from_secs(5);

pub(crate) struct Settings {
    root: PathBuf,
    log: Arc<Logger>,
    /// Told in every answer until core ends, because one answer reaches one window and can be lost.
    set_aside: Option<SettingsSetAside>,
    no_wait_until: Option<Instant>,
}

/// Why `Settings::set` is an error.
pub(crate) struct Refused {
    pub error: ErrorObject,
    /// The file has the value all the same: only the last flush failed.
    pub written: bool,
}
impl From<ErrorObject> for Refused {
    fn from(error: ErrorObject) -> Self {
        Self {
            error,
            written: false,
        }
    }
}

/// What the file holds. The text of every value that no request changes is kept byte for byte, also of what this
/// version does not know.
struct Content {
    /// The fields beside `values`, `format` among them.
    others: BTreeMap<String, Box<RawValue>>,
    values: BTreeMap<String, Setting>,
}

#[derive(Serialize)]
#[serde(transparent)]
struct Setting {
    text: Box<RawValue>,
    /// The same as an answer carries it.
    #[serde(skip)]
    value: Value,
}

/// The fields of a JSON object in their order, so that a name that stands twice is seen.
struct Fields(Vec<(String, Box<RawValue>)>);

enum Parsed {
    Content(Content),
    /// The number of a format that only a newer version knows.
    Newer(u32),
}

#[derive(Serialize)]
#[serde(untagged)]
enum Field<'a> {
    Kept(&'a RawValue),
    Values(&'a BTreeMap<String, Setting>),
}

impl Settings {
    pub fn new(root: PathBuf, log: Arc<Logger>) -> Self {
        Self {
            root,
            log,
            set_aside: None,
            no_wait_until: None,
        }
    }

    /// All settings, or the one with this key if it is there.
    pub fn get(&mut self, key: Option<&str>) -> Result<SettingsResult, ErrorObject> {
        let (content, _) = self.read(self.deadline())?;
        let values = content.values.into_iter();
        Ok(SettingsResult {
            values: values
                .filter(|(name, _)| key.is_none_or(|key| key == name))
                .map(|(name, setting)| (name, setting.value))
                .collect(),
            set_aside: self.set_aside.clone(),
        })
    }

    /// Changes one key.
    pub fn set(&mut self, key: &str, value: &Value) -> Result<(), Refused> {
        // Otherwise the next read would find a bad file. The decoder of the request has checked all the rest.
        if !nests_at_most(MAX_NESTING, value) {
            let detail = format!("A setting has at most {MAX_NESTING} nested containers.");
            return Err(utai_ipc::malformed("core", detail).into());
        }
        let until = self.deadline();
        loop {
            let (mut content, slot) = self.read(until)?;
            let setting = Setting {
                text: to_raw_value(value).expect("a JSON value has a text"),
                value: value.clone(),
            };
            content.values.insert(key.into(), setting);
            let bytes = content.bytes();
            if bytes.len() > MAX_BYTES {
                return Err(self
                    .refused(ErrorCode::StorageCannotWrite, ERROR_FILE_TOO_LARGE)
                    .into());
            }
            match slot.write(&bytes, until) {
                Ok(waited) => {
                    self.held(waited, true);
                    self.changed(key);
                    return Ok(());
                }
                Err(NotWritten::Failed(failure)) if failure.replaced => {
                    self.changed(key);
                    return Err(Refused {
                        error: self.failed(ErrorCode::StorageCannotWrite, &failure),
                        written: true,
                    });
                }
                Err(error) => self.again(error, until, ErrorCode::StorageCannotWrite)?,
            }
        }
    }
    /// The value is the user's business; the log gets only the key.
    fn changed(&self, key: &str) {
        self.log(Level::Info, "settings.changed", json!({"key":key}), None);
    }

    /// The content with the right to write it. A bad file goes aside first, and then there is none.
    fn read(&mut self, until: Instant) -> Result<(Content, Slot), ErrorObject> {
        loop {
            if fs::metadata(self.path()).is_ok_and(|file| file.len() > MAX_BYTES as u64) {
                return Err(self.refused(ErrorCode::StorageCannotRead, ERROR_FILE_TOO_LARGE));
            }
            let found = match utai_storage::read(&self.root, FILE, until) {
                Read::Absent(slot) => return Ok((Content::empty(), slot)),
                Read::Unreadable(failure) => {
                    return Err(self.failed(ErrorCode::StorageCannotRead, &failure));
                }
                Read::Found(found) => found,
            };
            let (detail, bad) = match found.parse(parse) {
                Ok((Parsed::Content(content), slot)) => return Ok((content, slot)),
                // The right to write ends here with the slot.
                Ok((Parsed::Newer(format), _)) => return Err(self.newer(format)),
                Err(bad) => bad,
            };
            match bad.set_aside(until) {
                Ok(kept_as) => {
                    let set_aside = SettingsSetAside {
                        path: self.path().to_string_lossy().into(),
                        kept_as: kept_as.to_string_lossy().into(),
                        detail,
                    };
                    self.log(
                        Level::Warn,
                        "settings.setAside",
                        json!(set_aside),
                        Some(ErrorCode::StorageCorrupt),
                    );
                    self.set_aside = Some(set_aside);
                }
                Err(error) => self.again(error, until, ErrorCode::StorageCannotRead)?,
            }
        }
    }

    /// Whether to read the file again after a step that changed nothing: somebody else has changed it meanwhile and
    /// there is time left.
    fn again(
        &mut self,
        error: NotWritten,
        until: Instant,
        code: ErrorCode,
    ) -> Result<(), ErrorObject> {
        match error {
            NotWritten::Changed if Instant::now() < until => Ok(()),
            NotWritten::Changed => Err(self.refused(code, ERROR_SHARING_VIOLATION)),
            NotWritten::Failed(failure) => Err(self.failed(code, &failure)),
        }
    }

    fn path(&self) -> PathBuf {
        self.root.join(FILE)
    }
    fn deadline(&self) -> Instant {
        let now = Instant::now();
        match self.no_wait_until {
            Some(until) if now < until => now,
            _ => now + PATIENCE,
        }
    }

    fn failed(&mut self, code: ErrorCode, failure: &Failure) -> ErrorObject {
        self.held(failure.waited, failure.replaced);
        if failure.waited.is_some() {
            self.no_wait_until = Some(Instant::now() + NO_WAIT);
        }
        self.refused(code, failure.os_error as u32)
    }
    fn refused(&self, code: ErrorCode, os_error: u32) -> ErrorObject {
        // Fixed text: Windows words its errors in the language of the user.
        let detail = match code {
            ErrorCode::StorageCannotWrite => "The settings file could not be written.",
            _ => "The settings file could not be read, so nothing is written to it.",
        };
        self.error(
            code,
            json!({"path":self.path(),"os_error":os_error}),
            detail,
        )
    }
    fn newer(&self, format: u32) -> ErrorObject {
        self.error(
            ErrorCode::StorageFormatNewer,
            json!({"path":self.path(),"format":format}),
            "A newer version wrote the settings file.",
        )
    }
    fn error(&self, code: ErrorCode, params: Value, detail: &str) -> ErrorObject {
        self.log(Level::Warn, "settings.refused", params.clone(), Some(code));
        app_error(code, params, detail)
    }
    /// How long files are held on the machines of users is only known from this line.
    fn held(&self, waited: Option<Waited>, ok: bool) {
        if let Some(waited) = waited {
            let fields = json!({"path":self.path(),"tries":waited.tries,"waited_ms":waited.time.as_millis() as u64,"os_error":waited.os_error,"ok":ok});
            self.log(Level::Warn, "storage.held", fields, None);
        }
    }
    fn log(&self, level: Level, event: &str, fields: Value, code: Option<ErrorCode>) {
        write_log(&self.log, level, event, fields, code.map(ErrorCode::as_str));
    }
}

impl Content {
    fn empty() -> Self {
        let format = to_raw_value(&FORMAT).expect("a number has a text");
        Self {
            others: BTreeMap::from([("format".into(), format)]),
            values: BTreeMap::new(),
        }
    }
    /// Indented and sorted, because a person may read and edit it.
    fn bytes(&self) -> Vec<u8> {
        let others = self.others.iter();
        let mut fields: BTreeMap<_, _> = others
            .map(|(name, text)| (name.as_str(), Field::Kept(text)))
            .collect();
        fields.insert("values", Field::Values(&self.values));
        let mut bytes = serde_json::to_vec_pretty(&fields).expect("every part is JSON text");
        bytes.push(b'\n');
        bytes
    }
}

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = Fields;
            fn expecting(&self, text: &mut fmt::Formatter) -> fmt::Result {
                text.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Fields, A::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }
        deserializer.deserialize_map(Object)
    }
}
impl Fields {
    /// By name. If a name stands twice, one of the two would be gone after the next write.
    fn unique(self) -> Result<BTreeMap<String, Box<RawValue>>, String> {
        let mut unique = BTreeMap::new();
        for (name, text) in self.0 {
            match unique.entry(name) {
                Entry::Vacant(free) => free.insert(text),
                Entry::Occupied(taken) => {
                    return Err(format!("{} stands twice", quoted(taken.key())));
                }
            };
        }
        Ok(unique)
    }
}

/// The reason why a file is bad is for the answer and the log. It is in our own words, since those of the parser quote
/// what the user wrote, at any length. Only names are quoted, and not all of a long one.
fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    // Some editors begin a file with a byte order mark.
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let fields: Fields = serde_json::from_slice(text).map_err(|error| {
        let what = if error.is_data() {
            "a JSON object"
        } else {
            "valid JSON"
        };
        let (line, column) = (error.line(), error.column());
        format!("not {what} (line {line}, column {column})")
    })?;
    // First of all, since a newer version may have changed the meaning of everything else.
    let format = fields.0.iter().find(|(name, _)| name == "format");
    match format.map(|(_, text)| serde_json::from_str(text.get())) {
        Some(Ok(format)) if format > FORMAT => return Ok(Parsed::Newer(format)),
        Some(Ok(FORMAT)) => {}
        _ => return Err("\"format\" is missing or not an integer from 1 to 2^32 - 1".into()),
    }
    let mut others = fields.unique()?;
    let values = others.remove("values").ok_or("\"values\" is missing")?;
    let values: Fields = serde_json::from_str(values.get())
        .map_err(|_| "\"values\" is not an object with valid names")?;
    let values = values.unique()?.into_iter().map(|(name, text)| {
        let setting = setting(text).ok_or_else(|| {
            format!(
                "no message can carry the value of {}: it has an integer above 2^53 - 1, a number out of range, \
                 half of a surrogate pair or more than {MAX_NESTING} nested containers",
                quoted(&name)
            )
        })?;
        Ok((name, setting))
    });
    let values = values.collect::<Result<_, String>>()?;
    Ok(Parsed::Content(Content { others, values }))
}
fn quoted(name: &str) -> String {
    let start: String = name.chars().take(64).collect();
    format!("\"{start}\"")
}

/// None if the contract lets no message carry the value.
fn setting(text: Box<RawValue>) -> Option<Setting> {
    let value = serde_json::from_str(text.get()).ok()?;
    let (value, _) = runtime::project("JsonValue", value).ok()?;
    nests_at_most(MAX_NESTING, &value).then_some(Setting { text, value })
}
fn nests_at_most(limit: usize, value: &Value) -> bool {
    let Some(inside) = limit.checked_sub(1) else {
        return !value.is_array() && !value.is_object();
    };
    match value {
        Value::Array(items) => items.iter().all(|item| nests_at_most(inside, item)),
        Value::Object(members) => members.values().all(|item| nests_at_most(inside, item)),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(text: &str) -> String {
        match parse(text.as_bytes()) {
            Ok(_) => panic!("{text} is good"),
            Err(reason) => reason,
        }
    }

    #[test]
    fn every_mistake_of_a_hand_edit_makes_the_file_bad_and_has_its_reason() {
        let nested = |depth| format!(r#"{{"a":{}{}}}"#, "[".repeat(depth), "]".repeat(depth));
        for (values, start) in [
            ("[1]", "\"values\" is not an object"),
            (r#""my words""#, "\"values\" is not an object"),
            (r#"{"\ud83c":1}"#, "\"values\" is not an object"),
            (r#"{"a/b":1,"a\/b":2}"#, "\"a/b\" stands twice"),
            (r#"{"a":9007199254740992}"#, "no message can carry"),
            (r#"{"a":-1e300}"#, "no message can carry"),
            (r#"{"a":1e999}"#, "no message can carry the value of \"a\""),
            (r#"{"a":"my words\ud83c"}"#, "no message can carry"),
            (&nested(100), "no message can carry"),
            (&nested(200), "no message can carry"),
        ] {
            let reason = reason(&format!(r#"{{"format":1,"values":{values}}}"#));
            assert!(reason.starts_with(start), "{values}: {reason}");
            assert!(!reason.contains("my words"), "{values}: {reason}");
        }
        for (text, start) in [
            ("", "not valid JSON (line 1, column 0)"),
            (r#"{"format":1,"values":{"#, "not valid JSON (line 1,"),
            (
                "{\"format\":1,\n\"values\":{}} // my words",
                "not valid JSON (line 2, column 14)",
            ),
            ("[]", "not a JSON object"),
            (r#""my words""#, "not a JSON object"),
            (r#"{"values":{}}"#, "\"format\" is missing"),
            (r#"{"format":0,"values":{}}"#, "\"format\" is missing"),
            (r#"{"format":-1,"values":{}}"#, "\"format\" is missing"),
            (r#"{"format":1.0,"values":{}}"#, "\"format\" is missing"),
            (r#"{"format":"my words"}"#, "\"format\" is missing"),
            (
                r#"{"format":4294967296,"values":{}}"#,
                "\"format\" is missing",
            ),
            (r#"{"format":1}"#, "\"values\" is missing"),
            (
                r#"{"format":1,"values":{"a":1},"values":{"b":2}}"#,
                "\"values\" stands twice",
            ),
            (
                r#"{"format":1,"mine":1,"mine":2,"values":{}}"#,
                "\"mine\" stands twice",
            ),
        ] {
            let reason = reason(text);
            assert!(reason.starts_with(start), "{text}: {reason}");
            assert!(!reason.contains("my words"), "{text}: {reason}");
        }
        let long = format!(
            r#"{{"format":1,"values":{{"{0}":1,"{0}":2}}}}"#,
            "x".repeat(9999)
        );
        assert_eq!(reason(&long).len(), "\"\" stands twice".len() + 64);
    }

    #[test]
    fn a_newer_format_is_seen_whatever_else_the_file_holds() {
        for text in [
            r#"{"format":2,"values":[9007199254740992]}"#,
            r#"{"format":2,"mine":1,"mine":2}"#,
        ] {
            assert!(matches!(parse(text.as_bytes()), Ok(Parsed::Newer(2))));
        }
    }
}
