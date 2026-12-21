// SPDX-License-Identifier: GPL-3.0-or-later
//! What the dump server says in the guardian's log, and what the crates say on which it stands.
use super::{limits::Repeats, requests::Failure};
use crate::runtime::Shared;
use log::{LevelFilter, Log, Metadata, Record};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::Instant,
};
use utai_log::Level;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The way into the log for the threads of the server. It can be closed: if the guardian has to end without waiting for
/// one of them, its own last line stays the last one.
pub struct Voice {
    shared: Arc<Shared>,
    open: Mutex<bool>,
}

impl Voice {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            open: Mutex::new(true),
        }
    }

    pub fn log(&self, level: Level, evt: &str, msg: &str, fields: Value, code: Option<&str>) {
        let open = lock(&self.open);
        if *open {
            self.shared.log(level, evt, msg, fields, code);
        }
    }

    pub fn close(&self) {
        *lock(&self.open) = false;
    }
}

/// minidumper, minidump-writer and polling report through the crate `log`, which takes one logger for the process.
static LIBRARIES: Libraries = Libraries(Mutex::new(None));

struct Libraries(Mutex<Option<Hearer>>);

struct Hearer {
    voice: Weak<Voice>,
    /// Each statement in the source of a crate has its own line, so a flood of one does not hide another.
    said: HashMap<(String, u32), Repeats>,
}

/// Logs the warnings and errors of the crates from now on. The rest is what the server logs itself.
pub fn hear_libraries(voice: &Arc<Voice>) {
    *lock(&LIBRARIES.0) = Some(Hearer {
        voice: Arc::downgrade(voice),
        said: HashMap::new(),
    });
    // Fails when the logger is there already, which is this one.
    let _ = log::set_logger(&LIBRARIES);
    log::set_max_level(LevelFilter::Warn);
}

impl Log for Libraries {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &Record<'_>) {
        let mut hearer = lock(&self.0);
        let Some(hearer) = hearer.as_mut().filter(|_| self.enabled(record.metadata())) else {
            return;
        };
        let Some(voice) = hearer.voice.upgrade() else {
            return;
        };
        let place = (record.target().to_owned(), record.line().unwrap_or(0));
        let Some(repeats) = hearer.said.entry(place).or_default().next(Instant::now()) else {
            return;
        };
        voice.log(
            Level::Warn,
            "crash.library",
            "A library of the dump server reported a problem.",
            json!({
                "library": record.target(),
                "text": Failure::new("", record.args()).detail,
                "repeats": repeats,
            }),
            None,
        );
    }

    fn flush(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::tests::Folder;

    #[test]
    fn a_closed_voice_says_nothing_more() {
        let folder = Folder::new();
        let voice = Voice::new(folder.shared());
        let say = |evt| voice.log(Level::Info, evt, "The test spoke.", json!({}), None);
        say("test.first");
        voice.close();
        say("test.second");
        let events: Vec<_> = folder
            .lines()
            .into_iter()
            .map(|l| l["evt"].clone())
            .collect();
        assert_eq!(events, ["test.first"]);
    }

    #[test]
    fn the_libraries_are_heard_with_a_limit_and_without_the_words_of_windows() {
        let folder = Folder::new();
        let voice = Arc::new(Voice::new(folder.shared()));
        // Not the logger of the process, which another test may use.
        let libraries = Libraries(Mutex::new(Some(Hearer {
            voice: Arc::downgrade(&voice),
            said: HashMap::new(),
        })));
        let say = |level, line, text: std::fmt::Arguments<'_>| {
            libraries.log(
                &Record::builder()
                    .level(level)
                    .target("minidumper::ipc::server")
                    .line(Some(line))
                    .args(text)
                    .build(),
            );
        };
        let gone = std::io::Error::from_raw_os_error(10054);
        for _ in 0..3 {
            say(
                log::Level::Error,
                353,
                format_args!("failed to send ack: {gone}"),
            );
        }
        say(log::Level::Warn, 270, format_args!("another statement"));
        say(log::Level::Info, 342, format_args!("captured minidump"));
        let lines = folder.lines();
        let seen: Vec<_> = lines
            .iter()
            .map(|line| (&line["evt"], &line["f"]["text"], &line["f"]["repeats"]))
            .collect();
        let evt = json!("crash.library");
        assert_eq!(
            seen,
            [
                (
                    &evt,
                    &json!("failed to send ack: os error 10054"),
                    &json!(1)
                ),
                (&evt, &json!("another statement"), &json!(1)),
            ]
        );
        drop(voice);
        say(log::Level::Error, 1, format_args!("nobody listens"));
        assert_eq!(folder.lines().len(), 2);
    }
}
