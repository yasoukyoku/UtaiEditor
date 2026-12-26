// SPDX-License-Identifier: GPL-3.0-or-later
//! The words of the report window and the language they are in (ADR-0013 item 14a).
use super::state::{Button, State, Stop, View};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};
use utai_protocol::types::ErrorObject;
use utai_storage::Read;
use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

/// One line for each text: its id and the text in each language, with variables as `{name}`. The script
/// tools/ci/gen_report_texts.py makes it.
const TEXTS: &str = include_str!("texts.tsv");
/// The settings of the user, which core owns (docs/dev/core.md).
const SETTINGS: &str = r"config\settings.json";
const SETTINGS_FORMAT: u32 = 1;
const LANGUAGE_KEY: &str = "ui.language";
/// How long the settings are waited for while another program holds them.
const SETTINGS_WAIT: Duration = Duration::from_millis(200);

/// The number is that of its column in [`TEXTS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    English = 1,
    Japanese = 2,
    Chinese = 3,
}

impl Language {
    /// What the settings below this app root say, else the language of Windows, else English.
    pub fn of_user(root: Option<&Path>) -> Self {
        let read = |root| match utai_storage::read(root, SETTINGS, Instant::now() + SETTINGS_WAIT) {
            Read::Found(found) => found.parse(chosen).ok().map(|(language, _)| language),
            _ => None,
        };
        root.and_then(read)
            .unwrap_or_else(|| Self::of_tag(&system_language()))
    }

    /// By the first part of a tag such as `zh-TW`.
    fn of_tag(tag: &str) -> Self {
        match tag.split('-').next().unwrap_or_default() {
            part if part.eq_ignore_ascii_case("ja") => Self::Japanese,
            part if part.eq_ignore_ascii_case("zh") => Self::Chinese,
            _ => Self::English,
        }
    }

    /// Its tag, which heads its column.
    pub fn tag(self) -> &'static str {
        self.text("id")
    }

    /// The text with this id, which must be one of the catalogue.
    pub fn text(self, id: &str) -> &'static str {
        self.find(id)
            .unwrap_or_else(|| panic!("the catalogue has no text {id}"))
    }

    fn find(self, id: &str) -> Option<&'static str> {
        TEXTS.lines().find_map(|line| {
            let mut columns = line.split('\t');
            (columns.next() == Some(id))
                .then(|| columns.nth(self as usize - 1))
                .flatten()
        })
    }

    /// The label of a button, with `&` before its access key.
    pub fn label(self, button: Button) -> &'static str {
        self.text(match button {
            Button::Stop => "report-stop",
            Button::TryAgain => "report-try-again",
            Button::Logs => "report-logs",
            Button::Exit => "report-exit",
        })
    }

    /// The label of the Stop button once the playback has stopped.
    pub fn stopped(self) -> &'static str {
        self.text("report-stopped")
    }

    /// What an error of this kind means and what helps against it. Nothing if the catalogue of the window has no such
    /// message, or if the error lacks a value that the message names.
    fn message(self, error: &ErrorObject) -> Option<[String; 2]> {
        let id = format!("error-{}", error.code.to_lowercase().replace('_', "-"));
        let fill = |id: &str| fill(self.find(id)?, &error.params);
        Some([fill(&id)?, fill(&format!("{id}.action"))?])
    }
}

/// The language in the settings, or an error if they name none.
fn chosen(bytes: &[u8]) -> Result<Language, ()> {
    // Some editors begin a file with a byte order mark, and core takes such a file too.
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let settings: Value = serde_json::from_slice(text).map_err(drop)?;
    if settings["format"] != json!(SETTINGS_FORMAT) {
        return Err(());
    }
    match settings["values"][LANGUAGE_KEY].as_str() {
        Some("en") => Ok(Language::English),
        Some("ja") => Ok(Language::Japanese),
        Some("zh") => Ok(Language::Chinese),
        // "system" among them.
        _ => Err(()),
    }
}

/// The first display language of the user, such as `ja-JP`, or nothing if Windows does not say.
fn system_language() -> String {
    let (mut count, mut length) = (0, 0);
    // SAFETY: Without a buffer the call only tells how long the list is.
    unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut length,
        )
    };
    let mut names = vec![0; length as usize];
    // SAFETY: The buffer has the length that it is said to have.
    let read = unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            names.as_mut_ptr(),
            &mut length,
        )
    };
    if read == 0 {
        return String::new();
    }
    // Each name ends with a NUL.
    String::from_utf16_lossy(names.split(|unit| *unit == 0).next().unwrap_or_default())
}

