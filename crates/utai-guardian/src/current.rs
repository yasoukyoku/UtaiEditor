// SPDX-License-Identifier: GPL-3.0-or-later
//! The version that a start without a plan takes: `app/current.json` names it (ADR-0018 item 15a). Anybody can have
//! written that file, or a part of the program can be missing. Nothing is made on the disk here, so a start that finds no
//! plan leaves nothing behind: the launcher can lie alone in a folder that is no app root.
use crate::runtime::error;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Instant,
};
use utai_errors::ErrorCode;
use utai_protocol::types::ErrorObject;
use utai_storage::{PATIENCE, check_name, retry};

/// The most that is read of the file, far above what it needs.
const LIMIT: usize = 64 * 1024;

/// Why there is no plan, and whether a part of the program is missing or damaged. Else something keeps the guardian from
/// reading it.
type NotFound = (ErrorObject, bool);

/// The launch plan of the version that is current below this app root. No other version is looked for: nobody has said
/// that it is whole.
pub fn plan(app_root: &Path) -> Result<PathBuf, NotFound> {
    let app = app_root.join("app");
    let current = app.join("current.json");
    let version = version(&read(&current)?).map_err(|detail| damaged(&current, &detail))?;
    let plan = app.join(version).join("plan.json");
    find(&plan)?;
    Ok(plan)
}

/// Whether there is such a file. A folder in its place would look like a file that another program holds.
fn find(file: &Path) -> Result<(), NotFound> {
    match fs::metadata(file) {
        Ok(found) if found.is_file() => Ok(()),
        Ok(_) => Err(damaged(file, "It is no file.")),
        Err(error) => Err(unreadable(file, &error)),
    }
}

fn read(file: &Path) -> Result<Vec<u8>, NotFound> {
    find(file)?;
    let (read, _) = retry(Instant::now() + PATIENCE, || beginning(File::open(file)?));
    match read {
        Ok(bytes) if bytes.len() > LIMIT => Err(damaged(file, "It is too large.")),
        Ok(bytes) => Ok(bytes),
        Err(error) => Err(unreadable(file, &error)),
    }
}

