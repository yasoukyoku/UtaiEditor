// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether the Enter that ends a composition leaves the lyric field of a shell alone, and the next one commits the lyric
//! exactly once (ADR-0015 item 11 gate 1).
use crate::{
    End, Verdict, compose, facts,
    guard::{self, Permit},
    keys::{Injected, Sink},
    methods::{Language, Methods},
    page::{self, Page, ShellPage, View},
    typing::{Fate, Plan, TRIES, Typist, sample},
    window::Stop,
};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};
use utai_drill_kit::{
    Check, Status,
    app_case::{Case, Running},
    shell_layout::{self, ShellKind},
};
use utai_harness::logs::Line;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};

/// More void attempts than this say that the typing itself does not work.
const VOID: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Full,
    /// The first attempts of the full round.
    Trial,
    /// The fixture page, whose handler commits on the Enter that ends the composition too, so that a judge which never
    /// sees that is noticed.
    Control,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Order {
    machine: String,
    root: PathBuf,
    shell: ShellKind,
    language: Language,
    kind: Kind,
}
impl Order {
    pub fn parse(arguments: &[&str]) -> Option<Self> {
        let (mut machine, mut root, mut shell, mut language) = (None, None, None, None);
        let mut kind = None;
        let mut rest = arguments.iter();
        while let Some(name) = rest.next() {
            // Gives whether there was a value before.
            let twice = match *name {
                "--machine" => machine.replace(rest.next()?.to_string()).is_some(),
                "--app-root" => root.replace(PathBuf::from(rest.next()?)).is_some(),
                "--shell" => shell.replace(ShellKind::parse(rest.next()?)?).is_some(),
                "--language" => language.replace(Language::parse(rest.next()?)?).is_some(),
                "--trial" => kind.replace(Kind::Trial).is_some(),
                "--control" => kind.replace(Kind::Control).is_some(),
                _ => return None,
            };
            if twice {
                return None;
            }
        }
        Some(Self {
            machine: machine?,
            root: root?,
            shell: shell?,
            language: language?,
            kind: kind.unwrap_or(Kind::Full),
        })
    }
    fn attempts(&self) -> usize {
        match (self.kind, self.language) {
            (Kind::Trial, _) => 3,
            (Kind::Control, _) => 10,
            (Kind::Full, Language::Ja) => 50,
            // 50 that end with Enter and 10 that end with Space.
            (Kind::Full, Language::Zh) => 60,
        }
    }
    /// What the attempt after `good` good ones types. A void one is repeated.
    fn plan(&self, good: usize) -> Plan {
        let space = match self.language {
            Language::Ja => good % 2 == 1,
            // In Chinese Space ends the composition, but only an Enter can turn the control red.
            Language::Zh => self.kind != Kind::Control && good % 6 == 2,
        };
        Plan::new(self.language, space)
    }
}

/// What one attempt showed, as far as it came.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Attempt {
    /// The number that the page gave it.
    number: u32,
    /// Whether its keys gave their word. Otherwise the attempt is void: it says nothing about an Enter.
    good: bool,
    /// The commits of the page when the composition was over, and with the Enter after it.
    early: u32,
    all: u32,
    /// How often that Enter was pressed until it arrived. `None` if it was not pressed, or if the attempt stopped there.
    enter: Option<u32>,
}

pub fn run(order: Order, print: &mut dyn FnMut(Value)) -> End {
    let refused = |reason: String| (Verdict::CouldNotBegin, reason);
    let permit = match guard::permit(&order.machine) {
        Ok(permit) => permit,
        Err(refusal) => return refused(refusal.reason()),
    };
    let layout = match shell_layout::read(&order.root, env!("CARGO_PKG_VERSION"), order.shell) {
        Ok(layout) => layout,
        Err(error) => return refused(error),
    };
    if let Err(error) = right_page(page::is_fixture(&order.root), order.kind) {
        return refused(error.into());
    }
    let facts = facts::judge(&facts::see(None), &[order.language]);
    for fact in &facts {
        print(fact.line());
    }
    if let Some(end) = compose::refusal(&facts) {
        return end;
    }
    let methods = match Methods::new() {
        Ok(methods) => methods,
        Err(failure) => return refused(failure.to_string()),
    };
    let root = order.root.clone();
    let mut ime = Ime {
        order,
        permit: &permit,
        methods,
        print,
        attempts: Vec::new(),
        stop: None,
    };
    match page::run_shown(&permit, &mut ime, &root, &layout) {
        Ok(outcome) => {
            // Beside it in the folder of the run lies what the page driver read.
            let folder = outcome.media.file_name().unwrap_or_default();
            print(json!({"result": folder.to_string_lossy()}));
            end(&outcome.result)
        }
        Err(error) => refused(error.to_string()),
    }
}

