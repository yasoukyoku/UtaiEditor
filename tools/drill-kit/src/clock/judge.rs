// SPDX-License-Identifier: GPL-3.0-or-later
//! The verdicts of the two clock cases from what was read, without a window and without a process.
use super::{
    page::{Answer, Last, Read, Tally},
    writer::Course,
};
use crate::{Check, Status, shell_layout::ShellKind, stacked};
use serde_json::json;
use std::fmt;
use utai_harness::{finding::Finding, logs::Line};

/// A page: the window that it is in, the engine and which page of this window and engine it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageId {
    pub window: String,
    pub engine: u32,
    pub load: u32,
}
impl fmt::Display for PageId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "{}:{} of engine {}",
            self.window, self.load, self.engine
        )
    }
}

/// The engine of the newest window by the log of the shell. The first engine need not be number 1: shell A counts each
/// try, and it tries again while the engine of the last run still holds the data folder. Shell B has one engine and
/// names none.
pub fn engine(lines: &[Line]) -> Option<u32> {
    let newest = lines
        .iter()
        .rfind(|line| line.value["evt"] == "window.opened")?;
    match &newest.value["f"]["engine"] {
        serde_json::Value::Null => Some(1),
        number => number.as_u64()?.try_into().ok(),
    }
}

/// A question whose answer no makes everything else of a run worthless.
#[derive(Clone, Debug)]
pub struct Gate {
    pub check: Check,
    /// Whether the answer is no. As long as nobody has an answer, the gate is open, so that the fault which kept the steps
    /// from it still shows.
    pub closed: bool,
}

/// What a page said of its visibility at one moment.
#[derive(Clone, Debug)]
pub struct Sight {
    pub page: PageId,
    pub state: String,
    pub changes: u64,
}
/// An engine gives a hidden page no frames and slow timers, so nothing is said about a run in which a page was hidden at
/// any time, also between two looks.
pub fn visible(sights: &[Sight]) -> Gate {
    let hidden = sights.iter().find(|sight| {
        let first = sights.iter().find(|first| first.page == sight.page);
        sight.state != "visible" || first.is_some_and(|first| first.changes != sight.changes)
    });
    let (status, detail) = match hidden {
        Some(sight) => {
            let (page, state, changes) = (&sight.page, &sight.state, sight.changes);
            let detail = format!(
                "{page} was {state} after {changes} changes, and a hidden page has no frames"
            );
            (Status::CouldNotJudge, detail)
        }
        None if sights.is_empty() => (Status::CouldNotJudge, "no page was looked at".into()),
        None => (Status::Pass, "every page was visible all the time".into()),
    };
    Gate {
        check: Check::new("CLOCK_VISIBLE", status, detail),
        closed: hidden.is_some(),
    }
}

/// What a run says at its end.
pub struct Said {
    pub exit_code: u8,
    pub checks: Vec<Check>,
    pub findings: Vec<Finding>,
    /// What a run with a closed gate would have said without it.
    pub withheld: Option<(Vec<Check>, Vec<Finding>)>,
}
/// A closed gate stands alone. Otherwise each check that found something is a finding beside those that are none of a
/// check.
pub fn say(gates: Vec<Gate>, checks: Vec<Check>, mut findings: Vec<Finding>) -> Said {
    let (closed, open): (Vec<_>, Vec<_>) = gates.into_iter().partition(|gate| gate.closed);
    let mut all: Vec<_> = open.into_iter().map(|gate| gate.check).collect();
    all.extend(checks);
    let found = all.iter().filter(|check| check.status == Status::Finding);
    findings.extend(found.map(|check| Finding::new(check.code, &check.detail)));
    if !closed.is_empty() {
        return Said {
            exit_code: 4,
            checks: closed.into_iter().map(|gate| gate.check).collect(),
            findings: vec![],
            withheld: Some((all, findings)),
        };
    }
    Said {
        exit_code: if findings.is_empty() {
            stacked::round_exit(&all)
        } else {
            1
        },
        checks: all,
        findings,
        withheld: None,
    }
}

