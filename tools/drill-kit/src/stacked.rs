// SPDX-License-Identifier: GPL-3.0-or-later
//! Two stacked windows whose renderers end close together must both get a page that UI Automation can read.
use crate::{Check, Status, desktop::Placement, readings, shell_layout::Layout};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use utai_harness::{logs::Line, verdict};

/// The command limit of each read of a window after the losses; the driver adds its answer margin.
pub const READ_LIMIT: Duration = Duration::from_secs(4);
/// How long the kit waits for one new loss line per window.
pub const LOSS_WAIT: Duration = Duration::from_secs(10);
/// How long the kit keeps reading the windows, from the moment both loss lines are there.
pub const READ_WINDOW: Duration = Duration::from_secs(10);
/// From this logged gap between the two losses on, a round cannot be judged: the defect was seen with gaps of 1 to
/// 168 ms and not at 310 ms or more; the gaps between were not measured.
pub const GAP_LIMIT_MS: i64 = 300;
/// The placement thread's result must arrive within this limit.
const PLACE_LIMIT: Duration = Duration::from_secs(5);
/// The pause between two passes over the windows.
const READ_PAUSE: Duration = Duration::from_millis(100);
/// The stage of the placement checked again immediately before the first end.
pub const BEFORE_ENDS: &str = "before the ends";

/// One start of the application: whose renderer ends first, and how long before the other one's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    pub number: u32,
    pub first: &'static str,
    pub wait_ms: u64,
}
impl Round {
    pub fn second(self) -> &'static str {
        if self.first == "main" { "w2" } else { "main" }
    }
    /// How stdout names the round.
    pub fn label(self) -> String {
        format!(
            "round {} order {},{} wait {} ms",
            self.number,
            self.first,
            self.second(),
            self.wait_ms
        )
    }
    /// Where a check of this round applies, as stdout prints it after the code: the round, then the window that the
    /// check concerns (`main,w2` when both) and the stage of a check that runs twice (`before the ends`).
    pub fn place(self, window: Option<&str>, stage: Option<&str>) -> String {
        let mut place = self.label();
        if let Some(window) = window {
            place.push_str(" window ");
            place.push_str(window);
        }
        if let Some(stage) = stage {
            place.push(' ');
            place.push_str(stage);
        }
        place
    }
}
pub const ROUNDS: [Round; 4] = [
    Round {
        number: 1,
        first: "main",
        wait_ms: 0,
    },
    Round {
        number: 2,
        first: "w2",
        wait_ms: 0,
    },
    Round {
        number: 3,
        first: "main",
        wait_ms: 50,
    },
    Round {
        number: 4,
        first: "w2",
        wait_ms: 50,
    },
];

/// What one read through the page driver gave.
#[derive(Clone, Debug)]
pub enum Reply {
    /// The driver answered, with `ok` true or false.
    Answered(Value),
    /// The driver gave no answer within the command limit and its margin, and is lost (`Driver::is_lost`).
    Lost(String),
    /// Any other error, with the driver not lost: no answer of the window, so the reads stop and the step fails. For
    /// example a read not begun because the round's deadline could cut it short (`read_in_time`), a driver that ended
    /// between two commands so that the command could not be written, a failed transcript write or no driver
    /// attached.
    Failed(utai_harness::Error),
}
impl Reply {
    /// From the result of `RealPage::request_read` and whether the driver is lost after it (`RealPage::lost`).
    pub fn of(result: utai_harness::Result<Value>, lost: bool) -> Self {
        match result {
            Ok(value) => Self::Answered(value),
            Err(error) if lost => Self::Lost(error.to_string()),
            Err(error) => Self::Failed(error),
        }
    }
}

/// One answer of the page driver to a read.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// `ok` true with this text.
    Text(String),
    /// `ok` false (for example `timeout` or `notFound`), or `ok` true without a text.
    Refused { code: String, step: String },
    /// No answer within the command limit and the driver's margin: the driver is lost.
    Lost(String),
}
impl Answer {
    /// From one reply of the driver; an error that did not lose the driver is returned as the caller's error.
    pub fn of(reply: Reply) -> utai_harness::Result<Self> {
        Ok(match reply {
            Reply::Answered(value) if value["ok"] == true => match value["data"]["text"].as_str() {
                Some(text) => Self::Text(text.into()),
                None => Self::Refused {
                    code: "noText".into(),
                    step: "data.text".into(),
                },
            },
            Reply::Answered(value) => Self::Refused {
                code: value["code"].as_str().unwrap_or("failed").into(),
                step: value["step"].as_str().unwrap_or("unknown").into(),
            },
            Reply::Lost(reason) => Self::Lost(reason),
            Reply::Failed(error) => return Err(error),
        })
    }
    pub fn json(&self, control: &str) -> Value {
        match self {
            Self::Text(text) => json!({"control":control,"ok":true,"text":text}),
            Self::Refused { code, step } => {
                json!({"control":control,"ok":false,"code":code,"step":step})
            }
            Self::Lost(error) => json!({"control":control,"lost":error}),
        }
    }
}

/// The text of a `sync` answer that shows a measured clock.
fn measured(sync: &Answer) -> Option<&str> {
    let Answer::Text(text) = sync else {
        return None;
    };
    matches!(readings::sync(text), Ok(readings::Sync::Measured { .. })).then_some(text.as_str())
}
/// The text of a measured clock that differs from `before`, the clock that the window showed before the ends. A new
/// document has a new time origin, so its clock prints another offset; the same text is the page from before.
fn fresh<'a>(sync: &'a Answer, before: Option<&str>) -> Option<&'a str> {
    measured(sync).filter(|text| Some(*text) != before)
}