/// Each round needs its own page, and with the wrong one the control would pass for the product or the other way round.
fn right_page(fixture: Option<bool>, kind: Kind) -> Result<(), &'static str> {
    match (fixture, kind) {
        (None, _) => Err("app root: the page is missing"),
        (Some(false), Kind::Control) => {
            Err("app root: --control needs the build of tools/drill-kit/pages/gates")
        }
        (Some(true), Kind::Full | Kind::Trial) => {
            Err("app root: only --control takes the build of tools/drill-kit/pages/gates")
        }
        _ => Ok(()),
    }
}

/// The verdict of the whole result, with the first thing that decided it.
fn end(result: &Value) -> End {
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

struct Ime<'a> {
    order: Order,
    permit: &'a Permit,
    methods: Methods,
    print: &'a mut dyn FnMut(Value),
    attempts: Vec<Attempt>,
    /// Why the round ended before its last attempt.
    stop: Option<String>,
}
impl Ime<'_> {
    /// Gives the reason if the round could not be typed.
    fn type_round(&mut self, running: &mut Running) -> Result<(), String> {
        let language = self.order.language;
        // Windows drops a key for a process of a higher level without an error.
        let mut facts = facts::judge(&facts::see(Some(running.shell.pid)), &[language]);
        if self.order.shell == ShellKind::Tauri {
            let lines = running
                .app
                .logs("guardian", running.wait)
                .map_err(|error| error.to_string())?;
            facts.push(runtime_access(&lines));
        }
        for fact in &facts {
            (self.print)(fact.line());
        }
        if let Some((_, reason)) = compose::refusal(&facts) {
            return Err(reason);
        }
        let stopped = |stop: Stop| compose::stopped(&stop).1;
        let page = ShellPage::open(running, self.permit).map_err(stopped)?;
        let input = Injected::new(self.permit);
        let front = page.front();
        front.come(&input, || front.check()).map_err(stopped)?;
        let fact = compose::prepare(self.permit, &self.methods, front, language);
        (self.print)(fact.line());
        if fact.good != Some(true) {
            return Err("the input method did not become active".into());
        }
        let mut typist = Typist::new(input, page);
        round(&self.order, &mut typist, self.print, &mut self.attempts).map_err(stopped)
    }
}
impl Case for Ime<'_> {
    const NAME: &'static str = "ime";
    /// The full round takes about two and a half minutes if each attempt is good.
    fn limit(&self) -> Duration {
        Duration::from_secs(600)
    }
    fn steps(&mut self, running: &mut Running) -> utai_harness::Result<()> {
        self.stop = self.type_round(running).err();
        Ok(())
    }
    fn judge(&self, lines: &[Line]) -> Vec<Check> {
        judge(
            &self.order,
            &self.attempts,
            self.stop.as_deref(),
            &commits(lines),
        )
    }
    fn record(&self, result: &mut Value) {
        let kind = format!("{:?}", self.order.kind).to_lowercase();
        result["round"] = json!({"kind": kind, "language": self.order.language.name()});
    }
}

/// Without this access the helper processes of WebView2 do not start on Windows 10, and a page that does not answer would
/// look like one that gets no keys.
fn runtime_access(guardian: &[Line]) -> facts::Fact {
    let failed = guardian
        .iter()
        .find(|line| line.value["evt"] == "shell.runtimeAccess")
        .and_then(|line| line.value["f"]["failed"].as_u64());
    facts::Fact::new(
        "runtimeAccess",
        failed.map(|failed| failed == 0),
        json!({"failed": failed}),
    )
}

