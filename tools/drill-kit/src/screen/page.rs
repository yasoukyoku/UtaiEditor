// SPDX-License-Identifier: GPL-3.0-or-later
//! The lyric page (`ui/test-pages/lyric`) in the main window of a shell, as something to type into, and what every command
//! with a shell has in common.
use crate::{
    End, Verdict, compose,
    facts::{self, Fact},
    guard::{self, Permit},
    keys::Injected,
    methods::Language,
    typing::{ANSWER, Target},
    window::{Counts, Front, Stop, pump},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use utai_drill_kit::{
    app_case::{self, Case, Running},
    application::{Outcome, Page as _},
    leave::Leave,
    shell_layout::{self, Layout, ShellKind},
};
use utai_harness::logs::Line;

/// The reading of the page that holds all others.
const VIEW: &str = "view";
/// What the fixture page `pages/gates` holds and no other page does.
const FIXTURE: &str = "utai-test-fixture";

/// The page that an app root holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Build {
    Lyric,
    Gates,
}
impl Build {
    fn source(self) -> &'static str {
        match self {
            Self::Lyric => "ui/test-pages/lyric",
            Self::Gates => "tools/drill-kit/pages/gates",
        }
    }
}

/// Everything that is asked before the application starts.
pub fn prepare(
    machine: &str,
    root: &Path,
    shell: ShellKind,
    page: Build,
    languages: &[Language],
    print: &mut dyn FnMut(Value),
) -> Result<(Permit, Layout), End> {
    let refused = |reason: String| (Verdict::CouldNotBegin, reason);
    let permit = guard::permit(machine).map_err(|refusal| refused(refusal.reason()))?;
    let layout = layout(root, shell, page).map_err(refused)?;
    let facts = facts::judge(&facts::see(None), languages);
    for fact in &facts {
        print(fact.line());
    }
    match compose::refusal(&facts) {
        Some(end) => Err(end),
        None => Ok((permit, layout)),
    }
}

/// What the app root holds, if it is this shell with this page.
pub fn layout(root: &Path, shell: ShellKind, page: Build) -> Result<Layout, String> {
    let version = env!("CARGO_PKG_VERSION");
    let layout = shell_layout::read(root, version, shell)?;
    let index = root.join("app").join(version).join("ui/index.html");
    right_page(fs::read_to_string(index).ok().as_deref(), page)?;
    Ok(layout)
}

/// With the page of another command a control would pass for the product, or the other way round.
fn right_page(index: Option<&str>, wanted: Build) -> Result<(), String> {
    let index = index.ok_or("app root: the page is missing")?;
    if index.contains(FIXTURE) == (wanted == Build::Gates) {
        return Ok(());
    }
    let source = wanted.source();
    Err(format!("app root: this run needs the build of {source}"))
}

/// The right to show the application: this is the named test machine, or its user knows of the run.
pub trait MayShow {}
impl MayShow for Permit {}
impl MayShow for Leave {}

/// Runs the case with the application on the desktop that the user sees.
pub fn run_shown<C: Case>(
    _right: &dyn MayShow,
    case: &mut C,
    root: &Path,
    layout: &Layout,
) -> utai_harness::Result<Outcome> {
    app_case::run(case, root, layout, None)
}

/// Names the folder of the run, where the result lies beside what the page driver read, and gives the verdict.
pub fn end(ended: utai_harness::Result<Outcome>, print: &mut dyn FnMut(Value)) -> End {
    match ended {
        Ok(outcome) => {
            let folder = outcome.media.file_name().unwrap_or_default();
            print(json!({"result": folder.to_string_lossy()}));
            verdict(&outcome.result)
        }
        Err(error) => (Verdict::CouldNotBegin, error.to_string()),
    }
}

/// The verdict of the whole result, with the first thing that decided it.
fn verdict(result: &Value) -> End {
    let checks = result["checks"].as_array();
    let detail = |wanted: &str| {
        checks
            .into_iter()
            .flatten()
            .find(|check| check["result"] == wanted)
            .and_then(|check| check["detail"].as_str())
    };
    let (verdict, reason) = match result["exitCode"].as_u64() {
        Some(0) => (Verdict::Pass, detail("pass")),
        Some(4) => (Verdict::CouldNotJudge, detail("could not judge")),
        // A finding can also come from the end of the application or from its logs.
        _ => (Verdict::Finding, result["findings"][0]["detail"].as_str()),
    };
    (verdict, reason.unwrap_or("no reason is known").into())
}

