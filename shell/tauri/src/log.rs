// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell's own log file, with one JSON object per line like the files of the other processes (ADR-0013 item 17).
//! What cannot go there goes to stderr, which the guardian drains. Identifiers and sentences are English; data values
//! stay as they are.
use crate::SHELL;
use serde_json::{Map, Value, json};
use std::fmt::Debug;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;
use utai_log::{Level, Logger};
use utai_protocol::methods::{
    SHELL_PIN_CHECK, SHELL_REFUSED, SHELL_RENDERER_GONE, SHELL_UI_AUDIO_EMITTED,
};

static LOG: OnceLock<Logger> = OnceLock::new();
/// When the first line was written.
static FIRST_LINE: OnceLock<Instant> = OnceLock::new();

/// Opens the log file that the guardian's variables name. The shell runs without one too, for hand runs and because a
/// log that cannot be opened must not keep the windows away.
pub fn open(var: impl Fn(&str) -> Option<String>) {
    match file(var) {
        Ok(logger) => {
            let _ = LOG.set(logger);
        }
        Err(reason) => event("shell.logNotOpened", json!({"reason": reason})),
    }
}

fn file(var: impl Fn(&str) -> Option<String>) -> Result<Logger, String> {
    let required = |name: &str| var(name).ok_or_else(|| format!("{name} is not set"));
    let folder = PathBuf::from(required("UTAI_LOG_DIR")?);
    if !folder.is_absolute() {
        return Err("UTAI_LOG_DIR is not an absolute path".into());
    }
    let run = required("UTAI_RUN_ID")?;
    let instance = var("UTAI_INSTANCE").unwrap_or_else(|| SHELL.into());
    std::fs::create_dir_all(&folder)
        .and_then(|()| Logger::new(&folder, &instance, SHELL, &run))
        .map_err(|error| english(&error))
}

pub fn event(name: &str, fields: Value) {
    put(name, None, fields);
}

/// For an event whose level depends on what happened.
pub fn event_at(name: &str, level: Level, fields: Value) {
    put(name, Some(level), fields);
}