/// One verdict from many: a finding counts more than a row that could not be judged, and without a row nothing is known.
fn sum(code: &'static str, rows: Vec<(Status, String)>) -> Check {
    let has = |wanted| rows.iter().any(|(status, _)| *status == wanted);
    let status = if has(Status::Finding) {
        Status::Finding
    } else if has(Status::CouldNotJudge) || rows.is_empty() {
        Status::CouldNotJudge
    } else {
        Status::Pass
    };
    let told: Vec<_> = rows
        .iter()
        .filter(|(row, _)| *row == status)
        .map(|(_, text)| text.as_str())
        .collect();
    let detail = if told.is_empty() {
        "it was not looked at".into()
    } else {
        told.join("; ")
    };
    Check::new(code, status, detail)
}

/// Why the writer has no record of its own in the buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoMapping {
    /// Windows refused it, to the shell or to the writer. That answers the question whether it works.
    Refused(String),
    /// Nobody asked Windows, so nothing is known.
    Failed(String),
}
impl NoMapping {
    /// From the error with which the page answered. Only one code stands for a call of Windows (docs/dev/shell.md).
    pub fn of(error: String) -> Self {
        match error.split(':').next() {
            Some("IPC_CONNECTION_FAILED") => Self::Refused(error),
            Some("IPC_METHOD_NOT_FOUND") => Self::Failed(format!(
                "{error}; the shell in ROOT is a build without the diagnostic methods"
            )),
            _ => Self::Failed(error),
        }
    }
}
impl fmt::Display for NoMapping {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) => write!(out, "the mapping was refused: {why}"),
            Self::Failed(why) => write!(out, "the mapping was not tried: {why}"),
        }
    }
}
/// The answer to the question whether the mapping works, where it does not. It has a code of its own, so that nobody takes
/// it for a count or a record that was right.
fn refused(why: String) -> Check {
    Check::new("CLOCK_MAPPING_REFUSED", Status::Pass, why)
}

/// What the page counted of the writer's own record, or why there is none.
pub type Own = Result<Tally, NoMapping>;
/// What the case `clock-stress` counted; a step that was not reached is `None`.
#[derive(Clone, Debug, Default)]
pub struct Stress {
    pub copy: Option<Tally>,
    pub mapped: Option<Own>,
    pub mixed: Option<Tally>,
    pub early: Option<Own>,
}
/// Shell A has two places that a page reads while they are written; shell B sends messages.
pub fn stress(kind: ShellKind, evidence: &Stress) -> Vec<Check> {
    let mut checks = vec![sequence("CLOCK_COPY", kind, evidence.copy)];
    let own = |code, own: &Option<Own>, judge: fn(&'static str, Option<Tally>) -> Check| match own {
        Some(Err(why)) => Check::new(code, Status::CouldNotJudge, why.to_string()),
        Some(Ok(tally)) => judge(code, Some(*tally)),
        None => judge(code, None),
    };
    match (kind, &evidence.mapped) {
        (ShellKind::Electron, _) => {}
        (_, Some(Err(why @ NoMapping::Refused(_)))) => checks.push(refused(why.to_string())),
        (_, mapped) => {
            checks.push(own("CLOCK_MAPPED", mapped, |code, tally| {
                sequence(code, ShellKind::Tauri, tally)
            }));
            // A count without its control says nothing, also when the second mapping is refused after the first one worked.
            checks.push(own("CLOCK_CONTROL_EARLY", &evidence.early, |code, tally| {
                control(
                    code,
                    tally,
                    |tally| tally.bad_checksum > 0 && tally.misfits > 0,
                    "numbers before the payload must give wrong checksums and records that do not fit",
                )
            }));
        }
    }
    checks.push(control(
        "CLOCK_CONTROL_MIXED",
        evidence.mixed,
        |tally| tally.misfits > 0,
        "a field of the record before must give records that do not fit",
    ));
    checks
}
fn counted(code: &'static str, status: Status, detail: String, tally: &Tally) -> Check {
    let mut check = Check::new(code, status, detail);
    check.numbers = json!({"attempts":tally.attempts,"accepted":tally.accepted,"different":tally.different,"badSequence":tally.bad_sequence,"badChecksum":tally.bad_checksum,"badOther":tally.bad_other,"misfits":tally.misfits});
    check
}
fn sequence(code: &'static str, kind: ShellKind, tally: Option<Tally>) -> Check {
    let Some(tally) = tally else {
        return Check::new(code, Status::CouldNotJudge, "the page did not count");
    };
    // Nobody but the reader of a place that is being written meets two numbers that differ.
    let torn = kind == ShellKind::Electron && tally.bad_sequence > 0;
    let (status, detail) = if tally.bad_checksum + tally.bad_other + tally.misfits > 0 || torn {
        (
            Status::Finding,
            "a record with matching numbers was wrong, or the page took one that nobody wrote",
        )
    } else if kind == ShellKind::Electron {
        if tally.different < 10_000 {
            (Status::CouldNotJudge, "under 10,000 different records")
        } else {
            (Status::Pass, "every message was a whole record")
        }
    } else if tally.attempts < 1_000_000 {
        (Status::CouldNotJudge, "under 1,000,000 attempts")
    } else if tally.accepted < tally.attempts / 100 {
        (Status::CouldNotJudge, "under 1 % of the attempts accepted")
    } else if tally.different < 1_000 {
        (Status::CouldNotJudge, "under 1,000 different records")
    } else if tally.bad_sequence == 0 {
        (
            Status::CouldNotJudge,
            "no attempt met the writer, so nothing was tried",
        )
    } else {
        (Status::Pass, "every accepted record was whole")
    };
    counted(code, status, detail.into(), &tally)
}
fn control(
    code: &'static str,
    tally: Option<Tally>,
    seen: impl Fn(&Tally) -> bool,
    detail: &str,
) -> Check {
    match tally {
        Some(tally) if seen(&tally) => counted(code, Status::Pass, detail.into(), &tally),
        Some(tally) => counted(code, Status::CouldNotJudge, detail.into(), &tally),
        None => Check::new(code, Status::CouldNotJudge, "the page did not count"),
    }
}