/// At most one byte more than a file may have, which tells that it is too large.
fn beginning(file: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The version that these bytes name, or what is wrong with them. A later version of the program can add other fields.
fn version(bytes: &[u8]) -> Result<String, String> {
    // Some editors begin a file with a byte order mark, and core takes such a file too.
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let current: Value = serde_json::from_slice(text).map_err(|error| error.to_string())?;
    let version = current["version"].as_str();
    let version = version.ok_or("It has no version that is a text.")?;
    // One name below `app`, and never a path that leaves it.
    check_name(version)?;
    Ok(version.into())
}

fn damaged(file: &Path, detail: &str) -> NotFound {
    let error = error(ErrorCode::StorageCorrupt, json!({"path": file}), detail);
    (error, true)
}

fn unreadable(file: &Path, why: &io::Error) -> NotFound {
    let error = error(
        ErrorCode::StorageCannotRead,
        json!({"path": file, "os_error": why.raw_os_error().unwrap_or(0)}),
        "A file that says what to start could not be read.",
    );
    // No file can have a name that Windows refuses.
    let missing = matches!(
        why.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::InvalidFilename
    );
    (error, missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    /// An app root with the plan of the version 1.2.3-beta, and a plan beside `app` that no name may reach.
    struct Root(PathBuf);
    impl Root {
        fn new() -> Self {
            let run = utai_ipc::RunId::generate().unwrap();
            let root = std::env::temp_dir().join(format!("utai-current-{}", &run.as_str()[..8]));
            for folder in ["app/1.2.3-beta", "outside"] {
                fs::create_dir_all(root.join(folder)).unwrap();
                fs::write(root.join(folder).join("plan.json"), "{}").unwrap();
            }
            // As the plan of a version without a name.
            fs::write(root.join("app/plan.json"), "{}").unwrap();
            Self(root)
        }
        fn current(&self) -> PathBuf {
            self.0.join("app").join("current.json")
        }
        /// The plan with this file, else the code of the error and whether a part is missing or damaged.
        fn plan(&self, current: impl AsRef<[u8]>) -> Result<PathBuf, (String, bool)> {
            fs::write(self.current(), current).unwrap();
            self.found()
        }
        fn found(&self) -> Result<PathBuf, (String, bool)> {
            plan(&self.0).map_err(|(error, incomplete)| (error.code, incomplete))
        }
        fn named(&self, version: &str) -> Result<PathBuf, (String, bool)> {
            self.plan(json!({"version": version}).to_string())
        }
    }
    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn missing<T>() -> Result<T, (String, bool)> {
        Err(("STORAGE_CANNOT_READ".into(), true))
    }
    fn corrupt<T>() -> Result<T, (String, bool)> {
        Err(("STORAGE_CORRUPT".into(), true))
    }

    #[test]
    fn the_file_names_the_plan() {
        let root = Root::new();
        let plan = root.0.join("app").join("1.2.3-beta").join("plan.json");
        for current in [
            r#"{"version":"1.2.3-beta"}"#,
            // With a byte order mark.
            "\u{feff}{\"version\": \"1.2.3-beta\"}\r\n",
            r#"{"previous":"1.2.2","version":"1.2.3-beta","channel":{"name":"beta"}}"#,
        ] {
            assert_eq!(root.plan(current), Ok(plan.clone()), "{current}");
        }
        // Windows finds the same folder.
        assert_eq!(fs::read(root.named("1.2.3-BETA").unwrap()).unwrap(), b"{}");
        // The largest file that is read, and one byte more.
        let mut current = br#"{"version":"1.2.3-beta"}"#.to_vec();
        current.resize(LIMIT, b' ');
        assert_eq!(root.plan(&current), Ok(plan));
        current.push(b' ');
        assert_eq!(root.plan(&current), corrupt());
        // A larger one is not read to its end.
        let larger = io::repeat(b' ').take(4 * LIMIT as u64);
        assert_eq!(beginning(larger).unwrap().len(), LIMIT + 1);
    }

    #[test]
    fn a_file_without_a_version_is_damaged() {
        let root = Root::new();
        let utf16: Vec<u8> = "\u{feff}{\"version\":\"1.2.3-beta\"}"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for current in [
            &b""[..],
            b"\0\0\0\0",
            b"\xef\xbb\xbf",
            br#"{"version":"1.2.3-beta""#,
            br#"{"version":"1.2.3-beta"}}"#,
            b"{\"version\":\"1.2.3-beta\xff\"}",
            br#"{"version":"1.2.3-beta\ud800"}"#,
            &utf16,
            b"1.2.3-beta",
            br#""1.2.3-beta""#,
            br#"["1.2.3-beta"]"#,
            b"null",
            b"{}",
            br#"{"Version":"1.2.3-beta"}"#,
            br#"{"version":null}"#,
            br#"{"version":1.2}"#,
            br#"{"version":["1.2.3-beta"]}"#,
            "[".repeat(LIMIT).as_bytes(),
        ] {
            let shown = String::from_utf8_lossy(&current[..current.len().min(40)]);
            assert_eq!(root.plan(current), corrupt(), "{shown}");
        }
    }

    #[test]
    fn a_name_stays_below_the_folder_of_the_versions() {
        let root = Root::new();
        let absolute = root.0.join("outside");
        let verbatim = format!(r"\\?\{}", absolute.display());
        for name in [
            "",
            ".",
            "..",
            r"..\outside",
            "../outside",
            r"1.2.3-beta\..\..\outside",
            "1.2.3-beta/",
            &verbatim,
            absolute.to_str().unwrap(),
            "C:outside",
            "1.2.3-beta:stream",
            "1.2.3-beta.",
            "1.2.3-beta ",
            "1.2.3-*",
            "1.2.3-beta\0",
            "nul",
            "COM1.2.3",
        ] {
            assert_eq!(root.named(name), corrupt(), "{name:?}");
        }
    }

    #[test]
    fn a_part_that_is_missing_is_not_looked_for_elsewhere() {
        let root = Root::new();
        // No file names a version, although there is one.
        assert_eq!(root.found(), missing());
        // The version is not there, or no version can have the name.
        assert_eq!(root.named("1.2.3"), missing());
        assert_eq!(root.named(&"1".repeat(300)), missing());
        assert_eq!(root.named(&"1".repeat(60_000)), missing());
        let folder = root.0.join("app/1.2.4");
        fs::create_dir(&folder).unwrap();
        assert_eq!(root.named("1.2.4"), missing());
        // Folders have the names of the files.
        fs::create_dir(folder.join("plan.json")).unwrap();
        assert_eq!(root.named("1.2.4"), corrupt());
        fs::remove_file(root.current()).unwrap();
        fs::create_dir(root.current()).unwrap();
        assert_eq!(root.found(), corrupt());
        // Neither has the folder of all versions, as where the launcher lies alone.
        fs::remove_dir_all(root.0.join("app")).unwrap();
        assert_eq!(root.found(), missing());
        fs::write(root.0.join("app"), "").unwrap();
        assert_eq!(root.found(), missing());
    }

    /// Nothing is missing then, and the user can do something about it.
    #[test]
    fn a_file_that_another_program_holds_is_no_damage() {
        let root = Root::new();
        root.named("1.2.3-beta").unwrap();
        let mut open = OpenOptions::new();
        let held = open.read(true).share_mode(0).open(root.current()).unwrap();
        let (error, incomplete) = plan(&root.0).unwrap_err();
        assert_eq!(error.code, "STORAGE_CANNOT_READ");
        assert_eq!(error.params["os_error"], 32);
        assert_eq!(error.params["path"], json!(root.current()));
        assert!(!incomplete);
        drop(held);
        root.found().unwrap();
    }
}