/// One read of a window: `sync`, then `window` only when `sync` was measured (and differs from the clock read before
/// the ends).
#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    pub sync: Answer,
    pub window: Option<Answer>,
}
impl Attempt {
    /// Only a page that runs and talks to main writes a measured clock; its `window` must name the window itself.
    /// After the ends, `before` is the clock that the window showed before them, and the clock must differ from it.
    pub fn reads(&self, id: &str, before: Option<&str>) -> bool {
        let named = matches!(&self.window, Some(Answer::Text(text))
            if readings::window(text).is_ok_and(|window| window.id == id));
        fresh(&self.sync, before).is_some() && named
    }
    pub fn lost(&self) -> bool {
        matches!(self.sync, Answer::Lost(_)) || matches!(self.window, Some(Answer::Lost(_)))
    }
    fn last(&self) -> Value {
        match &self.window {
            Some(window) => window.json("window"),
            None => self.sync.json("sync"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// `sync` measured and `window` naming the window, in one attempt.
    Read,
    /// The driver kept answering, but the window never gave `read`.
    Empty,
    /// The driver gave no answer within its limit and is lost, or the window was not read after that.
    NoAnswer,
}
impl Reading {
    pub fn name(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Empty => "empty",
            Self::NoAnswer => "noAnswer",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WindowResult {
    pub id: String,
    pub reading: Reading,
    pub last: Value,
    pub attempts: usize,
    /// The clock that the window showed before the ends, which a read after them must differ from.
    pub sync_before: Option<String>,
    /// The clock of the attempt that gave `read`.
    pub read_sync: Option<String>,
}
impl WindowResult {
    pub fn json(&self) -> Value {
        json!({"id":self.id,"result":self.reading.name(),"lastAnswer":self.last,"attempts":self.attempts,"syncBefore":self.sync_before,"readSync":self.read_sync})
    }
}

/// The result of one window from its attempts; `before` is the clock that it showed before the ends, if any, and
/// `lost` says that the driver was lost during this pass of reads. A window without an attempt was not read after the
/// driver was lost, or its first turn came after the reading time.
pub fn window_result(
    id: &str,
    attempts: &[Attempt],
    before: Option<&str>,
    lost: bool,
) -> WindowResult {
    let read = attempts.iter().find(|attempt| attempt.reads(id, before));
    let reading = if read.is_some() {
        Reading::Read
    } else if lost {
        Reading::NoAnswer
    } else {
        Reading::Empty
    };
    WindowResult {
        id: id.into(),
        reading,
        last: attempts.last().map_or_else(
            || {
                if lost {
                    json!({"control":null,"lost":"not read: the driver was lost before"})
                } else {
                    json!({"control":null,"notRead":"the reading time was over before its first read"})
                }
            },
            Attempt::last,
        ),
        attempts: attempts.len(),
        sync_before: before.map(str::to_string),
        read_sync: read
            .and_then(|attempt| measured(&attempt.sync))
            .map(str::to_string),
    }
}

/// What the reads of the windows gave.
#[must_use]
#[derive(Debug)]
pub struct Reads {
    /// One result per window, in the order of the reads. After an `error`, only the windows that had already given
    /// `read`: the others are left out and not judged, and their answers stay only in the driver's transcript.
    pub windows: Vec<WindowResult>,
    /// A reply that failed without losing the driver; it stopped the reads, and the step fails with it.
    pub error: Option<utai_harness::Error>,
}

/// One read of a window: its `sync`, then its `window` when the clock is measured and differs from `before`.
fn attempt(
    handle: &str,
    before: Option<&str>,
    read: &mut impl FnMut(&str, &str) -> Reply,
) -> utai_harness::Result<Attempt> {
    let sync = Answer::of(read(handle, "sync"))?;
    let window = if fresh(&sync, before).is_some() {
        Some(Answer::of(read(handle, "window"))?)
    } else {
        None
    };
    Ok(Attempt { sync, window })
}

/// Reads the windows (id, driver handle) in turn, the first entry first, until each one gave `read`, the driver is
/// lost, or `limit` has passed. A read of a window (its `sync`, then its `window`) counts only when it begins within
/// `limit`; the time is checked before each window's read. `before` holds the results of the reads before the ends
/// (empty for those reads): a window's clock must then differ from the one it showed there. `read` reads one control
/// of one handle. A reply that failed without losing the driver stops the reads with that error.
pub fn read_windows(
    windows: &[(&str, &str)],
    before: &[WindowResult],
    limit: Duration,
    read: impl FnMut(&str, &str) -> Reply,
) -> Reads {
    let from = Instant::now();
    read_windows_by(|| from.elapsed(), windows, before, limit, read)
}
/// The same with the clock of the caller, which gives the time since the start of the reads.
pub fn read_windows_by(
    elapsed: impl Fn() -> Duration,
    windows: &[(&str, &str)],
    before: &[WindowResult],
    limit: Duration,
    mut read: impl FnMut(&str, &str) -> Reply,
) -> Reads {
    // Each window with its handle and the clock that it showed before the ends.
    let targets: Vec<(&str, &str, Option<&str>)> = windows
        .iter()
        .map(|&(id, handle)| {
            let earlier = before
                .iter()
                .find(|window| window.id == id)
                .and_then(|window| window.read_sync.as_deref());
            (id, handle, earlier)
        })
        .collect();
    let mut attempts = vec![Vec::<Attempt>::new(); windows.len()];
    let mut lost = false;
    let mut error = None;
    'passes: loop {
        for (&(id, handle, earlier), tried) in targets.iter().zip(&mut attempts) {
            if lost || elapsed() >= limit || tried.iter().any(|attempt| attempt.reads(id, earlier))
            {
                continue;
            }
            match attempt(handle, earlier, &mut read) {
                Ok(attempt) => {
                    lost |= attempt.lost();
                    tried.push(attempt);
                }
                Err(failed) => {
                    error = Some(failed);
                    break 'passes;
                }
            }
        }
        let all_read = targets
            .iter()
            .zip(&attempts)
            .all(|(&(id, _, earlier), tried)| {
                tried.iter().any(|attempt| attempt.reads(id, earlier))
            });
        let spent = elapsed();
        if lost || all_read || spent >= limit {
            break;
        }
        std::thread::sleep(READ_PAUSE.min(limit - spent));
    }
    let results = targets
        .iter()
        .zip(&attempts)
        .map(|(&(id, _, earlier), tried)| window_result(id, tried, earlier, lost));
    Reads {
        windows: if error.is_some() {
            results
                .filter(|window| window.reading == Reading::Read)
                .collect()
        } else {
            results.collect()
        },
        error,
    }
}

/// Begins a read only while the round's deadline leaves its whole command limit and the driver's answer `margin`. A
/// deadline that ran out during a read would lose the driver (and its watchdog would end it), and the window would be
/// blamed for it. Otherwise the read is not begun, and the reads stop with `Reply::Failed`: no window is blamed.
pub fn read_in_time(
    overall: &utai_harness::Deadline,
    margin: Duration,
    read: impl FnOnce() -> Reply,
) -> Reply {
    if overall.remaining() < READ_LIMIT.saturating_add(margin) {
        return Reply::Failed(overall.fail(format!(
            "no read begun: the round has less than the read's command limit of {} s and the driver's answer margin of {} s left",
            READ_LIMIT.as_secs(),
            margin.as_secs()
        )));
    }
    read()
}

/// The shell's lines for a lost renderer of a window, in the order of the log: not a renderer that stopped answering,
/// nor a helper of the engine, whose line names no window.
pub fn renderer_losses(lines: &[Line]) -> Vec<&Line> {
    lines
        .iter()
        .filter(|line| {
            line.value["evt"] == "shell.rendererGone"
                && line.value["f"]["kind"] == "renderProcessExited"
        })
        .collect()
}

/// The lines for a lost renderer of a window after the first `baseline` ones, which were there before the ends.
pub fn new_losses(lines: &[Line], baseline: usize) -> Vec<Line> {
    renderer_losses(lines)
        .into_iter()
        .skip(baseline)
        .cloned()
        .collect()
}

/// The lines without the round's own losses, which the rule on unexpected events must not see: for each window in
/// `attempted`, whose renderer the round tried to end, the shell's first loss line of that window and the
/// `page.replaced` end of its first page.
pub fn without_own_losses(lines: &[Line], attempted: &[&str]) -> Vec<Line> {
    let mut own: Vec<(&str, &str, String)> = attempted
        .iter()
        .flat_map(|window| {
            [
                ("shell.rendererGone", "windowId", window.to_string()),
                ("page.replaced", "view", format!("{window}:1")),
            ]
        })
        .collect();
    lines
        .iter()
        .filter(|line| {
            if line.value["role"] != "shell" {
                return true;
            }
            let at = own.iter().position(|(event, key, value)| {
                line.value["evt"] == *event
                    && line.value["f"][*key] == *value
                    && (*event != "shell.rendererGone"
                        || line.value["f"]["kind"] == "renderProcessExited")
            });
            if let Some(at) = at {
                own.remove(at);
                return false;
            }
            true
        })
        .cloned()
        .collect()
}

/// The window ids of the new loss lines in log order, and the logged gap in milliseconds: from the first line to the
/// first line of the other window.
pub fn logged(lines: &[Line]) -> (Vec<String>, Option<i64>) {
    let order = lines
        .iter()
        .map(|line| {
            line.value["f"]["windowId"]
                .as_str()
                .unwrap_or("")
                .to_string()
        })
        .collect();
    let time = |line: &Line| line.value["t"].as_str().and_then(verdict::timestamp_ms);
    let gap = lines.first().and_then(|first| {
        let other = lines
            .iter()
            .find(|line| line.value["f"]["windowId"] != first.value["f"]["windowId"])?;
        Some(time(other)? - time(first)?)
    });
    (order, gap)
}

/// What one round saw, step by step; a step that was not reached is `None` or empty.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    /// Placing w2 over main, or why the two top-level windows could not be told apart.
    pub placed: Option<Result<Placement, String>>,
    /// The windows read before the ends. After a read that failed, only those that had given `read`: the others are
    /// left out, and their answers stay only in the driver's transcript.
    pub before: Vec<WindowResult>,
    /// The number of renderer identities, or why they could not be collected.
    pub renderers: Option<Result<usize, String>>,
    /// The placement checked again immediately before the first end.
    pub rechecked: Option<Placement>,
    /// The new loss lines, in the order of the log.
    pub losses: Option<Vec<Line>>,
    /// The reads after the losses; after a read that failed, as in `before`.
    pub reads: Vec<WindowResult>,
}

/// The round's own checks, in the order of its steps. A round that could not be placed, read before, or ended with
/// exactly two renderers stops there; a `STACKED_READ` failure stands whatever the logged order or gap, except for a
/// window that still shows its clock from before the ends while no new loss line names it.
pub fn judge(round: Round, evidence: &Evidence) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut add = |code: &'static str, status: Status, window: &str, detail: String| {
        let mut check = Check::new(code, status, detail);
        check.numbers = json!({"round":round.number,"order":[round.first,round.second()],"askedWaitMs":round.wait_ms,"window":window});
        if code == "STACKED_PLACE" && checks.iter().any(|check: &Check| check.code == code) {
            // The placement checked again immediately before the first end; stdout tells it from the first one.
            check.numbers["stage"] = json!(BEFORE_ENDS);
        }
        checks.push(check);
    };
    let Some(placed) = &evidence.placed else {
        return checks;
    };
    let problem = match placed {
        Ok(placement) => placement.problem(),
        Err(problem) => Some(problem.clone()),
    };
    if let Some(problem) = problem {
        add(
            "STACKED_PLACE",
            Status::CouldNotJudge,
            "w2",
            format!("w2 could not be placed exactly over main: {problem}"),
        );
        return checks;
    }
    add(
        "STACKED_PLACE",
        Status::Pass,
        "w2",
        "w2 lies exactly over main and above it".into(),
    );
    if evidence.before.is_empty() {
        return checks;
    }
    for window in &evidence.before {
        let read = window.reading == Reading::Read;
        add(
            "STACKED_BEFORE",
            if read {
                Status::Pass
            } else {
                Status::CouldNotJudge
            },
            &window.id,
            format!(
                "before the ends {} gave {}; last answer {}",
                window.id,
                window.reading.name(),
                window.last
            ),
        );
    }
    if evidence
        .before
        .iter()
        .any(|window| window.reading != Reading::Read)
    {
        return checks;
    }
    match &evidence.renderers {
        None => return checks,
        Some(Ok(2)) => add(
            "STACKED_RENDERERS",
            Status::Pass,
            "main,w2",
            "two renderer identities: the older is main's, the newer w2's".into(),
        ),
        Some(Ok(count)) => {
            add(
                "STACKED_RENDERERS",
                Status::CouldNotJudge,
                "main,w2",
                format!("{count} renderer identities; exactly two are required"),
            );
            return checks;
        }
        Some(Err(error)) => {
            add(
                "STACKED_RENDERERS",
                Status::CouldNotJudge,
                "main,w2",
                format!("renderer identities could not be collected: {error}"),
            );
            return checks;
        }
    }
    let Some(rechecked) = &evidence.rechecked else {
        return checks;
    };
    if let Some(problem) = rechecked.problem() {
        add(
            "STACKED_PLACE",
            Status::CouldNotJudge,
            "w2",
            format!(
                "immediately before the first end w2 no longer lay exactly over main: {problem}"
            ),
        );
        return checks;
    }
    add(
        "STACKED_PLACE",
        Status::Pass,
        "w2",
        "immediately before the first end w2 still lay exactly over main and above it".into(),
    );
    if let Some(lines) = &evidence.losses {
        let (order, gap) = logged(lines);
        let both = ["main", "w2"]
            .iter()
            .all(|id| order.iter().any(|logged| logged == id));
        let first = order.first().map_or("none", String::as_str);
        if !both {
            add(
                "STACKED_ORDER",
                Status::CouldNotJudge,
                first,
                format!(
                    "expected one new loss line per window within {} s; logged {order:?}",
                    LOSS_WAIT.as_secs()
                ),
            );
        } else if first == round.first {
            add(
                "STACKED_ORDER",
                Status::Pass,
                first,
                format!("the first loss line names {first}; logged {order:?}"),
            );
        } else if round.wait_ms == 0 {
            // The two ends were sent at once, well under a millisecond apart, so the round does not decide which
            // renderer is lost first. Either window may be the first one, and both are read after the losses.
            add(
                "STACKED_ORDER",
                Status::Pass,
                first,
                format!(
                    "the ends were sent at once and the first loss line names {first}; logged {order:?}"
                ),
            );
        } else {
            add(
                "STACKED_ORDER",
                Status::CouldNotJudge,
                first,
                format!(
                    "the first loss line names {first}, not {}; logged {order:?}",
                    round.first
                ),
            );
        }
        // The gap lies between the two windows' losses, so it concerns both.
        match gap {
            Some(gap) if (0..GAP_LIMIT_MS).contains(&gap) => add(
                "STACKED_GAP",
                Status::Pass,
                "main,w2",
                format!("logged gap {gap} ms, below {GAP_LIMIT_MS} ms; logged {order:?}"),
            ),
            Some(gap) => add(
                "STACKED_GAP",
                Status::CouldNotJudge,
                "main,w2",
                format!(
                    "logged gap {gap} ms is not from 0 to below {GAP_LIMIT_MS} ms; logged {order:?}"
                ),
            ),
            None => add(
                "STACKED_GAP",
                Status::CouldNotJudge,
                "main,w2",
                format!("no logged gap between the two windows' loss lines; logged {order:?}"),
            ),
        }
    }
    // The windows that a new loss line names.
    let lost = evidence
        .losses
        .as_deref()
        .map_or_else(Vec::new, |lines| logged(lines).0);
    for window in &evidence.reads {
        // After a logged loss, the clock from before the ends is the old page's tree. Without a loss line of the
        // window, its renderer may not have been lost, and its old page may simply still run.
        let old = shows_clock_before(window);
        let named = lost.contains(&window.id);
        let (status, why) = match (window.reading, old, named) {
            (Reading::Read, ..) => (Status::Pass, String::new()),
            (_, true, false) => (
                Status::CouldNotJudge,
                format!(
                    "; the clock from before the ends, and no new loss line names {}: its renderer may not have been lost",
                    window.id
                ),
            ),
            (_, true, true) => (Status::Finding, "; the clock from before the ends".into()),
            (_, false, _) => (Status::Finding, String::new()),
        };
        add(
            "STACKED_READ",
            status,
            &window.id,
            format!(
                "after the losses {} gave {}; last answer {}{why}",
                window.id,
                window.reading.name(),
                window.last
            ),
        );
    }
    checks
}

/// Whether the last answer of a window is the clock that it showed before the ends.
fn shows_clock_before(window: &WindowResult) -> bool {
    window.sync_before.is_some()
        && window.last["control"] == "sync"
        && window.last["text"].as_str() == window.sync_before.as_deref()
}

/// A round with a finding fails (1); otherwise one that has a check that could not be judged gives 4.
pub fn round_exit(checks: &[Check]) -> u8 {
    if checks.iter().any(|check| check.status == Status::Finding) {
        1
    } else if checks
        .iter()
        .any(|check| check.status == Status::CouldNotJudge)
    {
        4
    } else {
        0
    }
}

/// The case fails if a round failed; otherwise a round that could not begin gives 3, then one that could not be
/// judged 4.
pub fn case_exit(rounds: &[u8]) -> u8 {
    [1, 3, 4]
        .into_iter()
        .find(|code| rounds.contains(code))
        .unwrap_or(0)
}

/// One check of a round as the results hold it; `where` is what stdout prints after the code.
pub fn check_json(round: Round, check: &Check) -> Value {
    let result = match check.status {
        Status::Pass => "pass",
        Status::Finding => "finding",
        Status::CouldNotJudge => "could not judge",
    };
    let place = round.place(
        check.numbers["window"].as_str(),
        check.numbers["stage"].as_str(),
    );
    json!({"code":check.code,"result":result,"detail":check.detail,"numbers":check.numbers,"where":place})
}

/// The result of a round that was not run because an earlier one could not begin or left the root not empty.
pub fn skipped(round: Round, reason: &str) -> Value {
    json!({"exitCode":4,"checks":[{"code":"STACKED_SKIPPED","result":"could not judge","detail":reason,"where":round.place(Some("main,w2"), None)}],"findings":[]})
}

/// The result of a round that could not begin.
pub fn not_begun(round: Round, error: &str) -> Value {
    json!({"exitCode":3,"checks":[{"code":"COULD_NOT_BEGIN","result":"could not judge","detail":error,"where":round.place(None, None)}],"findings":[]})
}

/// The two visible top-level shell windows titled `UtaiEditor` from the desktop's window list, main's first. The
/// driver's handles (decimal UI Automation `NativeWindowHandle` values of the windows whose `window` reading names
/// main and w2) tell them apart; only the low 32 bits of a window handle are significant.
pub fn top_level(
    windows: &[crate::desktop::Window],
    handles: &[isize],
    shell: u32,
    main: &str,
    w2: &str,
) -> Result<[isize; 2], String> {
    if windows.len() != handles.len() {
        return Err(format!(
            "the hidden desktop's window list has {} windows but {} handles",
            windows.len(),
            handles.len()
        ));
    }
    let listed: Vec<isize> = windows
        .iter()
        .zip(handles)
        .filter(|(window, _)| window.pid == shell && window.visible && window.title == "UtaiEditor")
        .map(|(_, handle)| *handle)
        .collect();
    if listed.len() != 2 {
        return Err(format!(
            "the hidden desktop lists {} visible shell windows titled UtaiEditor, not two",
            listed.len()
        ));
    }
    let find = |text: &str| {
        let number = text.parse::<i64>().ok()?;
        listed
            .iter()
            .copied()
            .find(|handle| *handle as u32 == number as u32)
    };
    match (find(main), find(w2)) {
        (Some(main), Some(w2)) if main != w2 => Ok([main, w2]),
        _ => Err("the listed shell windows are not the driver's main and w2 windows".into()),
    }
}

/// The case: four rounds, each with its own start, below the case folder `stacked.<run8>` of ROOT.
pub fn run(
    root: &Path,
    stand_in: &Path,
    layout: &Layout,
) -> utai_harness::Result<crate::application::Outcome> {
    use std::{fs, io::Write};
    use utai_harness::Deadline;
    let wait = Deadline::after("stacked case", "case folder", Duration::from_secs(10));
    let root =
        fs::canonicalize(root).map_err(|error| wait.os("GetFullPathNameW stacked root", error))?;
    let helper =
        fs::canonicalize(stand_in).map_err(|error| wait.os("GetFullPathNameW stand-in", error))?;
    if helper.starts_with(&root) {
        return Err(wait.fail("stand-in-core must be outside ROOT because its own start handle owns it outside the app job"));
    }
    let id =
        utai_ipc::RunId::generate().map_err(|error| wait.os("BCryptGenRandom case id", error))?;
    let folder = root.join(format!("stacked.{}", utai_harness::logs::run8(&id)));
    fs::create_dir(&folder)
        .map_err(|error| wait.os("CreateDirectoryW stacked case folder", error))?;
    let mut records = Vec::new();
    let mut checks = Vec::new();
    let mut findings = Vec::new();
    let mut not_asked = Vec::<Value>::new();
    let mut exits = Vec::new();
    let mut stopped: Option<String> = None;
    let mut root_empty = true;
    for round in ROUNDS {
        let mut record = json!({"round":round.number,"order":[round.first,round.second()],"askedWaitMs":round.wait_ms});
        let result = if let Some(reason) = &stopped {
            skipped(round, reason)
        } else {
            match run_round(&root, &helper, layout, round) {
                Ok(outcome) => {
                    record["media"] = json!(
                        outcome
                            .media
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                    );
                    if !outcome.root_empty {
                        root_empty = false;
                        stopped = Some(format!(
                            "app root was not empty after round {}",
                            round.number
                        ));
                    }
                    outcome.result
                }
                Err(error) => {
                    stopped = Some(format!("round {} could not begin", round.number));
                    not_begun(round, &error.to_string())
                }
            }
        };
        exits.push(result["exitCode"].as_u64().map_or(4, |code| code as u8));
        for key in [
            "exitCode",
            "loggedOrder",
            "loggedGapMs",
            "ends",
            "placement",
            "placementBeforeEnds",
            "before",
            "windows",
            "checks",
            "findings",
            "notAsked",
        ] {
            if let Some(value) = result.get(key) {
                record[key] = value.clone();
            }
        }
        checks.extend(result["checks"].as_array().into_iter().flatten().cloned());
        findings.extend(
            result["findings"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|finding| json!({"code":finding["code"],"detail":format!("{}: {}",round.label(),finding["detail"].as_str().unwrap_or(""))})),
        );
        for item in result["notAsked"].as_array().into_iter().flatten() {
            if !not_asked.contains(item) {
                not_asked.push(item.clone());
            }
        }
        records.push(record);
    }
    let exit_code = case_exit(&exits);
    let mut result = json!({"case":"stacked-reload","exitCode":exit_code,"rounds":records,"checks":checks,"findings":findings,"notAsked":not_asked});
    crate::app_judge::record_shell(&mut result, layout.description.name);
    let mut file = fs::File::create_new(folder.join("case.json"))
        .map_err(|error| wait.os("CreateFileW stacked case result", error))?;
    file.write_all(
        serde_json::to_string_pretty(&result)
            .map_err(|_| wait.fail("encode stacked case result"))?
            .as_bytes(),
    )
    .map_err(|error| wait.os("WriteFile stacked case result", error))?;
    Ok(crate::application::Outcome {
        exit_code,
        result,
        media: folder,
        root_empty,
    })
}

/// The processes that a scan of the root must account for.
fn required_programs(layout: &Layout) -> Vec<crate::processes::Required> {
    let mut required = vec![crate::processes::Required {
        name: "UtaiEditor.exe".into(),
        minimum: 1,
    }];
    required.extend(crate::application::shell_required(&layout.description));
    required
}

/// The root scan after a round, which decides whether the remaining rounds can run.
fn scan_root(root: &Path, layout: &Layout) -> utai_harness::Result<Vec<crate::processes::Process>> {
    let wait = utai_harness::Deadline::after(
        "stacked root scan",
        "no app process remains",
        Duration::from_secs(10),
    );
    let root_text = root
        .to_str()
        .ok_or_else(|| wait.fail("UTF-8 app root required"))?;
    crate::processes::scan_until_empty(root_text, root_text, &required_programs(layout), &wait)
        .map_err(|error| wait.fail(error.to_string()))
}

/// One round; an error means that it could not begin. A failure after the start is the round's finding.
fn run_round(
    root: &Path,
    helper: &Path,
    layout: &Layout,
    round: Round,
) -> utai_harness::Result<crate::application::Outcome> {
    let mut finished = false;
    let mut outcome = crate::held::keep_evidence(
        root,
        layout,
        ("stacked", "stacked round"),
        json!({"case":"stacked-reload","round":round.number,"order":[round.first,round.second()],"askedWaitMs":round.wait_ms}),
        |started, media| {
            let outcome = round_inner(root, helper, layout, round, started, media);
            finished = outcome.is_ok();
            outcome
        },
    )?;
    if !finished {
        // The kept evidence of a round that ended early holds one process snapshot, taken while the app's processes
        // may still be ending: only the full root scan decides whether the remaining rounds can run.
        outcome.root_empty = scan_root(root, layout).is_ok_and(|remaining| remaining.is_empty());
    }
    Ok(outcome)
}

fn round_inner(
    root: &Path,
    helper: &Path,
    layout: &Layout,
    round: Round,
    did_start: &mut bool,
    media_out: &mut Option<PathBuf>,
) -> utai_harness::Result<crate::application::Outcome> {
    use crate::{
        app_judge,
        application::{Page, RealPage, retain, shell_members},
        desktop::{self, Desktop},
        engine, page_links,
        processes::{self, Identity},
    };
    use std::{
        fs,
        io::Write,
        time::{SystemTime, UNIX_EPOCH},
    };
    use utai_harness::{
        Deadline,
        client::Client,
        end::{self, ManagedProcess},
        finding::Finding,
        members::HeldMembers,
        plan::Program,
        process::{PreparedStart, command_line, filtered_environment},
        run::{PreparedRun, RunFolder},
    };
    use utai_ipc::pipe::PipeSuffix;
    let overall = Deadline::after(
        "stacked round",
        "both windows readable after close renderer losses",
        Duration::from_secs(240),
    );
    let started = Instant::now();
    let root_text = root
        .to_str()
        .ok_or_else(|| overall.fail("UTF-8 app root required"))?;
    let folder = RunFolder::assembled(root, &overall)?;
    let media = folder.media.clone();
    *media_out = Some(media.clone());
    let run = folder.run.as_str().to_string();
    let description = &layout.description;
    let engine = description
        .engine
        .as_ref()
        .ok_or_else(|| overall.fail("shell engine missing"))?;
    let required = required_programs(layout);
    for process in processes::snapshot().map_err(|error| overall.fail(error.to_string()))? {
        if process.image.as_ref().is_ok_and(|image| {
            processes::relative(image, root_text, root_text)
                .ok()
                .flatten()
                .is_some()
        }) {
            return Err(overall.fail("app root contains a live process before the stacked round"));
        }
    }
    let mut desktop = Desktop::create(&run).map_err(|error| overall.fail(error.to_string()))?;
    let mut shell = Program::new(layout.exe_path(root), "shell", "shell");
    shell.args = layout.args.clone();
    shell.stdout = layout.stdout;
    shell.connects = false;
    shell.start_event = "shell.policies".into();
    shell.ready_event = Some("window.opened".into());
    let prepared = PreparedRun::new(
        folder,
        &root.join("UtaiEditor.exe"),
        vec![shell],
        true,
        overall.clone(),
    )?;
    let mut app = prepared.start_with(|start| {
        Ok(crate::launch::prepared(start, Some(&desktop.hidden_name), &overall)?.process)
    })?;
    *did_start = true;
    let mut page = RealPage::default();
    let mut guardian = None::<Client>;
    let mut helpers = Vec::<ManagedProcess>::new();
    let mut held_sets = Vec::new();
    let mut findings = Vec::new();
    let mut evidence = Evidence::default();
    let mut shell_pid = 0;
    let mut shell_start = 0;
    let mut main_handle = None::<String>;
    let mut types = Vec::new();
    let mut ends = Value::Null;
    // The windows whose renderer the round tried to end.
    let mut attempted = Vec::<&str>::new();
    let now_ms = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |value| value.as_millis() as i64)
    };
    let mut ending = now_ms();
    let observed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
        || -> utai_harness::Result<()> {
            // Step 1: the start of the held cases, with w2 opened through main's control.
            let guardian = guardian.insert(Client::connect(
                &app.folder.run,
                PipeSuffix::Guardian,
                "guardian",
                &overall,
            )?);
            let starts = app.logs("guardian", &overall)?;
            let fields = &starts
                .iter()
                .find(|line| {
                    line.value["evt"] == "proc.started" && line.value["f"]["instance"] == "shell"
                })
                .ok_or_else(|| overall.fail("shell start identity missing"))?
                .value["f"];
            shell_pid = fields["pid"]
                .as_u64()
                .and_then(|value| u32::try_from(value).ok())
                .ok_or_else(|| overall.fail("shell pid missing"))?;
            shell_start = fields["processStartTime"]
                .as_str()
                .and_then(|value| value.parse().ok())
                .ok_or_else(|| overall.fail("shell creation time missing"))?;
            app.wait_event(
                "shell",
                "core.unreachable",
                |_| true,
                &overall.capped(
                    "initial core absence",
                    "core.unreachable",
                    Duration::from_secs(10),
                ),
            )?;
            let args = vec!["--run-id".into(), run.clone().into()];
            let start = PreparedStart {
                program: helper.to_path_buf(),
                command_line: command_line(helper.as_os_str(), &args),
                args,
                environment: filtered_environment(std::env::vars_os(), false),
                current_dir: root.to_path_buf(),
                stdout: fs::File::create_new(media.join("stand-in.1.stdout.log"))
                    .map_err(|error| overall.os("CreateFileW stand-in stdout", error))?,
                stderr: fs::File::create_new(media.join("stand-in.1.stderr.log"))
                    .map_err(|error| overall.os("CreateFileW stand-in stderr", error))?,
            };
            let process =
                crate::launch::prepared(start, Some(&desktop.hidden_name), &overall)?.process;
            helpers.push(ManagedProcess::watch(process, &overall)?);
            app.wait_event(
                "shell",
                "core.connected",
                |line| line["f"]["generation"] == 1,
                &overall,
            )?;
            let first = page
                .attach(&media, shell_pid, Some(&desktop.hidden_name), &overall)?
                .first()
                .ok_or_else(|| overall.fail("main handle missing"))?
                .clone();
            crate::held::clock(
                &mut page,
                &first,
                &overall.capped(
                    "main before w2",
                    "measured page clock",
                    Duration::from_secs(30),
                ),
            )?;
            page.press(&first, "open-window", guardian, &overall)?;
            app.wait_event(
                "shell",
                "window.opened",
                |line| line["f"]["window"] == "w2",
                &overall,
            )?;
            // Each handle's own `window` reading tells main's from w2's.
            let (mut main, mut w2) = (None, None);
            for handle in page.windows(shell_pid, 2, &overall)? {
                let window = readings::window(&page.read(&handle, "window", &overall)?)
                    .map_err(|error| overall.fail(error.to_string()))?;
                match window.id.as_str() {
                    "main" => main = Some(handle),
                    "w2" => w2 = Some(handle),
                    _ => {}
                }
            }
            let main = main.ok_or_else(|| overall.fail("main handle missing"))?;
            let w2 = w2.ok_or_else(|| overall.fail("w2 handle missing"))?;
            main_handle = Some(main.clone());
            crate::held::clock(
                &mut page,
                &w2,
                &overall.capped("w2 ready", "measured page clock", Duration::from_secs(30)),
            )?;
            // Step 2: w2 exactly over main, by a short-lived thread on the hidden desktop.
            let listed = desktop
                .enumerate()
                .map_err(|error| overall.fail(error.to_string()))?
                .into_iter()
                .find(|enumeration| enumeration.desktop == desktop.hidden_name)
                .ok_or_else(|| overall.fail("hidden desktop window list missing"))?;
            let tops = match top_level(&listed.windows, &listed.handles, shell_pid, &main, &w2) {
                Ok(tops) => tops,
                Err(problem) => {
                    evidence.placed = Some(Err(problem));
                    return Ok(());
                }
            };
            let placement =
                desktop::place(&desktop.hidden_name, tops[0], tops[1], true, PLACE_LIMIT);
            let holds = placement.problem().is_none();
            evidence.placed = Some(Ok(placement));
            if !holds {
                return Ok(());
            }
            // Step 3: both windows read before the ends.
            let windows = [("w2", w2.as_str()), ("main", main.as_str())];
            let margin = page.answer_margin();
            let mut read = |handle: &str, control: &str| {
                read_in_time(&overall, margin, || {
                    let result = page.request_read(handle, control, READ_LIMIT, &overall);
                    Reply::of(result, page.lost())
                })
            };
            let reads = read_windows(&windows, &[], READ_WINDOW, &mut read);
            evidence.before = reads.windows;
            if let Some(error) = reads.error {
                return Err(error);
            }
            if evidence
                .before
                .iter()
                .any(|window| window.reading != Reading::Read)
            {
                return Ok(());
            }
            // Step 4: exactly two renderers; the older is main's, the newer w2's.
            held_sets.push(HeldMembers::capture(
                guardian,
                &shell_members(description, engine.floor),
                &overall,
            )?);
            let before = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
            let after = processes::snapshot().map_err(|error| overall.fail(error.to_string()))?;
            let shell = Identity {
                pid: shell_pid,
                start: shell_start,
            };
            let lists = processes::lists(&before, &after, root_text, root_text, shell, &required)
                .map_err(|error| overall.fail(error.to_string()))?;
            let mut renderers = Vec::new();
            for process in lists
                .tree
                .iter()
                .filter(|process| process.name.eq_ignore_ascii_case(engine.image))
            {
                let identity = process
                    .start
                    .map_err(|error| format!("{} OS {}", error.call, error.number));
                let kind = identity.clone().and_then(|start| {
                    engine::process_type(process.pid, start).map_err(|error| error.to_string())
                });
                match (identity, kind) {
                    (Ok(start), Ok(kind)) => {
                        types
                            .push(json!({"pid":process.pid,"start":start.to_string(),"type":kind}));
                        if kind.as_deref() == Some("renderer") {
                            renderers.push(Identity {
                                pid: process.pid,
                                start,
                            });
                        }
                    }
                    (Err(error), _) | (_, Err(error)) => {
                        evidence.renderers = Some(Err(error));
                        return Ok(());
                    }
                }
            }
            evidence.renderers = Some(Ok(renderers.len()));
            if renderers.len() != 2 {
                return Ok(());
            }
            renderers.sort_by_key(|identity| identity.start);
            let order = if round.first == "main" {
                [renderers[0], renderers[1]]
            } else {
                [renderers[1], renderers[0]]
            };
            let baseline = renderer_losses(&app.logs("shell", &overall)?).len();
            let rechecked =
                desktop::place(&desktop.hidden_name, tops[0], tops[1], false, PLACE_LIMIT);
            let holds = rechecked.problem().is_none();
            evidence.rechecked = Some(rechecked);
            if !holds {
                return Ok(());
            }
            // Each end is recorded before its call, because a call that returns an error may still have ended the
            // renderer, and the time its call returned is added after it.
            let calls = Instant::now();
            let since = || calls.elapsed().as_secs_f64() * 1000.0;
            let identity = |window: &str, renderer: Identity| json!({"window":window,"pid":renderer.pid,"start":renderer.start.to_string()});
            attempted.push(round.first);
            ends = json!({"first":identity(round.first, order[0])});
            end::by_guardian(
                guardian,
                order[0].pid,
                &order[0].start.to_string(),
                Some(1),
                &overall,
            )?;
            ends["firstCallReturnedMs"] = json!(since());
            if round.wait_ms > 0 {
                std::thread::sleep(Duration::from_millis(round.wait_ms));
            }
            attempted.push(round.second());
            ends["second"] = identity(round.second(), order[1]);
            ends["secondCallMs"] = json!(since());
            end::by_guardian(
                guardian,
                order[1].pid,
                &order[1].start.to_string(),
                Some(1),
                &overall,
            )?;
            ends["secondCallReturnedMs"] = json!(since());
            // Step 5: one new loss line per window.
            let loss_wait = overall.capped(
                "stacked losses",
                "one new shell.rendererGone line per window",
                LOSS_WAIT,
            );
            let lines = loop {
                let lines = new_losses(&app.logs("shell", &overall)?, baseline);
                let both = ["main", "w2"]
                    .iter()
                    .all(|id| lines.iter().any(|line| line.value["f"]["windowId"] == *id));
                if both || loss_wait.remaining().is_zero() {
                    break lines;
                }
                let _ = loss_wait.pause();
            };
            evidence.losses = Some(lines);
            // Step 6: w2, which is not covered, first, so that a lost driver costs the covered window's result only. A
            // window's clock must differ from the one it showed before the ends.
            let reads = read_windows(&windows, &evidence.before, READ_WINDOW, &mut read);
            evidence.reads = reads.windows;
            if let Some(error) = reads.error {
                return Err(error);
            }
            Ok(())
        },
    ));
    match observed {
        Ok(Ok(())) => {}
        Ok(Err(error)) => findings.push(Finding::new("STEP_FAILED", error.to_string())),
        Err(_) => findings.push(Finding::new("STEP_PANIC", "stacked round panicked")),
    }
    let stacked = judge(round, &evidence);
    // A failed or unjudged round: ending it adds no finding of its own.
    let mut quiet =
        !findings.is_empty() || stacked.iter().any(|check| check.status != Status::Pass);
    let pre_end = match processes::snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => {
            // A failed snapshot is the round's failure, as a failed close: the forced end adds no finding after it.
            if !quiet {
                findings.push(Finding::new("STEP_FAILED", error.to_string()));
            }
            quiet = true;
            Vec::new()
        }
    };
    let mut completed = false;
    // Step 7: close main through the driver while it answers; otherwise the cleanup ends the guardian through its
    // handle.
    if page.answers()
        && let (Some(main), Some(guardian)) = (&main_handle, guardian.as_mut())
    {
        let closed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || -> utai_harness::Result<()> {
                ending = now_ms();
                page.close(
                    main,
                    Identity {
                        pid: shell_pid,
                        start: shell_start,
                    },
                    guardian,
                    &overall,
                )?;
                let exit = overall.capped(
                    "stacked end",
                    "shell exit zero after main close",
                    Duration::from_secs(30),
                );
                app.wait_event(
                    "guardian",
                    "proc.ended",
                    |line| {
                        line["f"]["pid"].as_u64() == Some(u64::from(shell_pid))
                            && line["f"]["exitCode"] == "0x00000000"
                    },
                    &exit,
                )?;
                if app.guardian.process().wait(&exit)? != 0 {
                    return Err(exit.fail("guardian did not exit zero after shell close"));
                }
                completed = true;
                Ok(())
            },
        ));
        // A close that failed is the round's failure: the forced end that follows adds no finding of its own.
        let failure = match closed {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(Finding::new("STEP_FAILED", error.to_string())),
            Err(_) => Some(Finding::new("STEP_PANIC", "stacked end panicked")),
        };
        if let Some(failure) = failure {
            if !quiet {
                findings.push(failure);
            }
            quiet = true;
        }
    }
    let cleanup = Deadline::after(
        "stacked cleanup",
        "owned processes and evidence",
        Duration::from_secs(20),
    );
    // From here on an error is a finding of the round under the code of its step, next to the judged checks, and the
    // steps that do not need the failed one still run. The forced end (the guardian's status and its end through its
    // handle, the stand-in's end and the driver's finish) adds no finding after a failed or unjudged round.
    let forced = |result: utai_harness::Result<()>, code: &str, findings: &mut Vec<Finding>| {
        if let Err(error) = result
            && !quiet
        {
            findings.push(Finding::new(code, error.to_string()));
        }
    };
    let running = match app.guardian.process().exit_code(&cleanup) {
        Ok(code) => code.is_none(),
        Err(error) => {
            forced(Err(error), "GUARDIAN_STATUS", &mut findings);
            true
        }
    };
    if running {
        ending = now_ms();
        forced(app.end(&cleanup).map(|_| ()), "GUARDIAN_END", &mut findings);
    }
    // A driver that is already lost was reported by the step that lost it.
    let lost = page.lost();
    let finished = page.finish(&cleanup);
    if !lost {
        forced(finished, "DRIVER_END", &mut findings);
    }
    for helper in &helpers {
        forced(
            end::through_handle(helper.process(), 0, &cleanup).map(|_| ()),
            "STAND_IN_END",
            &mut findings,
        );
    }
    for held in &held_sets {
        if let Some(survivors) = retain(
            held.wait_ended(&HeldMembers::after_guardian_deadline(&cleanup)),
            "MEMBER_WAIT",
            &mut findings,
        ) {
            findings.extend(utai_harness::smoke::survivor_findings(
                &survivors
                    .iter()
                    .map(|member| member.identity())
                    .collect::<Vec<_>>(),
            ));
        }
    }
    let scanned = retain(scan_root(root, layout), "PROCESS_SCAN", &mut findings);
    let guardian_start = retain(
        app.guardian
            .process()
            .creation_time(&cleanup)
            .and_then(|value| {
                value
                    .parse::<u64>()
                    .map_err(|_| cleanup.fail("guardian identity invalid"))
            }),
        "PROCESS_IDENTITY",
        &mut findings,
    );
    let mut checks = stacked;
    // The ends are judged only with the root scan and the guardian's identity; without one, its finding stands.
    if let (Some(remaining), Some(start)) = (&scanned, guardian_start) {
        let request = processes::Request {
            root: root_text,
            base: root_text,
            guardian: Identity {
                pid: app.guardian.process().pid,
                start,
            },
            shell: Identity {
                pid: shell_pid,
                start: shell_start,
            },
            required: &required,
            engine: engine.image,
            engine_minimum: 0,
        };
        if let Some(check) = retain(
            processes::judge_end(&pre_end, remaining, &request)
                .map_err(|error| cleanup.fail(error.to_string())),
            "PROCESS_END_JUDGEMENT",
            &mut findings,
        ) {
            checks.push(check);
        }
    }
    let lines = retain(app.all_logs(&cleanup), "FINAL_LOGS", &mut findings);
    if let Some(audit) = retain(
        crate::held::shell_only_audit(root, &app, &cleanup),
        "LOG_AUDIT",
        &mut findings,
    ) {
        findings.extend(audit);
    }
    let mut versions = Vec::new();
    if let Some(lines) = &lines {
        // This round's own losses are no unexpected events.
        let filtered = without_own_losses(lines, &attempted);
        findings.extend(app_judge::events(&filtered, ending));
        let (pins, pinned) =
            app_judge::engine_checks(lines, root_text, env!("CARGO_PKG_VERSION"), &engine.pins);
        checks.extend(pins);
        versions = pinned;
    }
    let mut sizes = Vec::new();
    let mut link_rows = Vec::new();
    let mut page_records = Vec::new();
    let mut not_asked = vec![
        "core and audio logs: shell-only plan",
        "test client to core: stand-in serves shell only",
        "sound: no audio process",
        "byte budget: no tap",
        "process containment: judged by the held cases",
    ];
    let both_lost = evidence.losses.as_ref().is_some_and(|lines| {
        let (order, _) = logged(lines);
        ["main", "w2"]
            .iter()
            .all(|id| order.iter().any(|logged| logged == id))
    });
    if let Some(lines) = lines.as_deref().filter(|_| completed && both_lost) {
        let judged = retain(
            crate::held::stand_in_verdict(
                lines,
                &helpers,
                crate::held::StandInExpected {
                    first_helper: &["session.hello"],
                    later_helpers: &["session.hello"],
                    guardian: &["session.hello", "diag.jobMembers", "diag.kill"],
                    pages: vec![
                        page_links::PageExpected::new(
                            "main",
                            1,
                            1,
                            &["shell.qpcSync", "shell.openWindow"],
                        ),
                        page_links::PageExpected::new("main", 1, 2, &["shell.qpcSync"]),
                        page_links::PageExpected::new("w2", 1, 1, &["shell.qpcSync"]),
                        page_links::PageExpected::new("w2", 1, 2, &["shell.qpcSync"]),
                    ],
                    unexpected_peer: (
                        "LINK_UNEXPECTED_PEER",
                        "shell counts name no owned stand-in identity",
                    ),
                },
                held_sets
                    .iter()
                    .map(|held| held.members.len())
                    .max()
                    .unwrap_or(0) as u64,
                &cleanup,
            ),
            "LINK_JUDGEMENT",
            &mut findings,
        );
        if let Some(judged) = judged {
            sizes = judged.sizes;
            link_rows = judged.links;
            page_records = judged.pages;
            findings.extend(judged.findings);
        }
    } else {
        not_asked.push(if !completed {
            "final link/page verdict: the round did not end through main's close"
        } else if evidence.losses.is_none() {
            "final link/page verdict: the round stopped before it waited for renderer losses"
        } else if !both_lost {
            "final link/page verdict: the two renderer losses were not both logged"
        } else {
            "final link/page verdict: the final logs could not be read"
        });
    }
    // The desktop is closed before result.json is written, so that the file holds a failure to close it.
    retain(
        desktop
            .close()
            .map_err(|error| cleanup.fail(error.to_string())),
        "DESKTOP_CLOSE",
        &mut findings,
    );
    findings.extend(
        checks
            .iter()
            .filter(|check| check.status == Status::Finding)
            .map(|check| Finding::new(check.code, &check.detail)),
    );
    let mut exit_code = if findings.is_empty() {
        round_exit(&checks)
    } else {
        1
    };
    let (order, gap) = evidence
        .losses
        .as_deref()
        .map_or((Vec::new(), None), logged);
    let placement = |placed: &Option<Result<Placement, String>>| match placed {
        None => Value::Null,
        Some(Ok(placement)) => placement.json(),
        Some(Err(problem)) => json!({"holds":false,"problem":problem}),
    };
    let checks_json = checks
        .iter()
        .map(|check| check_json(round, check))
        .collect::<Vec<_>>();
    let root_empty = scanned.as_ref().is_some_and(Vec::is_empty);
    let remaining = scanned.unwrap_or_default();
    let mut result = json!({"runId":run,"case":"stacked-reload","round":round.number,"order":[round.first,round.second()],"askedWaitMs":round.wait_ms,"exitCode":exit_code,"checks":checks_json,"findings":findings.iter().map(|finding|finding.json()).collect::<Vec<_>>(),"notAsked":not_asked,"placement":placement(&evidence.placed),"placementBeforeEnds":evidence.rechecked.as_ref().map(Placement::json),"before":evidence.before.iter().map(WindowResult::json).collect::<Vec<_>>(),"renderers":evidence.renderers.as_ref().map(|count|match count{Ok(count)=>json!(count),Err(error)=>json!({"error":error})}),"ends":ends,"loggedOrder":order,"loggedGapMs":gap,"windows":evidence.reads.iter().map(WindowResult::json).collect::<Vec<_>>(),"seconds":{"round":started.elapsed().as_secs_f64()},"sizes":sizes,"links":link_rows,"pages":page_records,"pinVersions":versions,"processTypes":types,"survivors":remaining.iter().map(|process|json!({"pid":process.pid,"start":process.start.ok().map(|value|value.to_string())})).collect::<Vec<_>>()});
    app_judge::record_shell(&mut result, description.name);
    let write = |result: &Value| -> utai_harness::Result<()> {
        let mut file = fs::File::create_new(media.join("result.json"))
            .map_err(|error| cleanup.os("CreateFileW stacked result", error))?;
        file.write_all(
            serde_json::to_string_pretty(result)
                .map_err(|_| cleanup.fail("encode stacked result"))?
                .as_bytes(),
        )
        .map_err(|error| cleanup.os("WriteFile stacked result", error))
    };
    if let Err(error) = write(&result) {
        // The round's own result keeps the failure; the file gets one more try.
        findings.push(Finding::new("RESULT_WRITE", error.to_string()));
        exit_code = 1;
        result["exitCode"] = json!(exit_code);
        result["findings"] = json!(findings.iter().map(Finding::json).collect::<Vec<_>>());
        let _ = fs::write(media.join("result.json"), result.to_string());
    }
    Ok(crate::application::Outcome {
        exit_code,
        result,
        media,
        root_empty,
    })
}