/// Which record of a page a look was at: the one that the shell gives, or the one that the writer keeps itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Shell,
    Mapped,
}
/// What a page showed of a source at one moment. Times of the case are milliseconds since its start.
#[derive(Clone, Debug)]
pub struct Look {
    pub at: i64,
    pub page: PageId,
    pub source: Source,
    /// The number and the epoch of its last record.
    pub last: Last,
    pub steps_back: u64,
}
/// How the records went on that a page showed from one writer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Advance {
    Moves,
    /// No record of the writer, although there was time enough.
    Nothing,
    /// The same record for too long.
    Stands,
    /// An older number, or a record of another writer after one of this writer.
    Back,
    /// Too few looks, or too long a time without one.
    Unseen,
}
impl Advance {
    fn status(self) -> Status {
        match self {
            Self::Moves => Status::Pass,
            Self::Unseen => Status::CouldNotJudge,
            Self::Nothing | Self::Stands | Self::Back => Status::Finding,
        }
    }
}
/// The time that a page has for its first record of a writer, and the longest one without a look.
pub const FIRST_MS: i64 = 10_000;
/// The time after which a record that is still the last one stands. The writer writes every 10 ms and the page shows its
/// readings four times a second.
const STANDS_MS: i64 = 2_000;
/// What the looks at one source of one page say, which come in the order of time, and the longest time without one, in
/// milliseconds. `span` is the time in which both the page and the writer were there.
pub fn advance(span: Span, epoch: u32, looks: &[&Look]) -> (Advance, i64) {
    let (mut before, mut gap) = (span.from, 0);
    for at in looks.iter().map(|look| look.at).chain(span.to) {
        gap = gap.max(at - before);
        before = at;
    }
    let advance = match went(span.from, epoch, looks) {
        Advance::Moves if gap > FIRST_MS => Advance::Unseen,
        advance => advance,
    };
    (advance, gap)
}
fn went(from: i64, epoch: u32, looks: &[&Look]) -> Advance {
    // The newest number and when it was first seen.
    let mut newest = None::<(i64, u32)>;
    let mut moved = false;
    for look in looks {
        if look.steps_back > 0 {
            return Advance::Back;
        }
        match (look.last.filter(|(_, of)| *of == epoch), newest) {
            (None, Some(_)) => return Advance::Back,
            (Some((number, _)), Some((_, before))) if number < before => return Advance::Back,
            (Some((number, _)), Some((since, before))) if number == before => {
                if look.at - since >= STANDS_MS {
                    return Advance::Stands;
                }
            }
            (None, None) if look.at - from > FIRST_MS => return Advance::Nothing,
            (None, None) => {}
            (Some((number, _)), before) => {
                moved |= before.is_some();
                newest = Some((look.at, number));
            }
        }
    }
    if moved {
        Advance::Moves
    } else {
        Advance::Unseen
    }
}