/// The text with its variables replaced, or nothing if one of them has no value that can be shown.
fn fill(text: &str, values: &BTreeMap<String, Value>) -> Option<String> {
    let mut parts = text.split('{');
    let mut filled = parts.next()?.to_owned();
    for part in parts {
        let (name, rest) = part.split_once('}')?;
        match values.get(name)? {
            Value::String(value) => filled.push_str(value),
            Value::Number(value) => filled.push_str(&value.to_string()),
            _ => return None,
        }
        filled.push_str(rest);
    }
    Some(filled)
}

/// The words of a view apart from those of its buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Words {
    pub head: &'static str,
    /// One line for each thing that is said.
    pub body: String,
    /// What an exit ends, if it ends something.
    pub note: Option<&'static str>,
}

pub fn words(view: &View, language: Language) -> Words {
    let id = format!("report-{}", view.state.id());
    let detail = match view.state {
        // Its last process has not gone yet, so UtaiEditor has not stopped trying.
        State::Closed | State::Off { .. } if !view.try_again => "report-not-gone".into(),
        // The windows of the starts before had opened, so the number of the failed ones does not say what happened.
        State::Off { starts: 1 } => "report-off.once".into(),
        State::NotStarted { incomplete: true } => "report-refused.detail".into(),
        _ => format!("{id}.detail"),
    };
    let numbers = match view.state {
        State::KeepsClosing { restarts, minutes } => {
            vec![("restarts", restarts), ("minutes", minutes)]
        }
        State::Off { starts } => vec![("starts", starts)],
        _ => vec![],
    };
    let values = numbers
        .into_iter()
        .map(|(name, number)| (name.into(), number.into()))
        .collect();
    let message = view
        .error
        .as_ref()
        .and_then(|error| language.message(error));
    let mut lines = Vec::new();
    // An error that says why needs no guess. In Off it is only that of the last start.
    if message.is_none() || matches!(view.state, State::Off { .. }) {
        lines.extend(language.find(&detail).and_then(|text| fill(text, &values)));
    }
    lines.extend(message.into_iter().flatten());
    let sound: &[&str] = match view.stop {
        Stop::Stopped if view.audio_runs => &["report-stopped.detail", "report-goes-on.exports"],
        Stop::Stopped => &["report-stopped.detail"],
        // Also of an audio process that was given up and may still sound.
        Stop::Failed => &["report-stop-failed"],
        _ if !view.audio_runs => &[],
        _ if view.goes_on => &["report-goes-on"],
        _ => &["report-goes-on.exports"],
    };
    lines.extend(sound.iter().map(|id| language.text(id).to_owned()));
    let note = match view.stop {
        Stop::Stopped => "report-exit-note.exports",
        _ => "report-exit-note",
    };
    Words {
        head: language.text(&id),
        body: lines.join("\n"),
        note: (view.audio_runs).then(|| language.text(note)),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::report::state::{
        Facts, Shell, state,
        tests::{fullest, refusal},
    };
    use std::fs;

    pub const LANGUAGES: [Language; 3] = [Language::English, Language::Japanese, Language::Chinese];

    fn error(code: &str, params: Value) -> ErrorObject {
        serde_json::from_value(json!({"code": code, "params": params, "englishDetail": "A test."}))
            .unwrap()
    }

    #[test]
    fn every_state_has_all_its_words_in_every_language() {
        for language in LANGUAGES {
            for facts in fullest() {
                for stop in [Stop::Offered, Stop::Asked, Stop::Stopped, Stop::Failed] {
                    let view = state(&Facts {
                        stop,
                        ..facts.clone()
                    })
                    .unwrap();
                    let words = words(&view, language);
                    let bare =
                        |text: &str| text.contains(['{', '}', '\t']) || text.contains("\n\n");
                    assert!(!words.head.is_empty() && !bare(words.head) && !bare(&words.body));
                    let is_ending = view.state == State::Ending;
                    assert_eq!(words.body.is_empty(), is_ending, "{language:?} {view:?}");
                    assert_eq!(words.note.is_some(), view.audio_runs);
                    for button in view.buttons() {
                        assert!(!language.label(button).is_empty());
                    }
                    assert!(!language.stopped().is_empty());
                }
            }
        }
    }

    #[test]
    fn each_button_of_a_state_has_an_access_key_of_its_own() {
        for language in LANGUAGES {
            for facts in fullest() {
                let mut keys: Vec<_> = state(&facts)
                    .unwrap()
                    .buttons()
                    .into_iter()
                    .map(|button| {
                        let label = language.label(button);
                        assert_eq!(label.matches('&').count(), 1, "{label}");
                        let key = label.split('&').nth(1).unwrap().chars().next().unwrap();
                        assert!(key.is_ascii_alphabetic(), "{label}");
                        key.to_ascii_lowercase()
                    })
                    .collect();
                let count = keys.len();
                keys.sort_unstable();
                keys.dedup();
                assert_eq!(keys.len(), count, "{language:?} {facts:?}");
            }
        }
    }

    #[test]
    fn numbers_and_values_stand_in_the_text() {
        let body = |facts: &Facts| words(&state(facts).unwrap(), Language::English).body;
        let all = fullest();
        assert_eq!(
            body(&all[3]),
            "It was opened again 3 times within 5 minutes and closed each time. UtaiEditor has stopped trying.\n\
             Playback and exports that are running go on."
        );
        assert!(body(&all[4]).starts_with("It tried 4 times and has stopped trying.\n"));
        assert!(body(&all[6]).contains(r"missing or incomplete: UtaiEditor\webview2"));
        // "It tried 1 times" would hide that the windows before had opened.
        assert!(body(&all[8]).starts_with("UtaiEditor has stopped trying.\n"));
        // As long as the last process has not gone, UtaiEditor waits for it, whatever came before.
        let waits = "The part of UtaiEditor that shows the window has not ended completely yet. Once it has, UtaiEditor \
             tries to open the window again. If this takes too long, exit UtaiEditor and start it again.\n";
        assert!(body(&all[12]).starts_with(waits));
        for starts in [1, 2] {
            let off = Shell::Off {
                starts,
                spent: false,
                can_start: false,
            };
            let facts = Facts {
                shell: off,
                error: None,
                ..all[4].clone()
            };
            assert!(body(&facts).starts_with(waits), "{starts}");
        }
        let denied = error(
            "STORAGE_CANNOT_WRITE",
            json!({"path": r"{x}\logs", "os_error": 5}),
        );
        let [message, action] = Language::English.message(&denied).unwrap();
        assert!(message.starts_with(r"UtaiEditor cannot write {x}\logs (system error 5)."));
        assert!(action.starts_with("Check that the folder exists"));
    }

    #[test]
    fn the_note_about_the_exit_names_playback_until_it_has_stopped() {
        for (stop, note) in [
            (
                Stop::Offered,
                "Exiting also stops playback and cancels exports that are running.",
            ),
            (
                Stop::Failed,
                "Exiting also stops playback and cancels exports that are running.",
            ),
            (Stop::Stopped, "Exiting cancels exports that are running."),
        ] {
            let facts = Facts {
                stop,
                ..fullest()[0].clone()
            };
            let words = words(&state(&facts).unwrap(), Language::English);
            assert_eq!(words.note, Some(note));
        }
    }

    #[test]
    fn an_error_without_a_value_or_a_text_is_left_out() {
        for error in [
            error("STORAGE_CANNOT_READ", json!({"path": "plan.json"})),
            error("STORAGE_CORRUPT", json!({"path": null})),
            error("PROC_CALL_FAILED", json!({"call": "x", "os_error": 5})),
        ] {
            assert_eq!(Language::English.message(&error), None, "{error:?}");
            let refused = |error| {
                let facts = Facts {
                    error,
                    ..fullest().remove(5)
                };
                words(&state(&facts).unwrap(), Language::English)
            };
            // The refusal then says what it says without an error.
            assert_eq!(refused(Some(error)), refused(None));
            assert!(
                refused(None)
                    .body
                    .starts_with("A part of UtaiEditor is missing")
            );
        }
        let told = words(&state(&fullest()[5]).unwrap(), Language::English);
        assert!(!told.body.contains("A part of UtaiEditor is missing"));
    }

    #[test]
    fn a_guardian_that_could_not_start_always_says_what_helps() {
        let body = |incomplete, error| {
            let shell = Shell::Never {
                log_folder: true,
                incomplete,
            };
            let facts = Facts {
                error,
                ..shell.into()
            };
            words(&state(&facts).unwrap(), Language::English).body
        };
        let no_pipe = error(
            "IPC_CONNECTION_FAILED",
            json!({"component": "guardian", "os_error": 5}),
        );
        for error in [None, Some(no_pipe)] {
            assert!(body(false, error).starts_with("Start UtaiEditor again."));
        }
        // The user has no backup of a file of the program, and no other program is in the way of one that is not there.
        for error in [
            error("STORAGE_CORRUPT", json!({"path": "plan.json"})),
            error(
                "STORAGE_CANNOT_READ",
                json!({"path": "plan.json", "os_error": 2}),
            ),
        ] {
            let told = body(true, Some(error.clone()));
            assert!(told.starts_with("A part of UtaiEditor is missing"));
            assert_eq!(told.lines().count(), 1, "{told}");
            let other = body(false, Some(error));
            assert!(other.contains("plan.json") && other.lines().count() == 2);
        }
    }

    #[test]
    fn a_stop_changes_what_is_said_about_the_playback() {
        let all = "Playback and exports that are running go on.";
        let exports = "Exports that are running go on.";
        let stopped = "Playback stopped.\nExports that are running go on.";
        let failed = "Playback did not stop. To silence it, exit UtaiEditor.";
        for (stop, with_core, audio_alone, without_audio) in [
            (Stop::Offered, all, exports, ""),
            (Stop::Asked, all, exports, ""),
            (Stop::Stopped, stopped, stopped, "Playback stopped."),
            (Stop::Failed, failed, failed, failed),
        ] {
            for (can_play, audio_runs, expected) in [
                (true, true, with_core),
                (false, true, audio_alone),
                (false, false, without_audio),
            ] {
                let facts = Facts {
                    stop,
                    can_play,
                    audio_runs,
                    ..fullest().remove(0)
                };
                let words = words(&state(&facts).unwrap(), Language::English);
                let told = words.body.strip_prefix("It is opening again.").unwrap();
                assert_eq!(told.trim_start(), expected, "{facts:?}");
                assert_eq!(words.note.is_some(), audio_runs, "{facts:?}");
            }
        }
    }

    #[test]
    fn every_error_of_the_window_can_be_filled() {
        // The values that the codes have in the error tables.
        let values = json!({"check": "a", "path": "b", "os_error": 5, "role": "c", "call": "d"});
        let mut messages = 0;
        for line in TEXTS.lines().filter(|line| line.starts_with("error-")) {
            let id = line.split('\t').next().unwrap();
            if id.ends_with(".action") {
                continue;
            }
            let code = id["error-".len()..].replace('-', "_").to_uppercase();
            messages += 1;
            for language in LANGUAGES {
                assert!(
                    language.message(&error(&code, values.clone())).is_some(),
                    "{code}"
                );
            }
        }
        assert_eq!(messages, 8);
        assert!(Language::Chinese.message(&refusal()).is_some());
    }

    #[test]
    fn a_language_of_windows_is_taken_by_its_first_part() {
        for (tag, language) in [
            ("ja-JP", Language::Japanese),
            ("JA", Language::Japanese),
            ("zh-TW", Language::Chinese),
            ("zh-Hans-CN", Language::Chinese),
            ("en-GB", Language::English),
            ("fr-FR", Language::English),
            ("jam-JM", Language::English),
            ("", Language::English),
        ] {
            assert_eq!(Language::of_tag(tag), language, "{tag}");
        }
        // Windows always has one.
        assert!(!system_language().is_empty());
    }

    #[test]
    fn the_settings_come_first_and_windows_is_asked_without_them() {
        let run = utai_ipc::RunId::generate().unwrap();
        let root = std::env::temp_dir().join(format!("utai-report-{}", run.as_str()));
        let of_windows = Language::of_tag(&system_language());
        // One that is not that of this machine, so that the settings can be told from Windows.
        let (tag, other) = [("ja", Language::Japanese), ("zh", Language::Chinese)]
            .into_iter()
            .find(|(_, language)| *language != of_windows)
            .unwrap();
        assert_eq!(Language::of_user(None), of_windows);
        assert_eq!(Language::of_user(Some(&root)), of_windows);
        fs::create_dir_all(root.join("config")).unwrap();
        assert_eq!(Language::of_user(Some(&root)), of_windows);
        let with = |text: String| {
            fs::write(root.join(SETTINGS), text).unwrap();
            Language::of_user(Some(&root))
        };
        let settings = |format: u32, language: &str| {
            format!(r#"{{"format":{format},"values":{{"ui.language":{language}}}}}"#)
        };
        assert_eq!(with(settings(1, &format!("\"{tag}\""))), other);
        let marked = settings(1, &format!("\"{tag}\""));
        assert_eq!(with(format!("\u{feff}{marked}")), other);
        for text in [
            settings(1, "\"system\""),
            settings(1, "\"fr\""),
            settings(1, "7"),
            // A later format may mean something else.
            settings(2, &format!("\"{tag}\"")),
            r#"{"format":1,"values":{}}"#.into(),
            r#"{"format":1"#.into(),
            String::new(),
        ] {
            assert_eq!(with(text.clone()), of_windows, "{text}");
        }
        fs::remove_dir_all(root).unwrap();
    }
}
