// SPDX-License-Identifier: GPL-3.0-or-later
//! The lyric page (`ui/test-pages/lyric`) in the main window of a shell, as something to type into.
use crate::{
    guard::Permit,
    typing::{ANSWER, Target},
    window::{Counts, Front, Stop, pump},
};
use serde_json::Value;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use utai_drill_kit::{
    app_case::{self, Case, Running},
    application::{Outcome, Page as _},
    shell_layout::Layout,
};

/// The reading of the page that holds all others.
const VIEW: &str = "view";
/// What the fixture page `pages/gates` holds and no other page does.
const FIXTURE: &str = "utai-test-fixture";

/// Runs the case with the application on the desktop that the user sees.
pub fn run_shown<C: Case>(
    _permit: &Permit,
    case: &mut C,
    root: &Path,
    layout: &Layout,
) -> utai_harness::Result<Outcome> {
    app_case::run(case, root, layout, None)
}

/// Whether the page of the app root is the fixture, or `None` without a page.
pub fn is_fixture(root: &Path) -> Option<bool> {
    let page = root
        .join("app")
        .join(env!("CARGO_PKG_VERSION"))
        .join("ui/index.html");
    let page = fs::read_to_string(page).ok()?;
    Some(page.contains(FIXTURE))
}

/// All readings of the page, from one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub attempt: u32,
    /// Those of the attempt, but `keys` is since the start of the page.
    pub counts: Counts,
    pub commits: u32,
    pub text: String,
    /// The last key down as the page got it.
    pub last_key: Value,
    /// Why the last request to core that failed did, or `none`.
    pub failure: String,
}
impl View {
    fn parse(text: &str) -> Option<Self> {
        let view: Value = serde_json::from_str(text).ok()?;
        let number = |value: &Value| value.as_u64().and_then(|it| u32::try_from(it).ok());
        let last_key = view["lastKey"].clone();
        let keys = if last_key.is_null() {
            0
        } else {
            number(&last_key["count"])?
        };
        Some(Self {
            attempt: number(&view["attempt"])?,
            counts: Counts {
                started: number(&view["compositionsStarted"])?,
                ended: number(&view["compositionsEnded"])?,
                keys,
                processed: number(&view["processKeys"])?,
            },
            commits: number(&view["commits"])?,
            text: view["text"].as_str()?.into(),
            last_key,
            failure: view["failure"].as_str()?.into(),
        })
    }
}

/// A target that counts attempts and commits too.
pub trait Page: Target {
    fn view(&mut self) -> Result<View, Stop>;
}

/// The page of a running shell, read through UI Automation.
pub struct ShellPage<'a, 'b> {
    running: &'a mut Running<'b>,
    front: Front,
}
impl<'a, 'b> ShellPage<'a, 'b> {
    /// Waits for the page, which the shell loads after it has made its window.
    pub fn open(running: &'a mut Running<'b>, permit: &Permit) -> Result<Self, Stop> {
        let failed = |error: utai_harness::Error| Stop::Page(error.to_string());
        running
            .page
            .read(running.main, VIEW, running.wait)
            .map_err(failed)?;
        let handle = running
            .main
            .parse()
            .map_err(|_| Stop::Page("the page driver gave no number for the main window".into()))?;
        Ok(Self {
            running,
            front: Front::new(permit, handle),
        })
    }
    pub fn front(&self) -> Front {
        self.front
    }
}
impl Target for ShellPage<'_, '_> {
    const ARRIVAL: Duration = ANSWER;
    fn ready(&self) -> Result<(), Stop> {
        self.front.check()
    }
    fn counts(&mut self) -> Result<Counts, Stop> {
        Ok(self.view()?.counts)
    }
    fn rest(&mut self) {
        // This thread has joined an apartment, so its messages must be handled.
        pump(Duration::from_millis(20), || false);
    }
}
impl Page for ShellPage<'_, '_> {
    /// A reading can fail while the page changes it, so one is tried again for a while.
    fn view(&mut self) -> Result<View, Stop> {
        let until = Instant::now() + ANSWER;
        loop {
            let last = Instant::now() >= until;
            let answer = self
                .running
                .page
                .request_read(self.running.main, VIEW, ANSWER, self.running.wait)
                .map_err(|error| Stop::Page(error.to_string()))?;
            if let Some(view) = answer["data"]["text"].as_str().and_then(View::parse) {
                return Ok(view);
            }
            if last {
                // The code of the driver, or null for an answer that is no view.
                return Err(Stop::Page(answer["code"].to_string()));
            }
            self.rest();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What `ui/test-pages/lyric/lyricEntry.ts` shows (`LyricView`).
    fn shown() -> Value {
        json!({
            "attempt": 3, "compositionsStarted": 2, "compositionsEnded": 1, "commits": 4, "processKeys": 5,
            "text": "\u{304B}", "failure": "none",
            "lastKey": {
                "count": 17, "code": "Enter", "key": "Process", "keyCode": 229, "isComposing": true, "altKey": false,
            },
        })
    }

    #[test]
    fn only_the_fixture_page_has_its_marker() {
        assert!(include_str!("../../pages/gates/index.html").contains(FIXTURE));
        let lyric = include_str!("../../../../ui/test-pages/lyric/index.html");
        assert!(!lyric.contains(FIXTURE));
    }

    #[test]
    fn a_view_is_read_whole_or_not_at_all() {
        let view = View::parse(&shown().to_string()).unwrap();
        let expected = View {
            attempt: 3,
            counts: Counts {
                started: 2,
                ended: 1,
                keys: 17,
                processed: 5,
            },
            commits: 4,
            text: "\u{304B}".into(),
            last_key: shown()["lastKey"].clone(),
            failure: "none".into(),
        };
        assert_eq!(view, expected);

        let mut before_any_key = shown();
        before_any_key["lastKey"] = Value::Null;
        let view = View::parse(&before_any_key.to_string()).unwrap();
        assert_eq!(view.counts.keys, 0);

        let names: Vec<String> = shown().as_object().unwrap().keys().cloned().collect();
        for name in names {
            let mut part = shown();
            part[&name] = json!({});
            assert_eq!(View::parse(&part.to_string()), None, "{name}");
        }
        assert_eq!(View::parse("{\"attempt\":3"), None);
    }
}