/// An answer to `read`, and the kit's counter before the press and after the answer.
#[derive(Clone, Debug)]
pub struct Reading {
    pub page: PageId,
    pub epoch: u32,
    pub before: i64,
    pub after: i64,
    /// `None` if the page had no record at the press.
    pub read: Option<Read>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playhead {
    Right,
    /// It took so long that a clock which is wrong by 100 ms could look right.
    Slow,
    /// The page's counter is not a moment between the press and its answer.
    WrongCounter,
    /// The page's frame is not the one of the course at the page's own counter.
    WrongFrame,
    /// The page has no record at all.
    NoRecord,
}
impl Playhead {
    fn wrong(self) -> bool {
        matches!(self, Self::WrongCounter | Self::WrongFrame | Self::NoRecord)
    }
}
/// The width of a reading that still shows a shift of 100 ms to either side.
const WIDTH_S: f64 = 0.1;
pub fn playhead(course: &Course, reading: &Reading) -> Playhead {
    let Some(read) = reading.read else {
        return Playhead::NoRecord;
    };
    let frequency = course.frequency as f64;
    let half = read.round_trip_us / 2e6 * frequency;
    let (first, last) = (reading.before as f64 - half, reading.after as f64 + half);
    let counter = read.counter;
    if counter < first || counter > last {
        return Playhead::WrongCounter;
    }
    let frame = (counter - course.start as f64) * course.rate as f64 / frequency;
    if (read.playhead - frame).abs() > 1.0 {
        return Playhead::WrongFrame;
    }
    if last - first >= WIDTH_S * frequency {
        return Playhead::Slow;
    }
    Playhead::Right
}

/// The time from `from` to `to`, or to the end of the case.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub from: i64,
    pub to: Option<i64>,
}
impl Span {
    /// The time in both, unless it is empty.
    fn both(self, other: Self) -> Option<Self> {
        let from = self.from.max(other.from);
        let to = [self.to, other.to].into_iter().flatten().min();
        to.is_none_or(|to| from < to).then_some(Self { from, to })
    }
    fn has(self, at: i64) -> bool {
        at >= self.from && self.to.is_none_or(|to| at <= to)
    }
}
#[derive(Clone, Debug)]
pub struct Writing {
    pub epoch: u32,
    /// Its record stands still, so every verdict about it must be red.
    pub control: bool,
    pub course: Course,
    pub span: Span,
}
/// What the pages showed after the writer of an epoch had ended.
#[derive(Clone, Debug)]
pub struct Kept {
    pub epoch: u32,
    /// The moment of the first of two looks.
    pub at: i64,
    /// The last records at both looks, and for how long the page had read no good record at the second one.
    pub pages: Vec<(PageId, [Last; 2], u64)>,
}
/// The time between the two looks. A page that has read no record since the writer ended has none for longer than that.
pub const KEPT_MS: u64 = 1_000;
/// The exit code of a renderer that wrote where it may not (STATUS_ACCESS_VIOLATION).
const ACCESS_VIOLATION: &str = "0xC0000005";
/// What the case `clock` saw; a step that was not reached is `None` or empty.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    pub writers: Vec<Writing>,
    pub pages: Vec<(PageId, Span)>,
    /// When the writer of an epoch had the buffer of the pages mapped.
    pub mapped: Vec<(u32, Span)>,
    /// Why it had not, for each time that this was so.
    pub unmapped: Vec<NoMapping>,
    pub looks: Vec<Look>,
    pub readings: Vec<Reading>,
    pub kept: Option<Kept>,
    /// What came of the write into the buffer: the exit code of the renderer, or the answer of the page.
    pub read_only: Option<String>,
    /// How many times the shell had been started after its engine was lost.
    pub shell_starts: Option<usize>,
    /// What the window that released the buffer said about it.
    pub released: Option<String>,
    /// The answers to the diagnostic methods where nobody may serve them.
    pub refusals: Vec<(&'static str, Answer)>,
}
/// How the records of a writer went on in a page, and the longest time without a look.
struct Went<'a> {
    page: &'a PageId,
    epoch: u32,
    advance: Advance,
    gap: i64,
}
impl Evidence {
    /// How the records of one writer went on, on each page that was there at the time.
    fn advances(&self, source: Source, epoch: u32, span: Span) -> impl Iterator<Item = Went<'_>> {
        self.pages.iter().filter_map(move |(page, there)| {
            let span = span.both(*there)?;
            let looks: Vec<_> = self
                .looks
                .iter()
                .filter(|look| look.source == source && look.page == *page && span.has(look.at))
                .collect();
            let (advance, gap) = advance(span, epoch, &looks);
            Some(Went {
                page,
                epoch,
                advance,
                gap,
            })
        })
    }
    /// The control: the record stands still, and both the sequence and the playhead must say so in both windows. What is not
    /// red closes the gate. What is red in another way shows a fault of the page, not that the case notices such a record:
    /// the gate stays open, so that the fault comes out with the next writer, but the control has not passed. A control that
    /// did not come to its end has no answer.
    pub fn control(&self) -> Gate {
        let (mut windows, mut green, mut other) = (0, false, Vec::new());
        let over = |writer: &&Writing| writer.control && writer.span.to.is_some();
        for writer in self.writers.iter().filter(over) {
            for went in self.advances(Source::Shell, writer.epoch, writer.span) {
                windows += 1;
                let seen: Vec<_> = self.playheads(writer, went.page).collect();
                if went.advance != Advance::Stands || seen != [Playhead::WrongFrame] {
                    other.push(format!("{}: {:?}, {seen:?}", went.page, went.advance));
                    let red = !seen.is_empty() && seen.iter().all(|playhead| playhead.wrong());
                    green |= !red || went.advance.status() != Status::Finding;
                }
            }
        }
        let (status, detail) = if windows < 2 {
            let detail = "the control did not come to its end in two windows";
            (Status::CouldNotJudge, detail.into())
        } else if other.is_empty() {
            let detail = "a record that stands still was red in both windows";
            (Status::Pass, detail.into())
        } else {
            (Status::CouldNotJudge, other.join("; "))
        };
        Gate {
            check: Check::new("CLOCK_CONTROL", status, detail),
            closed: windows >= 2 && green,
        }
    }
    fn playheads<'a>(
        &'a self,
        writer: &'a Writing,
        page: &'a PageId,
    ) -> impl Iterator<Item = Playhead> + 'a {
        self.readings
            .iter()
            .filter(|reading| reading.epoch == writer.epoch && reading.page == *page)
            .map(|reading| playhead(&writer.course, reading))
    }
}