pub fn since_first_line_ms() -> u64 {
    FIRST_LINE.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn put(name: &str, level: Option<Level>, fields: Value) {
    FIRST_LINE.get_or_init(Instant::now);
    if let Some(line) = write(LOG.get(), name, level, fields) {
        // A closed stderr must not stop the shell, so a failed write is ignored; eprintln! would panic.
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    }
}

/// Writes the event to the log file, or gives the line back that has to go to stderr instead. Without a level it has
/// the one of `describe`.
fn write(log: Option<&Logger>, name: &str, level: Option<Level>, fields: Value) -> Option<String> {
    let (usual, message) = describe(name);
    let level = level.unwrap_or(usual);
    let code = fields.pointer("/error/code").and_then(Value::as_str);
    let map = fields.as_object().cloned().unwrap_or_else(|| {
        let mut map = Map::new();
        map.insert("value".into(), fields.clone());
        map
    });
    let mut line = json!({"lvl": level, "role": SHELL, "evt": name, "msg": message, "f": fields});
    if let Some(log) = log {
        match log.log(level, name, message, map, code) {
            Ok(()) => return None,
            Err(error) => line["logError"] = json!(english(&error)),
        }
    }
    Some(line.to_string())
}

/// The level and the sentence of an event. docs/dev/shell.md says more about the events of the link.
fn describe(name: &str) -> (Level, &'static str) {
    use Level::{Error, Info, Warn};
    match name {
        "shell.policies" => (
            Info,
            "The shell looked for WebView2 policies on this machine.",
        ),
        "shell.logNotOpened" => (
            Warn,
            "The shell has no log file; its lines go to the standard error stream.",
        ),
        "shell.panic" => (Error, "A thread of the shell panicked."),
        "crash.capture" => (Info, "The shell prepared for a crash."),
        "crash.channelFailed" => (
            Error,
            "The shell could not connect to the dump server and runs without it.",
        ),
        "crash.panicDump" => (Info, "The request for the dump of a panic ended."),
        "shell.failed" => (
            Error,
            "The shell ends because it cannot go on; the error says why.",
        ),
        "shell.engineSlow" => (
            Warn,
            "The web engine gave up its start, and the shell starts it again.",
        ),
        "shell.engineBusy" => (
            Warn,
            "The web engine ended at once, as it does while another one, mostly that of the last run, holds the data \
             folder. The shell starts it again.",
        ),
        "shell.engineNotEnded" => (
            Warn,
            "A process of a web engine that was given up could not be ended.",
        ),
        "shell.engineMade" => (Info, "The web engine is ready for its windows."),
        "shell.notPosted" => (Error, "Work for the main thread could not be handed over."),
        "shell.reentered" => (
            Error,
            "The shell's state was asked for while it was in use.",
        ),
        SHELL_REFUSED => (Error, "The shell refused to start."),
        SHELL_PIN_CHECK => (Info, "The web engine was compared with the bundled one."),
        SHELL_RENDERER_GONE => (Warn, "A process of the web engine ended or stopped."),
        SHELL_UI_AUDIO_EMITTED => (Error, "A page of the UI plays audio."),
        "relay.missing" => (Error, "A message came before the relay was made."),
        "relay.reentered" => (Error, "The relay was asked for while it was in use."),
        "window.opened" => (Info, "A window was opened."),
        "window.shown" => (Info, "The main window is on the screen for the first time."),
        "window.closed" => (Info, "A window was closed."),
        "window.notOpened" => (
            Warn,
            "A window that was open before the shell started again could not be opened.",
        ),
        "window.paramsLeftOut" => (
            Warn,
            "The guardian does not know the parameters of every window, because they are too large for one message.",
        ),
        "window.notShown" => (Warn, "A window could not be shown."),
        "window.notClosed" => (Warn, "A window could not be closed."),
        "window.navigationBlocked" => (Warn, "A page tried to leave the UI."),
        "window.popupBlocked" => (Warn, "A page tried to open a window of its own."),
        "window.permissionDenied" => (Warn, "A page asked for a permission and did not get it."),
        "page.loaded" => (Info, "The first page of the main window has loaded."),
        "page.notLoaded" => (Warn, "The page of a window did not load."),
        "page.fileNotRead" => (
            Warn,
            "A file of the UI could not be read, so the page did not get it.",
        ),
        "page.replaced" => (
            Info,
            "A page ended because its window shows another document.",
        ),
        "page.batchesLost" => (Warn, "Batches of a page did not arrive."),
        "page.notificationsMissed" => (Info, "Notifications passed while the window had no page."),
        "page.messageDropped" => (Warn, "A message from or for a page was dropped."),
        "page.heldDropped" => (Warn, "Messages that waited for the link were given up."),
        "page.answerDropped" => (Info, "The page that asked is gone; its answer was dropped."),
        "page.notReached" => (Warn, "A message could not be handed to a page."),
        "guardian.notSent" => (Warn, "A message for the guardian could not be sent."),
        "guardian.notAnswered" => (
            Warn,
            "The guardian did not say which windows were open before.",
        ),
        "clock.buffer" => (
            Info,
            "The pages of this engine have a buffer for the clock.",
        ),
        "clock.posted" => (Info, "A page was given the buffer of the clock."),
        "clock.bufferFailed" => (Warn, "A page could not be given the buffer of the clock."),
        "clock.connected" => (Info, "The first clock record of audio came."),
        // Not a warning: audio does not serve this pipe yet.
        "clock.unreachable" => (Info, "No clock record comes from audio."),
        "clock.lost" => (Warn, "The connection to audio's clock ended."),
        "clock.copied" => (
            Info,
            "The time from audio's clock to the buffer of the pages.",
        ),
        "core.disabled" => (Warn, "The shell runs without a link to core."),
        "core.linkNotStarted" => (Error, "The link thread could not be started."),
        "core.linkFailed" => (Error, "The link thread ended by a fault of its own."),
        "core.connected" => (Info, "The link to core is up."),
        "core.unreachable" => (Warn, "An attempt to connect to core failed."),
        "core.lost" => (Warn, "The connection to core ended."),
        "core.closed" => (Info, "The shell closed its connection to core."),
        "link.stats" => (Info, "The link ended with its final traffic counts."),
        "core.protocolError" => (Warn, "A message of core broke the protocol."),
        "core.notificationDropped" => (Warn, "A notification of core is not passed on."),
        "core.requestRefused" => (Warn, "A request of core was refused."),
        "core.clockDropped" => (
            Warn,
            "Core sent a clock record, which the shell does not take.",
        ),
        "core.notSent" => (Warn, "A message for core could not be sent."),
        "core.evicted" => (Warn, "A request for core was given up to make room."),
        _ => (Warn, NOT_DESCRIBED),
    }
}
const NOT_DESCRIBED: &str = "This event has no description.";

/// The Debug form of an error without the text of the operating system, which is in the language of Windows.
pub fn english(error: &impl Debug) -> String {
    utai_log::without_system_text(&format!("{error:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const RUN: &str = "0123456789abcdef0123456789abcdef";

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("utai-shell-log-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn logger(folder: &Path, instance: Option<&str>) -> Result<Logger, String> {
        file(|name| match name {
            "UTAI_LOG_DIR" => folder.to_str().map(Into::into),
            "UTAI_RUN_ID" => Some(RUN.into()),
            "UTAI_INSTANCE" => instance.map(Into::into),
            _ => None,
        })
    }

    #[test]
    fn events_go_to_the_file_of_the_instance_and_not_to_stderr() {
        let folder = Folder::new("file");
        // The folder is made when it is missing.
        let log = logger(&folder.0.join("logs"), Some("shell-a")).unwrap();
        let error = crate::coded("SHELL_WINDOW_FAILED", "no window");
        assert_eq!(
            write(Some(&log), "shell.failed", None, json!({"error": error})),
            None
        );
        assert_eq!(
            write(Some(&log), "page.batchesLost", None, json!({"count": 2})),
            None
        );

        let path = folder.0.join("logs/shell-a.01234567.0.jsonl");
        let text = std::fs::read_to_string(path).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["role"], "shell");
        assert_eq!(lines[0]["run"], RUN);
        assert_eq!(lines[0]["lvl"], "error");
        assert_eq!(lines[0]["evt"], "shell.failed");
        assert_eq!(lines[0]["code"], "SHELL_WINDOW_FAILED");
        assert_eq!(lines[0]["f"]["error"]["englishDetail"], "no window");
        assert_eq!(lines[1]["f"]["count"], 2);
        assert!(lines[1].get("code").is_none());
    }

    #[test]
    fn without_a_file_the_line_goes_to_stderr() {
        let line = write(None, "window.opened", None, json!({"window": "w1"})).unwrap();
        let line: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(line["evt"], "window.opened");
        assert_eq!(line["f"]["window"], "w1");
        assert!(line.get("logError").is_none());

        let folder = Folder::new("refused");
        let log = logger(&folder.0, None).unwrap();
        // A field name that is not ASCII is refused by the log; the line must not be lost with it.
        let line = write(Some(&log), "window.opened", None, json!({"\u{00e9}": 1})).unwrap();
        let line: Value = serde_json::from_str(&line).unwrap();
        assert!(line["logError"].is_string(), "{line}");
    }

    #[test]
    fn a_log_needs_an_absolute_folder_and_a_run() {
        let absolute = std::env::temp_dir();
        let absolute = absolute.to_str().unwrap();
        let opened = |folder: &str, run: &str| {
            file(|name| match name {
                "UTAI_LOG_DIR" => Some(folder.into()).filter(|f: &String| !f.is_empty()),
                "UTAI_RUN_ID" => Some(run.into()).filter(|r: &String| !r.is_empty()),
                _ => None,
            })
            .err()
        };
        assert_eq!(opened("", RUN).unwrap(), "UTAI_LOG_DIR is not set");
        assert_eq!(
            opened("logs", RUN).unwrap(),
            "UTAI_LOG_DIR is not an absolute path"
        );
        assert_eq!(opened(absolute, "").unwrap(), "UTAI_RUN_ID is not set");

        let folder = Folder::new("no-folder");
        std::fs::create_dir(&folder.0).unwrap();
        let taken = folder.0.join("logs");
        std::fs::write(&taken, "a file").unwrap();
        let refused = logger(&taken, None).err().unwrap();
        assert!(refused.contains("kind: AlreadyExists"), "{refused}");
        assert!(!refused.contains("message"), "{refused}");
    }

    #[test]
    fn a_second_start_has_a_file_of_its_own() {
        let folder = Folder::new("twice");
        let logs = [(); 2].map(|()| logger(&folder.0, Some("shell-a")).unwrap());
        for (log, index) in logs.iter().zip(0..) {
            let fields = json!({"start": index});
            assert_eq!(write(Some(log), "window.opened", None, fields), None);
        }
        for index in 0..2 {
            let path = folder.0.join(format!("shell-a.01234567.{index}.jsonl"));
            let line: Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            assert_eq!(line["f"]["start"], index);
        }
    }

    #[test]
    fn the_systems_text_is_left_out_at_any_depth() {
        let windows = windows::core::Error::new(
            windows::Win32::Foundation::E_ACCESSDENIED,
            "\u{62d2}\u{7edd} \"quoted\\\"",
        );
        assert!(format!("{windows:?}").contains('\u{62d2}'));
        let nested = Err::<(), _>(Some((windows, std::io::Error::from_raw_os_error(5))));
        assert_eq!(
            english(&nested),
            "Err(Some((Error { code: HRESULT(0x80070005) }, Os { code: 5, kind: PermissionDenied })))"
        );
    }

    #[test]
    fn every_event_of_the_shell_is_described() {
        let sources = [
            include_str!("clock.rs"),
            include_str!("core_relay.rs"),
            include_str!("crash.rs"),
            include_str!("engine.rs"),
            include_str!("guardian.rs"),
            include_str!("hop.rs"),
            include_str!("link.rs"),
            include_str!("log.rs"),
            include_str!("main.rs"),
            include_str!("pages.rs"),
            include_str!("pins.rs"),
            include_str!("place.rs"),
            include_str!("policies.rs"),
            include_str!("relay.rs"),
            include_str!("retry.rs"),
            include_str!("start.rs"),
            include_str!("views.rs"),
            include_str!("wire.rs"),
        ];
        let mut names = vec!["shell.failed", SHELL_REFUSED, SHELL_PIN_CHECK];
        names.extend([SHELL_RENDERER_GONE, SHELL_UI_AUDIO_EMITTED]);
        for source in sources {
            let code = source.split("#[cfg(test)]").next().unwrap();
            for call in ["event(", "event_at(", "log("] {
                let literal = |after: &'static str| after.trim_start().strip_prefix('"');
                let after = code.split(call).skip(1).filter_map(literal);
                names.extend(after.filter_map(|text| text.split('"').next()));
            }
        }
        assert!(names.len() > 35, "{names:?}");
        for name in names {
            assert_ne!(describe(name).1, NOT_DESCRIBED, "{name}");
        }
    }
}