/// The numbers of the commits that core logged. The page's own count alone proves nothing.
fn commits(lines: &[Line]) -> Vec<u32> {
    lines
        .iter()
        .map(|line| &line.value)
        .filter(|line| line["role"] == "core" && line["evt"] == "core.docCommitted")
        .filter(|line| line["f"]["op"] == "track.set")
        .map(|line| {
            let number = line["f"]["clientSeq"].as_u64();
            number.and_then(|it| u32::try_from(it).ok()).unwrap_or(0)
        })
        .collect()
}

/// Types until enough attempts are good or too many are void.
fn round<S: Sink, P: Page>(
    order: &Order,
    typist: &mut Typist<S, P>,
    print: &mut dyn FnMut(Value),
    attempts: &mut Vec<Attempt>,
) -> Result<(), Stop> {
    loop {
        let good = attempts.iter().filter(|attempt| attempt.good).count();
        if good >= order.attempts() || attempts.len() - good > VOID {
            return Ok(());
        }
        let plan = order.plan(good);
        let mut attempt = Attempt::default();
        let mut line = json!({"language": order.language.name()});
        let ended = type_one(order, typist, &plan, &mut attempt, &mut line);
        line["attempt"] = attempt.number.into();
        line["void"] = (!attempt.good).into();
        line["commits"] = json!({"early": attempt.early, "all": attempt.all});
        print(line);
        // A commit on the Enter that ended the composition counts also if the attempt stopped after it.
        if ended.is_ok() || attempt.early > 0 {
            attempts.push(attempt);
        }
        ended?;
    }
}

fn type_one<S: Sink, P: Page>(
    order: &Order,
    typist: &mut Typist<S, P>,
    plan: &Plan,
    attempt: &mut Attempt,
    line: &mut Value,
) -> Result<(), Stop> {
    let (escape, fresh) = next_attempt(typist)?;
    attempt.number = fresh.attempt;
    line["presses"] = json!({"escape": escape});
    // The keys of the word, without that Escape and without the Enter below.
    let sent = typist.sent();
    let word = typist.word(plan)?;
    let over = typist.target.view()?;
    let sample = sample(order.language, &over.text);
    attempt.good = word.good(plan, sample);
    attempt.early = over.commits;
    attempt.all = over.commits;
    line["presses"]["first"] = word.first.into();
    line["amiss"] = word.amiss_line().into();
    line["endedEarly"] = word.ended_early.into();
    line["text"] = json!({"length": over.text.encode_utf16().count(), "sample": sample});
    line["compositions"] = json!({"started": over.counts.started, "ended": over.counts.ended});
    line["keys"] = json!({
        "sent": typist.sent() - sent,
        // A page that was loaded again counts from 0.
        "arrived": over.counts.keys.saturating_sub(fresh.counts.keys),
        "processed": over.counts.processed,
    });
    line["ending"] = over.last_key;
    line["failure"] = over.failure.into();
    if attempt.good && order.kind != Kind::Control {
        // An Enter that never arrived is not the page's fault, so it is pressed again. The output tells of it.
        let presses = typist.until_arrived(VK_RETURN)?;
        // Time for a second commit, which must not come.
        typist.settle()?;
        let after = typist.target.view()?;
        attempt.enter = Some(presses);
        attempt.all = after.commits;
        line["presses"]["enter"] = presses.into();
        line["enter"] = after.last_key;
        line["failure"] = after.failure.into();
    }
    Ok(())
}

/// Escape empties the field and starts the next attempt, unless the input method takes it to end what is left of the last
/// one. The number that rises shows that the field has the focus and gets keys. Gives how often it was pressed.
fn next_attempt<S: Sink, P: Page>(typist: &mut Typist<S, P>) -> Result<(u32, View), Stop> {
    let before = typist.target.view()?.attempt;
    let mut arrived = false;
    for press in 1..=TRIES {
        arrived |= typist.press(VK_ESCAPE)? != Fate::Lost;
        let view = typist.target.view()?;
        if view.attempt > before && view.text.is_empty() && !view.counts.composing() {
            return Ok((press, view));
        }
    }
    Err(if arrived { Stop::NoFocus } else { Stop::Deaf })
}