/// The verdict about how records went on, and `more` rows that are none of a page. The numbers tell for each page how long
/// nobody looked at it, because nothing is said about that time.
fn advanced(code: &'static str, went: &[Went<'_>], more: Vec<(Status, String)>) -> Check {
    let mut rows = more;
    rows.extend(went.iter().map(|went| {
        let text = format!("{}, writer {}: {:?}", went.page, went.epoch, went.advance);
        (went.advance.status(), text)
    }));
    let gaps: Vec<_> = went
        .iter()
        .map(|went| json!({"page":went.page.to_string(),"writer":went.epoch,"longestGapMs":went.gap}))
        .collect();
    let mut check = sum(code, rows);
    check.numbers = json!(gaps);
    check
}
/// The verdicts of the case `clock` behind its two gates. `diagnostic` says whether the shell serves the two diagnostic
/// methods.
pub fn course(
    kind: ShellKind,
    diagnostic: bool,
    evidence: &Evidence,
    lines: &[Line],
) -> Vec<Check> {
    let good = |good, text: String| (if good { Status::Pass } else { Status::Finding }, text);
    let writers = || evidence.writers.iter().filter(|writer| !writer.control);
    let mut advances = Vec::new();
    let mut playheads = Vec::new();
    for writer in writers() {
        let epoch = writer.epoch;
        advances.extend(evidence.advances(Source::Shell, epoch, writer.span));
        for (page, there) in &evidence.pages {
            if writer.span.both(*there).is_none() {
                continue;
            }
            let seen: Vec<_> = evidence.playheads(writer, page).collect();
            let (status, what) = if let Some(wrong) = seen.iter().find(|seen| seen.wrong()) {
                (Status::Finding, format!("{wrong:?}"))
            } else if seen.contains(&Playhead::Right) {
                (Status::Pass, "Right".into())
            } else {
                (
                    Status::CouldNotJudge,
                    format!("no quick answer of {}", seen.len()),
                )
            };
            playheads.push((status, format!("{page}, writer {epoch}: {what}")));
        }
    }
    let kept = evidence.kept.iter().flat_map(|kept| {
        let there = evidence.pages.iter();
        let there = there.filter(|(_, span)| span.has(kept.at));
        there.map(|(page, _)| {
            let shown = kept.pages.iter().find(|(of, ..)| of == page);
            let Some((_, [one, two], age)) = shown else {
                return (Status::CouldNotJudge, format!("{page}: not looked at"));
            };
            let of_the_writer = one.is_some_and(|(_, epoch)| epoch == kept.epoch);
            good(
                of_the_writer && one == two && *age >= KEPT_MS,
                format!("{page}: {one:?}, then {two:?}, {age} ms after its last good read"),
            )
        })
    });
    let mut checks = vec![
        advanced("CLOCK_ADVANCES", &advances, vec![]),
        sum("CLOCK_PLAYHEAD", playheads),
        sum("CLOCK_KEPT", kept.collect()),
    ];
    if !diagnostic {
        let refused = evidence.refusals.iter().map(|(button, answer)| {
            let refused = matches!(answer, Answer::Failed(_, error) if error.starts_with("IPC_METHOD_NOT_FOUND"));
            good(refused, format!("{button}: {answer:?}"))
        });
        checks.push(sum("CLOCK_METHODS", refused.collect()));
    }
    if kind == ShellKind::Electron {
        return checks;
    }
    if diagnostic {
        let mapped = evidence.mapped.iter();
        let mapped: Vec<_> = mapped
            .flat_map(|(epoch, span)| evidence.advances(Source::Mapped, *epoch, *span))
            .collect();
        let (no, failed): (Vec<_>, Vec<_>) = evidence
            .unmapped
            .iter()
            .partition(|why| matches!(why, NoMapping::Refused(_)));
        // Where every mapping was refused, there is no record to judge.
        if no.is_empty() || !failed.is_empty() || !mapped.is_empty() {
            let failed = failed
                .iter()
                .map(|why| (Status::CouldNotJudge, why.to_string()));
            checks.push(advanced("CLOCK_MAPPED", &mapped, failed.collect()));
        }
        if !no.is_empty() {
            let no: Vec<_> = no.iter().map(|why| why.to_string()).collect();
            checks.push(refused(no.join("; ")));
        }
    }
    let event = |line: &Line, name: &str| {
        line.value["role"] == "shell" && line.value["evt"].as_str() == Some(name)
    };
    let posted = evidence.pages.iter().map(|(page, _)| {
        // A view keeps its name when its page is loaded again, so it has a line for each of its pages.
        let view = |page: &PageId| format!("{}:{}", page.window, page.engine);
        let mine = view(page);
        let posted = lines
            .iter()
            .filter(|line| event(line, "clock.posted") && line.value["f"]["view"] == mine)
            .count();
        let pages = evidence.pages.iter();
        let pages = pages.filter(|(other, _)| view(other) == mine).count();
        good(posted == pages, format!("{page}: {posted} for {pages}"))
    });
    checks.push(sum("CLOCK_POSTED", posted.collect()));
    let failed = lines
        .iter()
        .filter(|line| event(line, "clock.bufferFailed"))
        .map(|line| (Status::Finding, line.value["f"].to_string()));
    let mut failed: Vec<_> = failed.collect();
    if failed.is_empty() {
        failed.push(good(true, "no call for the buffer failed".into()));
    }
    checks.push(sum("CLOCK_BUFFER", failed));
    let read_only = evidence.read_only.iter().map(|what| {
        let text = format!("the write into the buffer gave {what}");
        good(what == ACCESS_VIOLATION, text)
    });
    checks.push(sum("CLOCK_READ_ONLY", read_only.collect()));
    let starts = evidence.shell_starts.map(|starts| {
        let text = format!("{starts} starts of the shell after its engine was lost");
        good(starts == 1, text)
    });
    checks.push(sum("CLOCK_ENGINE_LOSS", starts.into_iter().collect()));
    let released = evidence.released.iter().map(|values| {
        let text = format!("after the release the buffer is {values}");
        good(values == "ArrayBuffer 0", text)
    });
    checks.push(sum("CLOCK_RELEASE", released.collect()));
    checks
}