/// Without this access the helper processes of WebView2 do not start on Windows 10, and a page that does not answer would
/// look like one that gets no keys.
fn runtime_access(guardian: &[Line]) -> Fact {
    let failed = guardian
        .iter()
        .find(|line| line.value["evt"] == "shell.runtimeAccess")
        .and_then(|line| line.value["f"]["failed"].as_u64());
    Fact::new(
        "runtimeAccess",
        failed.map(|failed| failed == 0),
        json!({"failed": failed}),
    )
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
    /// Brings the window with the page to the front, unless a fact says that its keys would not arrive. An error is the
    /// reason why the run cannot go on.
    pub fn in_front(
        running: &'a mut Running<'b>,
        shell: ShellKind,
        permit: &Permit,
        input: &Injected,
        languages: &[Language],
        print: &mut dyn FnMut(Value),
    ) -> Result<Self, String> {
        // Windows drops a key for a process of a higher level without an error.
        let mut facts = facts::judge(&facts::see(Some(running.shell.pid)), languages);
        if shell == ShellKind::Tauri {
            let lines = running
                .app
                .logs("guardian", running.wait)
                .map_err(|error| error.to_string())?;
            facts.push(runtime_access(&lines));
        }
        for fact in &facts {
            print(fact.line());
        }
        if let Some((_, reason)) = compose::refusal(&facts) {
            return Err(reason);
        }
        let stopped = |stop: Stop| compose::stopped(&stop).1;
        let page = Self::open(running, permit).map_err(stopped)?;
        let front = page.front;
        front.come(input, || front.check()).map_err(stopped)?;
        Ok(page)
    }
    /// Waits for the page, which the shell loads after it has made its window.
    fn open(running: &'a mut Running<'b>, permit: &Permit) -> Result<Self, Stop> {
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
    /// Asks the page to take the focus out of its field. It can take a moment.
    pub fn leave_field(&mut self) -> Result<(), Stop> {
        self.running
            .page
            .press_button(self.running.main, "leave-field", self.running.wait)
            .map_err(|error| Stop::Page(error.to_string()))?;
        Ok(())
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

    /// What `ui/test-pages/lyric/lyricEntry.ts` shows (`LyricView`).
    fn shown() -> Value {
        json!({
            "attempt": 3, "compositionsStarted": 2, "compositionsEnded": 1, "commits": 4, "processKeys": 5,
            "text": "\u{304B}", "failure": "none",
            "lastKey": {
                "count": 17, "code": "Enter", "key": "Process", "keyCode": 229, "isComposing": true, "altKey": false,
                "inField": true,
            },
        })
    }

    #[test]
    fn each_command_takes_only_its_own_page() {
        let gates = include_str!("../../pages/gates/index.html");
        let lyric = include_str!("../../../../ui/test-pages/lyric/index.html");
        for (index, build, right) in [
            (Some(gates), Build::Gates, true),
            (Some(lyric), Build::Gates, false),
            (Some(lyric), Build::Lyric, true),
            (Some(gates), Build::Lyric, false),
            (None, Build::Gates, false),
            (None, Build::Lyric, false),
        ] {
            assert_eq!(right_page(index, build).is_ok(), right, "{build:?}");
        }
    }

    #[test]
    fn the_runtime_is_ready_only_if_the_guardian_says_so() {
        let line = |value| Line {
            file: "guardian".into(),
            number: 1,
            value,
        };
        let access = |failed: u32| json!({"evt": "shell.runtimeAccess", "f": {"failed": failed}});
        for (lines, expected) in [
            (vec![json!({"evt": "started"}), access(0)], Some(true)),
            (vec![access(2)], Some(false)),
            (vec![json!({"evt": "started"})], None),
        ] {
            let lines: Vec<Line> = lines.into_iter().map(line).collect();
            assert_eq!(runtime_access(&lines).good, expected);
        }
    }

    #[test]
    fn the_verdict_names_what_decided_it() {
        let result = |code: u8| {
            json!({
                "exitCode": code,
                "checks": [
                    {"result": "pass", "detail": "round"},
                    {"result": "could not judge", "detail": "stopped"},
                ],
                "findings": [{"detail": "commit"}],
            })
        };
        for (code, expected) in [
            (0, (Verdict::Pass, "round")),
            (1, (Verdict::Finding, "commit")),
            (4, (Verdict::CouldNotJudge, "stopped")),
        ] {
            assert_eq!(verdict(&result(code)), (expected.0, expected.1.into()));
        }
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