/// `core` holds the numbers that core logged: attempt x 100 + the number of the commit in it.
fn judge(order: &Order, attempts: &[Attempt], stop: Option<&str>, core: &[u32]) -> Vec<Check> {
    let good: Vec<_> = attempts.iter().filter(|attempt| attempt.good).collect();
    let void = attempts.len() - good.len();
    let again = good.iter().filter(|it| it.enter > Some(1)).count();
    let wanted = order.attempts();
    let mut checks = vec![Check::new(
        "IME_ROUND",
        if stop.is_none() && good.len() == wanted && void <= VOID {
            Status::Pass
        } else {
            Status::CouldNotJudge
        },
        format!(
            "{} of {wanted} attempts gave their word, {void} were void, {again} lost their Enter at first{}",
            good.len(),
            stop.map_or_else(String::new, |stop| format!("; {stop}"))
        ),
    )];
    let mut check = |code, bad: Status, what: &str, numbers: Vec<u32>| {
        checks.push(if numbers.is_empty() {
            Check::new(code, Status::Pass, format!("no {what}"))
        } else {
            Check::new(code, bad, format!("{what}: {numbers:?}"))
        });
    };
    let first = |attempt: &Attempt| attempt.number * 100 + 1;
    let of = |attempts: Vec<&Attempt>| attempts.iter().map(|attempt| attempt.number).collect();
    if order.kind == Kind::Control {
        // Where the wrong handler does not show, a round without a finding proves nothing.
        let quiet = |attempt: &&Attempt| attempt.early == 0 || !core.contains(&first(attempt));
        check(
            "IME_CONTROL",
            Status::CouldNotJudge,
            "attempt of the control in which the Enter that ends the composition did not commit",
            of(good.iter().copied().filter(quiet).collect()),
        );
        return checks;
    }
    check(
        "IME_COMPOSING",
        Status::Finding,
        "attempt with a commit before its composition was over",
        of(attempts.iter().filter(|it| it.early > 0).collect()),
    );
    check(
        "IME_ENTER",
        Status::Finding,
        "attempt in which the Enter after the composition did not commit exactly once",
        of(good
            .iter()
            .copied()
            .filter(|it| it.enter.is_some() && it.all != it.early + 1)
            .collect()),
    );
    let mut missing: Vec<u32> = good.iter().map(|attempt| first(attempt)).collect();
    let mut foreign = Vec::new();
    for number in core {
        match missing.iter().position(|it| it == number) {
            Some(place) => drop(missing.remove(place)),
            None => foreign.push(*number),
        }
    }
    if stop.is_some() {
        // The attempt that was not finished can have committed too.
        let last = attempts.last().map_or(0, |attempt| attempt.number);
        foreign.retain(|number| number / 100 <= last);
    }
    check(
        "IME_CORE_MISSING",
        Status::Finding,
        "commit that core did not log",
        missing,
    );
    check(
        "IME_CORE_FOREIGN",
        Status::Finding,
        "commit in core's log that no good attempt explains",
        foreign,
    );
    checks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typing::{
        Target,
        made_up::{MadeUp, State},
    };
    use std::{cell::RefCell, rc::Rc};

    fn order(kind: Kind, language: Language) -> Order {
        Order {
            machine: "made up".into(),
            root: PathBuf::new(),
            shell: ShellKind::Tauri,
            language,
            kind,
        }
    }
    /// The code of the worst check, and its status.
    fn worst(checks: &[Check]) -> (Status, &'static str) {
        [Status::Finding, Status::CouldNotJudge]
            .into_iter()
            .find_map(|status| {
                let mut found = checks.iter().filter(|check| check.status == status);
                found.next().map(|check| (status, check.code))
            })
            .unwrap_or((Status::Pass, ""))
    }

    impl Page for MadeUp {
        fn view(&mut self) -> Result<View, Stop> {
            let counts = self.counts()?;
            let state = self.0.borrow();
            Ok(View {
                attempt: state.attempt,
                counts,
                commits: state.commits,
                text: state.text.clone(),
                last_key: Value::Null,
                failure: "none".into(),
            })
        }
    }
    /// The handler of the product, which leaves an Enter of the input method alone, and that of the fixture.
    const RIGHT: fn(bool) -> u32 = |taken| u32::from(!taken);
    const CONTROL: fn(bool) -> u32 = |_| 1;

    /// Types a round into a made-up page: how it stopped, its attempts and its checks. No key leaves the test.
    fn typed(order: &Order, state: State) -> (Option<Stop>, Vec<Attempt>, Vec<Check>, MadeUp) {
        let made = MadeUp(Rc::new(RefCell::new(state)));
        let mut typist = Typist::new(made.clone(), made.clone());
        let mut attempts = Vec::new();
        let mut lines = 0;
        let stop = round(order, &mut typist, &mut |_| lines += 1, &mut attempts).err();
        // The attempt that stopped has its line too, whether it is kept or not.
        let done = |it: &&Attempt| !it.good || it.enter.is_some() || order.kind == Kind::Control;
        let stopped = usize::from(stop.is_some());
        assert_eq!(lines, attempts.iter().filter(done).count() + stopped);
        assert!(made.0.borrow().down.is_empty(), "a key stayed down");
        let reason = stop.as_ref().map(|stop| compose::stopped(stop).1);
        let checks = judge(order, &attempts, reason.as_deref(), &made.0.borrow().core);
        (stop, attempts, checks, made)
    }
    fn page_with(handler: fn(bool) -> u32) -> State {
        State {
            handler: Some(handler),
            attempt: 1,
            ..State::default()
        }
    }

    #[test]
    fn the_right_page_passes_in_both_languages() {
        for language in [Language::Ja, Language::Zh] {
            let trial = order(Kind::Trial, language);
            let (stop, attempts, checks, _) = typed(&trial, page_with(RIGHT));
            assert_eq!((stop, worst(&checks)), (None, (Status::Pass, "")));
            // The Escape before the first attempt makes it the second one of the page.
            let expected: Vec<_> = (2..5)
                .map(|number| Attempt {
                    number,
                    good: true,
                    early: 0,
                    all: 1,
                    enter: Some(1),
                })
                .collect();
            assert_eq!(attempts, expected);
        }
    }

    #[test]
    fn a_page_with_a_wrong_handler_is_red() {
        for (handler, code) in [
            (CONTROL, "IME_COMPOSING"),
            (|taken| if taken { 0 } else { 2 }, "IME_ENTER"),
            (|_| 0, "IME_ENTER"),
        ] {
            let trial = order(Kind::Trial, Language::Ja);
            let (_, _, checks, _) = typed(&trial, page_with(handler));
            assert_eq!(worst(&checks), (Status::Finding, code));
        }
    }

    #[test]
    fn the_control_must_commit_on_the_enter_that_ends_the_composition() {
        for language in [Language::Ja, Language::Zh] {
            let control = order(Kind::Control, language);
            for (handler, expected) in [
                (CONTROL, (Status::Pass, "")),
                (RIGHT, (Status::CouldNotJudge, "IME_CONTROL")),
            ] {
                let (_, attempts, checks, _) = typed(&control, page_with(handler));
                assert_eq!((attempts.len(), worst(&checks)), (10, expected));
            }
        }
    }

    /// Key 3 is the second letter of the first attempt, after the Escape and the first one.
    #[test]
    fn a_void_attempt_is_repeated_and_presses_no_second_enter() {
        let state = State {
            lost: vec![3],
            ..page_with(RIGHT)
        };
        let (stop, attempts, checks, _) = typed(&order(Kind::Trial, Language::Zh), state);
        assert_eq!((stop, worst(&checks)), (None, (Status::Pass, "")));
        assert_eq!(attempts.len(), 4);
        assert_eq!((attempts[0].good, attempts[0].enter), (false, None));
        assert!(attempts[1..].iter().all(|attempt| attempt.good));
    }

    #[test]
    fn without_an_input_method_the_round_ends_after_three_void_attempts() {
        let state = State {
            on_from: usize::MAX,
            ..page_with(RIGHT)
        };
        let (stop, attempts, checks, made) = typed(&order(Kind::Full, Language::Zh), state);
        assert_eq!((stop, attempts.len()), (None, 3));
        assert_eq!(worst(&checks), (Status::CouldNotJudge, "IME_ROUND"));
        // Each letter went into the field as itself, so an Enter would have committed.
        assert!(!made.0.borrow().pressed.contains(&VK_RETURN));
    }

    /// Key 8 is the Enter after the first composition: Escape, five letters and the Enter that ends it come before.
    #[test]
    fn an_enter_that_never_arrived_is_pressed_again() {
        let state = State {
            lost: vec![8],
            ..page_with(RIGHT)
        };
        let (_, attempts, checks, _) = typed(&order(Kind::Trial, Language::Zh), state);
        assert_eq!(worst(&checks), (Status::Pass, ""));
        assert_eq!((attempts[0].enter, attempts[0].all), (Some(2), 1));
    }

    /// No Enter after the first composition arrives, keys 8 to 12, so the round stops in its first attempt.
    #[test]
    fn a_commit_that_came_too_early_is_red_also_in_the_attempt_that_stops() {
        for (handler, expected) in [
            (CONTROL, (Status::Finding, "IME_COMPOSING")),
            (RIGHT, (Status::CouldNotJudge, "IME_ROUND")),
        ] {
            let state = State {
                lost: (8..=12).collect(),
                ..page_with(handler)
            };
            let (stop, _, checks, _) = typed(&order(Kind::Trial, Language::Zh), state);
            assert_eq!((stop, worst(&checks)), (Some(Stop::Deaf), expected));
            // The Enter that never arrived is no commit that is missing.
            let findings = checks.iter().filter(|it| it.status == Status::Finding);
            assert_eq!(findings.count(), usize::from(expected.0 == Status::Finding));
        }
    }

    #[test]
    fn typing_stops_without_a_page_that_starts_an_attempt() {
        let deaf = State {
            lost: (1..=5).collect(),
            ..page_with(RIGHT)
        };
        let behind = State {
            behind: true,
            ..page_with(RIGHT)
        };
        for (state, expected) in [(deaf, Stop::Deaf), (behind, Stop::Behind("made up".into()))] {
            let (stop, attempts, checks, _) = typed(&order(Kind::Trial, Language::Ja), state);
            assert_eq!((stop, attempts.len()), (Some(expected), 0));
            assert_eq!(worst(&checks), (Status::CouldNotJudge, "IME_ROUND"));
        }
    }

    fn good(number: u32) -> Attempt {
        Attempt {
            number,
            good: true,
            early: 0,
            all: 1,
            enter: Some(1),
        }
    }
    const fn void(number: u32) -> Attempt {
        Attempt {
            number,
            good: false,
            early: 0,
            all: 0,
            enter: None,
        }
    }

    #[test]
    fn core_has_exactly_one_line_for_each_good_attempt() {
        let trial = order(Kind::Trial, Language::Ja);
        let attempts = [good(2), void(3), good(4), good(6)];
        for (core, expected) in [
            (&[201, 401, 601][..], (Status::Pass, "")),
            (&[201, 401], (Status::Finding, "IME_CORE_MISSING")),
            (&[], (Status::Finding, "IME_CORE_MISSING")),
            // Twice, of a void attempt, of one that was never typed, and a second commit.
            (&[201, 401, 401, 601], (Status::Finding, "IME_CORE_FOREIGN")),
            (&[201, 301, 401, 601], (Status::Finding, "IME_CORE_FOREIGN")),
            (&[201, 401, 501, 601], (Status::Finding, "IME_CORE_FOREIGN")),
            (&[201, 401, 402, 601], (Status::Finding, "IME_CORE_FOREIGN")),
            (&[201, 401, 601, 701], (Status::Finding, "IME_CORE_FOREIGN")),
        ] {
            let checks = judge(&trial, &attempts, None, core);
            assert_eq!(worst(&checks), expected, "{core:?}");
        }
    }

    /// The page of the control says that it committed, but only core's line proves it.
    #[test]
    fn a_control_without_a_line_of_core_is_no_control() {
        let control = order(Kind::Control, Language::Ja);
        let attempts: Vec<_> = (2..12)
            .map(|number| Attempt {
                early: 1,
                enter: None,
                ..good(number)
            })
            .collect();
        let mut core: Vec<_> = (2..12).map(|number| number * 100 + 1).collect();
        let pass = judge(&control, &attempts, None, &core);
        assert_eq!(worst(&pass), (Status::Pass, ""));
        core.remove(4);
        let quiet = judge(&control, &attempts, None, &core);
        assert_eq!(worst(&quiet), (Status::CouldNotJudge, "IME_CONTROL"));
    }

    #[test]
    fn too_few_good_or_too_many_void_attempts_are_no_round() {
        let trial = order(Kind::Trial, Language::Zh);
        let two = [good(2), good(3)];
        let voids = [void(2), void(3), void(4), good(5), good(6), good(7)];
        for (attempts, core) in [(&two[..], &[201, 301][..]), (&voids, &[501, 601, 701])] {
            let checks = judge(&trial, attempts, None, core);
            assert_eq!(worst(&checks), (Status::CouldNotJudge, "IME_ROUND"));
        }
    }

    /// A finding stays one if the round stops later, but the commit of the unfinished attempt is none.
    #[test]
    fn a_round_that_stopped_is_judged_as_far_as_it_came() {
        let full = order(Kind::Full, Language::Ja);
        let stopped = |core: &[u32]| worst(&judge(&full, &[good(2)], Some("made up"), core));
        let unfinished = (Status::CouldNotJudge, "IME_ROUND");
        assert_eq!(stopped(&[201, 301]), unfinished);
        assert_eq!(stopped(&[201, 202]), (Status::Finding, "IME_CORE_FOREIGN"));
    }

    #[test]
    fn only_the_commits_of_core_count() {
        let line = |role: &str, event: &str, op: &str, number: u32| Line {
            value: json!({"role": role, "evt": event, "f": {"op": op, "clientSeq": number}}),
            file: "made up".into(),
            number: 1,
        };
        let lines = [
            line("core", "core.docCommitted", "track.add", 0),
            line("core", "core.docCommitted", "track.set", 201),
            line("shell", "core.docCommitted", "track.set", 301),
            line("core", "core.docOpened", "track.set", 401),
            line("core", "core.docCommitted", "track.set", 501),
        ];
        assert_eq!(commits(&lines), [201, 501]);
    }

    #[test]
    fn the_full_rounds_hold_the_attempts_of_the_gate() {
        for (kind, language, enters, spaces) in [
            (Kind::Full, Language::Ja, 50, 25),
            (Kind::Full, Language::Zh, 50, 10),
            (Kind::Trial, Language::Ja, 3, 1),
            (Kind::Trial, Language::Zh, 2, 1),
            (Kind::Control, Language::Ja, 10, 5),
            (Kind::Control, Language::Zh, 10, 0),
        ] {
            let order = order(kind, language);
            let plans: Vec<_> = (0..order.attempts()).map(|good| order.plan(good)).collect();
            let with = |space| {
                let plan = Plan::new(language, space);
                plans.iter().filter(|it| **it == plan).count()
            };
            let ended = plans.iter().filter(|it| it.confirm.ends_with(&[VK_RETURN]));
            assert_eq!((ended.count(), with(true)), (enters, spaces), "{order:?}");
        }
    }

    #[test]
    fn an_order_is_whole_and_says_nothing_twice() {
        let whole = "--machine m --app-root r --shell electron --language zh";
        let parse = |line: &str| Order::parse(&line.split(' ').collect::<Vec<_>>());
        let expected = Order {
            machine: "m".into(),
            root: "r".into(),
            shell: ShellKind::Electron,
            language: Language::Zh,
            kind: Kind::Full,
        };
        assert_eq!(parse(whole), Some(expected));
        for (more, kind) in [("--trial", Kind::Trial), ("--control", Kind::Control)] {
            assert_eq!(parse(&format!("{more} {whole}")).unwrap().kind, kind);
        }
        for wrong in [
            "--machine m --app-root r --shell electron",
            "--machine m --app-root r --shell chrome --language zh",
            "--machine m --app-root r --shell electron --language en",
            "--machine m --app-root r --shell electron --language",
            &format!("{whole} --trial --control"),
            &format!("{whole} --machine n"),
            &format!("{whole} --fast"),
        ] {
            assert_eq!(parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn each_round_takes_only_its_own_page() {
        for (fixture, kind, right) in [
            (Some(true), Kind::Control, true),
            (Some(false), Kind::Control, false),
            (Some(false), Kind::Full, true),
            (Some(true), Kind::Full, false),
            (Some(false), Kind::Trial, true),
            (Some(true), Kind::Trial, false),
            (None, Kind::Control, false),
            (None, Kind::Full, false),
        ] {
            let given = right_page(fixture, kind);
            assert_eq!(given.is_ok(), right, "{fixture:?} {kind:?}");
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
            assert_eq!(end(&result(code)), (expected.0, expected.1.into()));
        }
    }
}
