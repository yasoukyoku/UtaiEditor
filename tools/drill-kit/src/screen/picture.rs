// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether a window of shell B turns black when it changes its size or its state, or when another one opens (ADR-0015
//! item 11 gate 7). It sees what the window manager of Windows composes, not what the screen shows.
use crate::{
    End, Failure, Verdict,
    capture::{Capture, Reader},
    display::{self, Card},
    facts::Fact,
    frames::{self, Insets, Look, Rect, Sample, Size, sample},
    guard, named,
    page::{self, Build, MayShow},
    window::pump,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    ptr,
    time::{Duration, Instant},
};
use utai_drill_kit::{
    Check, Status,
    app_case::{Case, Running},
    application::Page as _,
    leave::{self, Leave},
    shell_layout::ShellKind,
};
use utai_harness::logs::Line;
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::{
                ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
                MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
                MonitorFromWindow,
            },
        },
        System::Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        },
        UI::{
            HiDpi::GetDpiForWindow,
            WindowsAndMessaging::{
                GetClientRect, GetWindowRect, IsIconic, IsWindow, IsZoomed, SW_MAXIMIZE,
                SW_MINIMIZE, SW_RESTORE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER,
                SetWindowPos, ShowWindowAsync,
            },
        },
    },
    core::BOOL,
};

/// How many rounds the gate asks for.
const ROUNDS: u32 = 50;
/// The window gets this many sizes within a second, and at least this size, in pixels of a screen without a scale.
const SIZES: usize = 10;
const SMALLEST: usize = SIZES / 2 - 1;
const LEAST: Size = Size {
    width: 800,
    height: 600,
};
/// The pause between two samples.
const SAMPLE: Duration = Duration::from_millis(100);
/// The time after a step in which Windows moves the window, and in which nothing is judged.
const SETTLE: Duration = Duration::from_millis(500);
/// How many samples follow each step, and each ground of a control.
const SAMPLES: usize = 10;
const CONTROL: usize = 20;
/// How long the window stays small.
const SMALL: Duration = Duration::from_secs(1);
/// The time that the application has for a step, and for the page of a new window.
const ANSWER: Duration = Duration::from_secs(10);
/// How many pictures of black windows are kept.
const PICTURES: usize = 5;

#[derive(Debug, PartialEq, Eq)]
pub struct Order {
    root: PathBuf,
    card: Card,
    rounds: u32,
    /// The name of the test machine for a rehearsal, and otherwise the day of the user's leave.
    right: String,
    /// Runs in spite of a refusal, and never judges.
    rehearsal: bool,
}
impl Order {
    pub fn parse(arguments: &[&str]) -> Option<Self> {
        let (flags, values): (Vec<_>, Vec<_>) =
            arguments.iter().partition(|name| **name == "--rehearsal");
        let (right, rehearsal) = match flags.len() {
            0 => (leave::ARGUMENT, false),
            1 => ("--machine", true),
            _ => return None,
        };
        let names = [right, "--app-root", "--card", "--rounds"];
        let [right, root, card, rounds] = named(&values, names)?;
        let rounds = rounds.parse().ok()?;
        (1..=ROUNDS).contains(&rounds).then_some(Self {
            root: root.into(),
            card: Card::parse(card)?,
            rounds,
            right: right.into(),
            rehearsal,
        })
    }
    /// Shows what the machine is. The reason of a refusal does not count in a rehearsal.
    fn accept(&self, facts: &[Fact], print: &mut dyn FnMut(Value)) -> Result<(), String> {
        for fact in facts {
            print(fact.line());
        }
        match display::refusal(facts) {
            Some(reason) if !self.rehearsal => Err(reason),
            _ => Ok(()),
        }
    }
}

/// What the page of the main window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ground {
    /// The colours of the theme, drawn anew all the time.
    Normal,
    Black,
    /// The normal one, but it stands still.
    Frozen,
}
impl Ground {
    /// What the page says that it shows. The button for it has the same name.
    fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Black => "black",
            Self::Frozen => "frozen",
        }
    }
    /// Whether the samples of this ground are what they must be, so that a verdict means something.
    fn holds(self, tally: &Tally) -> bool {
        match self {
            // Nor may the window be empty all the time. A few pictures can be late.
            Self::Normal => tally.black == 0 && tally.good * 10 >= CONTROL * 9,
            Self::Black => tally.black == CONTROL,
            Self::Frozen => tally.stale == CONTROL,
        }
    }
}

/// What happens to the windows in a round, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The size of this number.
    Size(usize),
    Maximise,
    Unmaximise,
    Minimise,
    Show,
    ToOtherScreen,
    Back,
    OpenAnother,
    CloseIt,
}

/// One look at one window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shot {
    sample: Sample,
    /// The picture has another size than the window.
    other_size: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    black: usize,
    stale: usize,
    blank: usize,
    good: usize,
    other_size: usize,
}
impl Tally {
    fn add(&mut self, shots: &[Shot]) {
        for shot in shots {
            *match shot.sample {
                Sample::Black => &mut self.black,
                Sample::Stale => &mut self.stale,
                Sample::Blank => &mut self.blank,
                Sample::Good => &mut self.good,
            } += 1;
            self.other_size += usize::from(shot.other_size);
        }
    }
    fn all(&self) -> usize {
        self.black + self.stale + self.blank + self.good
    }
    fn line(&self) -> Value {
        json!({
            "black": self.black, "stale": self.stale, "blank": self.blank, "good": self.good,
            "otherSize": self.other_size,
        })
    }
}

/// What the run showed, as far as it came.
#[derive(Debug, Default)]
struct Seen {
    controls: Vec<(Ground, Tally)>,
    /// The samples between the sizes, and those of windows that had time to settle.
    moving: Tally,
    settled: Tally,
    /// Where the first black window was.
    first_black: Option<String>,
    rounds: u32,
    /// In how many rounds the window got as small as it was told to.
    small: u32,
    stop: Option<Stop>,
    /// The longest time that one look at all windows took.
    slowest: Duration,
}

/// Why the rounds ended early.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stop {
    /// The screen is no longer one that may be judged.
    Refused(String),
    Failed(String),
}
impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure.to_string())
    }
}
impl From<utai_harness::Error> for Stop {
    fn from(error: utai_harness::Error) -> Self {
        Self::Failed(error.to_string())
    }
}
impl Stop {
    fn reason(&self) -> &str {
        match self {
            Self::Refused(reason) | Self::Failed(reason) => reason,
        }
    }
}

/// The windows of the application, and the made-up ones of the tests.
trait Stage {
    /// Asks the machine again. In a rehearsal the answer never stops the run.
    fn ask(&mut self) -> Result<(), Stop>;
    fn has_other_screen(&self) -> bool;
    fn show(&mut self, ground: Ground) -> Result<(), Stop>;
    /// Returns when the window is what the step makes of it, but does not wait for a size: they follow each other quickly.
    fn act(&mut self, step: Step) -> Result<(), Stop>;
    /// Whether the window has the smallest of the sizes now.
    fn is_small(&self) -> bool;
    /// Whether pictures are taken from now on, of every window.
    fn capture(&mut self, on: bool) -> Result<(), Stop>;
    fn rest(&mut self, time: Duration) -> Result<(), Stop>;
    /// Looks at every window of which pictures are taken.
    fn look(&mut self) -> Result<Vec<Shot>, Stop>;
}

pub fn run(order: Order, print: &mut dyn FnMut(Value)) -> End {
    match prepare(&order, print) {
        Ok((right, layout)) => {
            let root = order.root.clone();
            let mut picture = Picture {
                order,
                print,
                seen: Seen::default(),
            };
            let ended = page::run_shown(&*right, &mut picture, &root, &layout);
            let end = page::end(ended, picture.print);
            last(end, &picture.order, &picture.seen)
        }
        Err(reason) => (Verdict::CouldNotBegin, reason),
    }
}

/// Everything that is asked before the application starts. Its window comes up on the first screen.
fn prepare(
    order: &Order,
    print: &mut dyn FnMut(Value),
) -> Result<(Box<dyn MayShow>, utai_drill_kit::shell_layout::Layout), String> {
    let right: Box<dyn MayShow> = if order.rehearsal {
        Box::new(guard::permit(&order.right).map_err(|refusal| refusal.reason())?)
    } else {
        Box::new(Leave::given(&order.right)?)
    };
    let layout = page::layout(&order.root, ShellKind::Electron, Build::Gates)?;
    // SAFETY: Plain query.
    let first = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
    let facts = display::judge(&display::see(first, None), order.card);
    order.accept(&facts, print)?;
    // The screen stays on while this thread lives. No setting of the user changes.
    // SAFETY: Takes flags only.
    unsafe {
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }
    Ok((right, layout))
}

/// How the run ends, after the verdict on its result.
fn last((verdict, reason): End, order: &Order, seen: &Seen) -> End {
    if order.rehearsal {
        let reason = format!("a rehearsal judges nothing; it ended with {verdict:?}: {reason}");
        return (Verdict::CouldNotJudge, reason);
    }
    // A black window before that counts all the same.
    match &seen.stop {
        Some(Stop::Refused(why)) if verdict == Verdict::CouldNotJudge => {
            (Verdict::CouldNotBegin, why.clone())
        }
        _ => (verdict, reason),
    }
}

struct Picture<'a> {
    order: Order,
    print: &'a mut dyn FnMut(Value),
    seen: Seen,
}
impl Case for Picture<'_> {
    const NAME: &'static str = "picture";
    /// A round takes about twenty seconds. The start and the controls have three minutes.
    fn limit(&self) -> Duration {
        Duration::from_secs(180) + Duration::from_secs(45) * self.order.rounds
    }
    fn steps(&mut self, running: &mut Running) -> utai_harness::Result<()> {
        let seen = &mut self.seen;
        let ended = Windows::new(running, &self.order, self.print).and_then(|mut windows| {
            let ended = rounds(&mut windows, self.order.rounds, seen);
            seen.slowest = windows.slowest;
            ended
        });
        seen.stop = ended.err();
        Ok(())
    }
    fn judge(&self, _lines: &[Line]) -> Vec<Check> {
        judge(&self.seen, self.order.rounds)
    }
    fn record(&self, result: &mut Value) {
        let seen = &self.seen;
        let control = |(ground, tally): &(Ground, Tally)| json!([ground.name(), tally.line()]);
        result["controls"] = seen.controls.iter().map(control).collect();
        result["rounds"] = seen.rounds.into();
        result["moving"] = seen.moving.line();
        result["settled"] = seen.settled.line();
        result["firstBlack"] = seen.first_black.clone().into();
        result["slowestLookMs"] = (seen.slowest.as_millis() as u64).into();
    }
}

fn rounds(stage: &mut impl Stage, wanted: u32, seen: &mut Seen) -> Result<(), Stop> {
    controls(stage, seen)?;
    stage.show(Ground::Normal)?;
    for number in 1..=wanted {
        stage.ask()?;
        // A capture that runs can change how Windows shows the window, so every second round has none during a step.
        round(stage, number, number % 2 == 1, seen)?;
        seen.rounds = number;
    }
    controls(stage, seen)
}

fn controls(stage: &mut impl Stage, seen: &mut Seen) -> Result<(), Stop> {
    stage.capture(true)?;
    for ground in [Ground::Black, Ground::Normal, Ground::Frozen] {
        stage.show(ground)?;
        stage.rest(SETTLE)?;
        // The picture that waits now can be one from before the page stood still, and it would count as a new one.
        stage.look()?;
        let mut tally = Tally::default();
        for _ in 0..CONTROL {
            stage.rest(SAMPLE)?;
            tally.add(&stage.look()?);
        }
        seen.controls.push((ground, tally));
        if !ground.holds(&tally) {
            let (ground, tally) = (ground.name(), tally.line());
            return Err(Stop::Failed(format!(
                "the {ground} control failed: {tally}"
            )));
        }
    }
    Ok(())
}

/// `whole` says whether pictures are taken during the steps too, or only after each.
fn round(stage: &mut impl Stage, number: u32, whole: bool, seen: &mut Seen) -> Result<(), Stop> {
    stage.capture(whole)?;
    let mut was_small = false;
    for size in 0..SIZES {
        stage.act(Step::Size(size))?;
        stage.rest(SAMPLE)?;
        // Windows says that it took a size, but not that the window did. A window can be a little behind.
        was_small |= stage.is_small();
        if whole {
            let shots = stage.look()?;
            seen.moving.add(&shots);
            seen.note(&shots, number, Step::Size(size));
        }
    }
    seen.small += u32::from(was_small);
    settle(stage, number, Step::Size(SIZES - 1), seen)?;
    let mut steps = vec![Step::Maximise, Step::Unmaximise, Step::Minimise, Step::Show];
    if stage.has_other_screen() {
        steps.extend([Step::ToOtherScreen, Step::Back]);
    }
    steps.extend([Step::OpenAnother, Step::CloseIt]);
    for step in steps {
        stage.capture(whole)?;
        stage.act(step)?;
        if step == Step::Minimise {
            // Such a window has no content.
            stage.rest(SMALL)?;
        } else {
            settle(stage, number, step, seen)?;
        }
    }
    Ok(())
}

fn settle(stage: &mut impl Stage, number: u32, step: Step, seen: &mut Seen) -> Result<(), Stop> {
    stage.capture(true)?;
    stage.rest(SETTLE)?;
    for _ in 0..SAMPLES {
        stage.rest(SAMPLE)?;
        let shots = stage.look()?;
        seen.settled.add(&shots);
        seen.note(&shots, number, step);
    }
    Ok(())
}

impl Seen {
    fn black(&self) -> usize {
        self.moving.black + self.settled.black
    }
    fn note(&mut self, shots: &[Shot], round: u32, step: Step) {
        if shots.iter().any(|shot| shot.sample == Sample::Black) {
            self.first_black
                .get_or_insert_with(|| format!("round {round}, {step:?}"));
        }
    }
}

fn judge(seen: &Seen, wanted: u32) -> Vec<Check> {
    let done = seen.rounds;
    let stop = seen.stop.as_ref().map(Stop::reason);
    let Tally {
        stale,
        blank,
        other_size,
        ..
    } = seen.settled;
    let settled = seen.settled.all();
    let rounds = Check::new(
        "PICTURE_ROUNDS",
        if done == wanted && stop.is_none() {
            Status::Pass
        } else {
            Status::CouldNotJudge
        },
        // A pass shows this line only, so it tells of empty windows too.
        stop.map_or_else(
            || {
                format!(
                    "{done} of {wanted} rounds, with good controls before and after them; of {settled} samples after the \
                     steps {blank} had one colour only and {stale} no new picture"
                )
            },
            |stop| format!("{done} of {wanted} rounds; {stop}"),
        ),
    );
    let all = seen.moving.all() + seen.settled.all();
    let black = Check::new(
        "PICTURE_BLACK",
        match (seen.black(), all) {
            (0, 0) => Status::CouldNotJudge,
            (0, _) => Status::Pass,
            _ => Status::Finding,
        },
        format!(
            "{} of {all} samples were black{}",
            seen.black(),
            seen.first_black
                .as_ref()
                .map_or_else(String::new, |place| format!("; the first: {place}"))
        ),
    );
    // More than a tenth is too many for a verdict.
    let few = |bad: usize, all: usize| {
        if bad * 10 > all {
            Status::CouldNotJudge
        } else {
            Status::Pass
        }
    };
    // While the window moves, a picture can be late for other reasons.
    let stale = Check::new(
        "PICTURE_STALE",
        few(stale, settled),
        format!("{stale} of {settled} samples had no new picture, although the page draws"),
    );
    // The part of such a picture that is judged is not the content of the window.
    let size = Check::new(
        "PICTURE_SIZE",
        few(other_size, settled),
        format!("{other_size} of {settled} pictures had another size than the window"),
    );
    let small = seen.small.min(done);
    let resize = Check::new(
        "PICTURE_RESIZE",
        few((done - small) as usize, done as usize),
        format!("the window got as small as it was told to in {small} of {done} rounds"),
    );
    vec![rounds, black, stale, size, resize]
}

struct Watched {
    handle: HWND,
    /// The handle as the page driver writes it.
    text: String,
    capture: Option<Capture>,
    shown: Option<Look>,
}
impl Watched {
    fn new(text: &str) -> Result<Self, Stop> {
        let handle: isize = text
            .parse()
            .map_err(|_| Stop::Failed("the page driver gave no number for a window".into()))?;
        Ok(Self {
            handle: handle as HWND,
            text: text.into(),
            capture: None,
            shown: None,
        })
    }
}

struct Windows<'a, 'b> {
    running: &'a mut Running<'b>,
    order: &'a Order,
    print: &'a mut dyn FnMut(Value),
    reader: Reader,
    /// The main window, and the other one while it is open.
    watched: Vec<Watched>,
    /// Where the main window was at first, and on which screen.
    place: RECT,
    home: HMONITOR,
    ground: Option<Ground>,
    /// What was last said of the machine.
    said: Vec<Value>,
    pictures: usize,
    slowest: Duration,
}
impl<'a, 'b> Windows<'a, 'b> {
    fn new(
        running: &'a mut Running<'b>,
        order: &'a Order,
        print: &'a mut dyn FnMut(Value),
    ) -> Result<Self, Stop> {
        let main = Watched::new(running.main)?;
        // The shell shows the window before the page can be pressed.
        running
            .page
            .read(running.main, "picture-state", running.wait)?;
        let mut place = RECT::default();
        // SAFETY: A writable rectangle; the call fails for a window that is gone.
        if unsafe { GetWindowRect(main.handle, &mut place) } == 0 {
            return Err(Failure::last("GetWindowRect").into());
        }
        Ok(Self {
            running,
            order,
            print,
            reader: Reader::new()?,
            home: monitor(main.handle),
            watched: vec![main],
            place,
            ground: None,
            said: Vec::new(),
            pictures: 0,
            slowest: Duration::ZERO,
        })
    }
    fn main(&self) -> HWND {
        self.watched[0].handle
    }
    fn other_screen(&self) -> Option<HMONITOR> {
        monitors().into_iter().find(|it| *it != self.home)
    }
    /// The sizes that the main window gets on its screen.
    fn sizes(&self) -> [Size; SIZES] {
        // SAFETY: Plain query.
        let dpi = unsafe { GetDpiForWindow(self.main()) } as i32;
        let least = Size {
            width: LEAST.width * dpi / 96,
            height: LEAST.height * dpi / 96,
        };
        sizes(size(self.place), least)
    }
    /// Asks a window for its new place. Its own thread does the work.
    fn move_to(&self, left: i32, top: i32, size: Size) -> Result<(), Stop> {
        let flags = SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER;
        // SAFETY: Fails for a window that is gone.
        let asked = unsafe {
            SetWindowPos(
                self.main(),
                ptr::null_mut(),
                left,
                top,
                size.width,
                size.height,
                flags,
            )
        };
        if asked == 0 {
            return Err(Failure::last("SetWindowPos").into());
        }
        Ok(())
    }
    fn until(&mut self, what: &str, done: impl Fn() -> bool) -> Result<(), Stop> {
        let until = Instant::now() + ANSWER;
        while !done() {
            if Instant::now() >= until {
                return Err(Stop::Failed(format!("the window did not {what}")));
            }
            self.rest(Duration::from_millis(20))?;
        }
        Ok(())
    }
    /// Waits until the page of a window says that it shows this ground.
    fn until_shown(&mut self, window: &str, ground: Ground) -> Result<(), Stop> {
        let until = Instant::now() + ANSWER;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let ground = ground.name();
                return Err(Stop::Failed(format!(
                    "a page did not say in time that it shows the {ground} ground"
                )));
            }
            let limit = left.max(Duration::from_millis(1));
            let page = &mut self.running.page;
            let answer = page.request_read(window, "picture-state", limit, self.running.wait)?;
            if answer["data"]["text"] == ground.name() {
                return Ok(());
            }
            self.rest(Duration::from_millis(20))?;
        }
    }
}
impl Stage for Windows<'_, '_> {
    fn ask(&mut self) -> Result<(), Stop> {
        let seen = display::see(monitor(self.main()), Some(self.running.shell));
        let facts = display::judge(&seen, self.order.card);
        let lines: Vec<_> = facts.iter().map(|fact| fact.line()).collect();
        if lines != self.said {
            for line in &lines {
                (self.print)(line.clone());
            }
            self.said = lines;
        }
        match display::refusal(&facts) {
            Some(reason) if !self.order.rehearsal => Err(Stop::Refused(reason)),
            _ => Ok(()),
        }
    }
    fn has_other_screen(&self) -> bool {
        self.other_screen().is_some()
    }
    fn show(&mut self, ground: Ground) -> Result<(), Stop> {
        let main = self.running.main;
        let button = format!("picture-{}", ground.name());
        self.running
            .page
            .press_button(main, &button, self.running.wait)?;
        self.ground = Some(ground);
        self.until_shown(main, ground)
    }
    fn act(&mut self, step: Step) -> Result<(), Stop> {
        let main = self.main();
        let show = |command| {
            // SAFETY: Fails for a window that is gone. The thread of the window does the work.
            unsafe { ShowWindowAsync(main, command) };
        };
        // SAFETY: Plain queries.
        let (is_large, is_small) =
            unsafe { (move || IsZoomed(main) != 0, move || IsIconic(main) != 0) };
        let rest = size(self.place);
        match step {
            Step::Size(number) => {
                self.move_to(self.place.left, self.place.top, self.sizes()[number])
            }
            Step::Maximise => {
                show(SW_MAXIMIZE);
                self.until("fill the screen", is_large)
            }
            Step::Unmaximise => {
                show(SW_RESTORE);
                self.until("get its size back", move || !is_large())
            }
            Step::Minimise => {
                show(SW_MINIMIZE);
                self.until("get small", is_small)
            }
            Step::Show => {
                show(SW_RESTORE);
                self.until("come back", move || !is_small())
            }
            Step::ToOtherScreen => {
                let other = self
                    .other_screen()
                    .ok_or_else(|| Stop::Failed("the other screen is gone".into()))?;
                let area = work_area(other)?;
                self.move_to(area.left, area.top, rest)?;
                self.until("reach the other screen", move || monitor(main) == other)
            }
            Step::Back => {
                let home = self.home;
                self.move_to(self.place.left, self.place.top, rest)?;
                self.until("come back from the other screen", move || {
                    monitor(main) == home
                })
            }
            Step::OpenAnother => {
                let text = self.running.main.to_string();
                let (page, wait) = (&mut self.running.page, self.running.wait);
                page.press_button(&text, "picture-open", wait)?;
                let new = page.refresh_windows(self.running.shell.pid, 1, &[text], wait)?;
                self.watched.push(Watched::new(&new[0])?);
                self.until_shown(&new[0], Ground::Normal)
            }
            Step::CloseIt => {
                let Watched { handle, text, .. } = self
                    .watched
                    .pop()
                    .ok_or_else(|| Stop::Failed("no other window is open".into()))?;
                self.running.page.close_window(&text, self.running.wait)?;
                self.until("close", move || !is_there(handle))
            }
        }
    }
    fn is_small(&self) -> bool {
        let mut now = RECT::default();
        // SAFETY: A writable rectangle; the call fails for a window that is gone.
        let read = unsafe { GetWindowRect(self.main(), &mut now) } != 0;
        read && size(now) == self.sizes()[SMALLEST]
    }
    fn capture(&mut self, on: bool) -> Result<(), Stop> {
        for watched in &mut self.watched {
            if !on {
                watched.capture = None;
            } else if watched.capture.is_none() {
                watched.capture = Some(Capture::start(&self.reader, watched.handle as isize)?);
                watched.shown = None;
            }
        }
        Ok(())
    }
    fn rest(&mut self, time: Duration) -> Result<(), Stop> {
        let mut failure = None;
        let watched = &mut self.watched;
        pump(time, || {
            let mut captures = watched.iter_mut().filter_map(|it| it.capture.as_mut());
            failure = captures.find_map(|capture| capture.drain().err());
            failure.is_some()
        });
        // This is how a person stops the run.
        if !is_there(self.main()) {
            return Err(Stop::Failed("the main window was closed".into()));
        }
        failure.map_or(Ok(()), |failure| Err(failure.into()))
    }
    fn look(&mut self) -> Result<Vec<Shot>, Stop> {
        let start = Instant::now();
        let mut shots = Vec::new();
        for watched in &mut self.watched {
            let Some(capture) = &mut watched.capture else {
                continue;
            };
            let (bounds, client) = place(watched.handle)?;
            let taken = capture.take(&self.reader, Insets::between(bounds, client))?;
            let other_size = taken.as_ref().is_some_and(|(_, it)| *it != bounds.size());
            // A window too small to judge gives no picture.
            let frame = taken.and_then(|(frame, _)| frame);
            let sample = sample(frame.as_ref().map(Look::of), &mut watched.shown);
            if let Some(frame) = &frame
                && sample == Sample::Black
                && self.ground == Some(Ground::Normal)
                && self.pictures < PICTURES
            {
                self.pictures += 1;
                let name = format!("black-{}.bmp", self.pictures);
                fs::write(
                    self.running.app.folder.media.join(name),
                    frames::bitmap(frame),
                )
                .map_err(|error| Failure {
                    call: "WriteFile picture",
                    number: error.raw_os_error().unwrap_or(0) as u32,
                })?;
            }
            shots.push(Shot { sample, other_size });
        }
        self.slowest = self.slowest.max(start.elapsed());
        Ok(shots)
    }
}

/// The sizes of the first step: in equal parts down to the smallest one and back.
fn sizes(rest: Size, least: Size) -> [Size; SIZES] {
    std::array::from_fn(|number| {
        let parts = number.abs_diff(SMALLEST) as i32;
        let all = (SIZES / 2) as i32;
        let part = |rest: i32, least: i32| least + (rest - least).max(0) * parts / all;
        Size {
            width: part(rest.width, least.width),
            height: part(rest.height, least.height),
        }
    })
}

fn is_there(window: HWND) -> bool {
    // SAFETY: Plain query.
    unsafe { IsWindow(window) != 0 }
}
fn monitor(window: HWND) -> HMONITOR {
    // SAFETY: Plain query.
    unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }
}
fn size(rect: RECT) -> Size {
    rectangle(rect).size()
}
fn rectangle(rect: RECT) -> Rect {
    Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

/// The visible bounds of a window and its client area, both in the pixels of the screen.
fn place(window: HWND) -> Result<(Rect, Rect), Failure> {
    let (mut bounds, mut client) = (RECT::default(), RECT::default());
    // SAFETY: A writable rectangle with its size; the call fails for a window that is gone.
    let code = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            ptr::from_mut(&mut bounds).cast(),
            size_of::<RECT>() as u32,
        )
    };
    if code != 0 {
        return Err(Failure {
            call: "DwmGetWindowAttribute",
            number: code as u32,
        });
    }
    let mut corner = POINT::default();
    // SAFETY: Writable records. The client area begins at 0, 0 of itself.
    let read = unsafe {
        GetClientRect(window, &mut client) != 0 && ClientToScreen(window, &mut corner) != 0
    };
    if !read {
        return Err(Failure::last("GetClientRect"));
    }
    let client = Rect {
        left: corner.x,
        top: corner.y,
        right: corner.x + client.right,
        bottom: corner.y + client.bottom,
    };
    Ok((rectangle(bounds), client))
}

/// The part of a screen that the bar of Windows leaves free.
fn work_area(monitor: HMONITOR) -> Result<RECT, Failure> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: A writable record with its size.
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err(Failure::last("GetMonitorInfoW"));
    }
    Ok(info.rcWork)
}

fn monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: The list below, which outlives the call that hands it here.
        unsafe { (*(list as *mut Vec<HMONITOR>)).push(monitor) };
        1
    }
    let mut list = Vec::new();
    // SAFETY: The function above and the list that it fills, during this call only.
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(add),
            ptr::from_mut(&mut list) as LPARAM,
        );
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const GOOD: Shot = Shot {
        sample: Sample::Good,
        other_size: false,
    };
    fn shot(sample: Sample) -> Shot {
        Shot { sample, ..GOOD }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Did {
        Ask,
        Show(Ground),
        Act(Step),
        Capture(bool),
        Rest(u64),
        Look,
    }
    /// Windows that do what they are told, and write it down.
    #[derive(Default)]
    struct Made {
        did: Vec<Did>,
        other_screen: bool,
        ground: Option<Ground>,
        /// The page has drawn since the last look.
        waits: bool,
        /// The last size, and whether the window takes none.
        size: Option<usize>,
        rigid: bool,
        open: bool,
        capturing: bool,
        /// What the looks with these numbers give, counted from 0, instead of what is right.
        shots: BTreeMap<usize, Shot>,
        looks: usize,
        /// The question about the machine that is refused, counted from 1.
        refused: Option<usize>,
        /// The thing done, counted from 0, that fails, as when the main window was closed.
        fails: Option<usize>,
    }
    impl Made {
        fn done(&mut self, did: Did) -> Result<(), Stop> {
            self.did.push(did);
            if self.fails.is_some_and(|at| self.did.len() > at) {
                return Err(Stop::Failed("closed".into()));
            }
            Ok(())
        }
        fn count(&self, wanted: Did) -> usize {
            self.did.iter().filter(|did| **did == wanted).count()
        }
    }
    impl Stage for Made {
        fn ask(&mut self) -> Result<(), Stop> {
            self.done(Did::Ask)?;
            if self.refused == Some(self.count(Did::Ask)) {
                return Err(Stop::Refused("remote".into()));
            }
            Ok(())
        }
        fn has_other_screen(&self) -> bool {
            self.other_screen
        }
        fn show(&mut self, ground: Ground) -> Result<(), Stop> {
            self.ground = Some(ground);
            // The ground that stands still is drawn once too.
            self.waits = true;
            self.done(Did::Show(ground))
        }
        fn is_small(&self) -> bool {
            self.size == Some(4)
        }
        fn act(&mut self, step: Step) -> Result<(), Stop> {
            match step {
                Step::Size(size) if !self.rigid => self.size = Some(size),
                Step::OpenAnother => self.open = true,
                Step::CloseIt => self.open = false,
                _ => {}
            }
            self.done(Did::Act(step))
        }
        fn capture(&mut self, on: bool) -> Result<(), Stop> {
            self.capturing = on;
            self.done(Did::Capture(on))
        }
        fn rest(&mut self, time: Duration) -> Result<(), Stop> {
            self.waits |= self.ground != Some(Ground::Frozen);
            self.done(Did::Rest(time.as_millis() as u64))
        }
        fn look(&mut self) -> Result<Vec<Shot>, Stop> {
            self.done(Did::Look)?;
            assert!(self.capturing, "a look at nothing");
            let right = shot(match self.ground {
                Some(Ground::Black) => Sample::Black,
                _ if !std::mem::take(&mut self.waits) => Sample::Stale,
                _ => Sample::Good,
            });
            let given = self.shots.get(&self.looks).copied().unwrap_or(right);
            self.looks += 1;
            Ok([given, GOOD][..1 + usize::from(self.open)].to_vec())
        }
    }

    /// The looks of the first controls, of which each begins with one that does not count, and those of a round with and
    /// without pictures during the steps.
    const FIRST: usize = 3 * (1 + CONTROL);
    const WHOLE: usize = SIZES + AFTER;
    const AFTER: usize = 6 * SAMPLES;

    /// Runs the rounds and judges them, as the case does.
    fn play(made: &mut Made, wanted: u32) -> (Seen, Vec<Status>) {
        let mut seen = Seen::default();
        seen.stop = rounds(made, wanted, &mut seen).err();
        let checks = judge(&seen, wanted);
        let statuses = checks.iter().map(|check| check.status).collect();
        (seen, statuses)
    }
    const PASS: [Status; 5] = [Status::Pass; 5];

    #[test]
    fn a_round_has_every_step_in_its_order() {
        let mut made = Made {
            capturing: true,
            ..Made::default()
        };
        let mut seen = Seen::default();
        round(&mut made, 1, true, &mut seen).unwrap();
        let mut expected = vec![Did::Capture(true)];
        for size in 0..10 {
            expected.extend([Did::Act(Step::Size(size)), Did::Rest(100), Did::Look]);
        }
        let mut settled = vec![Did::Capture(true), Did::Rest(500)];
        settled.extend([Did::Rest(100), Did::Look].repeat(10));
        expected.extend(&settled);
        for step in [
            Step::Maximise,
            Step::Unmaximise,
            Step::Minimise,
            Step::Show,
            Step::OpenAnother,
            Step::CloseIt,
        ] {
            expected.extend([Did::Capture(true), Did::Act(step)]);
            if step == Step::Minimise {
                expected.push(Did::Rest(1000));
            } else {
                expected.extend(&settled);
            }
        }
        assert_eq!(made.did, expected);
        assert_eq!((seen.moving.good, seen.settled.good), (10, 70));

        // The other screen comes between the small window and the new one.
        let mut made = Made {
            other_screen: true,
            ..Made::default()
        };
        round(&mut made, 1, true, &mut Seen::default()).unwrap();
        let steps: Vec<_> = made
            .did
            .iter()
            .filter(|did| matches!(did, Did::Act(step) if !matches!(step, Step::Size(_))))
            .collect();
        let away = [
            Step::Show,
            Step::ToOtherScreen,
            Step::Back,
            Step::OpenAnother,
        ];
        assert_eq!(steps[3..7], away.map(Did::Act).iter().collect::<Vec<_>>());
    }

    /// No picture is taken while something happens to a window, so nothing is looked at between the sizes either.
    #[test]
    fn every_second_round_takes_pictures_only_after_each_step() {
        let mut made = Made::default();
        let mut seen = Seen::default();
        round(&mut made, 2, false, &mut seen).unwrap();
        assert_eq!((seen.moving.all(), seen.settled.all()), (0, 70));
        let mut capturing = false;
        for did in &made.did {
            match did {
                Did::Capture(on) => capturing = *on,
                Did::Act(step) => assert!(!capturing, "{step:?}"),
                _ => {}
            }
        }

        let mut made = Made::default();
        let (seen, statuses) = play(&mut made, 4);
        assert_eq!(statuses, PASS);
        assert_eq!((seen.moving.all(), seen.settled.all()), (20, 280));
        assert_eq!(made.looks, 2 * FIRST + 2 * WHOLE + 2 * AFTER);
        assert_eq!(made.count(Did::Ask), 4);
    }

    #[test]
    fn one_black_sample_is_a_finding() {
        // Between two sizes, after a step, and in a round without pictures during the steps.
        for (at, place) in [
            (FIRST + 3, "round 1, Size(3)"),
            (FIRST + 10, "round 1, Size(9)"),
            (FIRST + 20, "round 1, Maximise"),
            (FIRST + WHOLE - 1, "round 1, CloseIt"),
            (FIRST + WHOLE + 10, "round 2, Maximise"),
        ] {
            let mut made = Made {
                shots: BTreeMap::from([(at, shot(Sample::Black))]),
                ..Made::default()
            };
            let (seen, statuses) = play(&mut made, 2);
            assert_eq!(seen.first_black.as_deref(), Some(place));
            assert_eq!(statuses[1], Status::Finding, "{place}");
            // The other rounds are done all the same, so that the result says how often it happens.
            assert_eq!(seen.rounds, 2);
        }
    }

    #[test]
    fn a_control_that_fails_ends_the_run() {
        for (at, sample) in [
            // One sample of the black ground that is not black.
            (1, Sample::Good),
            (20, Sample::Stale),
            (22, Sample::Black),
            // One new picture of the page that stands still.
            (62, Sample::Good),
        ] {
            let mut made = Made {
                shots: BTreeMap::from([(at, shot(sample))]),
                ..Made::default()
            };
            let (seen, statuses) = play(&mut made, 2);
            assert_eq!(seen.rounds, 0, "{at}");
            assert_eq!(made.count(Did::Ask), 0, "{at}");
            assert_eq!(statuses[..2], [Status::CouldNotJudge; 2], "{at}");
            // The same after the rounds.
            let after = FIRST + WHOLE + AFTER + at;
            let mut made = Made {
                shots: BTreeMap::from([(after, shot(sample))]),
                ..Made::default()
            };
            let (seen, statuses) = play(&mut made, 2);
            assert_eq!(seen.rounds, 2, "{at}");
            assert_eq!(statuses[..2], [Status::CouldNotJudge, Status::Pass]);
        }
        // Two pictures of the normal ground can be late or of one colour, but no more of them.
        for (blank, rounds) in [(1, 2), (2, 0)] {
            let late = [(22, shot(Sample::Stale))];
            let blank = (30..30 + blank).map(|at| (at, shot(Sample::Blank)));
            let mut made = Made {
                shots: late.into_iter().chain(blank).collect(),
                ..Made::default()
            };
            assert_eq!(play(&mut made, 2).0.rounds, rounds);
        }
    }

    /// Windows of one colour are no finding, but whoever reads only the last line learns of them.
    #[test]
    fn a_pass_tells_of_empty_windows() {
        let shots = (FIRST + SIZES..FIRST + WHOLE).map(|at| (at, shot(Sample::Blank)));
        let mut made = Made {
            shots: shots.collect(),
            ..Made::default()
        };
        let (seen, statuses) = play(&mut made, 1);
        assert_eq!(statuses, PASS);
        let reason = judge(&seen, 1).remove(0).detail;
        assert!(reason.contains("of 70 samples"), "{reason}");
        assert!(reason.contains(" 60 had one colour"), "{reason}");
    }

    #[test]
    fn a_window_that_takes_no_size_cannot_be_judged() {
        for (rigid, status) in [(false, Status::Pass), (true, Status::CouldNotJudge)] {
            let mut made = Made {
                rigid,
                ..Made::default()
            };
            assert_eq!(play(&mut made, 2).1[4], status);
        }
        // Too slow once in ten rounds is still often enough.
        for (small, status) in [(9, Status::Pass), (8, Status::CouldNotJudge)] {
            let seen = Seen {
                rounds: 10,
                small,
                ..Seen::default()
            };
            assert_eq!(judge(&seen, 10)[4].status, status);
        }
    }

    #[test]
    fn too_many_samples_without_a_new_picture_cannot_be_judged() {
        // A round has 60 looks after its steps, and 70 samples, because one step leaves two windows.
        for (count, status) in [(7, Status::Pass), (8, Status::CouldNotJudge)] {
            let first = FIRST + SIZES;
            let shots = (first..first + count).map(|at| (at, shot(Sample::Stale)));
            let mut made = Made {
                shots: shots.collect(),
                ..Made::default()
            };
            let (seen, statuses) = play(&mut made, 1);
            assert_eq!((seen.settled.stale, seen.settled.all()), (count, 70));
            let mut expected = PASS;
            expected[2] = status;
            assert_eq!(statuses, expected);
        }
        // Between the sizes they are only counted.
        let shots = (FIRST..FIRST + SIZES).map(|at| (at, shot(Sample::Stale)));
        let mut made = Made {
            shots: shots.collect(),
            ..Made::default()
        };
        let (seen, statuses) = play(&mut made, 1);
        assert_eq!((seen.moving.stale, statuses), (10, PASS.to_vec()));
    }

    #[test]
    fn too_many_pictures_of_another_size_cannot_be_judged_once_the_window_rests() {
        let other = Shot {
            other_size: true,
            ..GOOD
        };
        let settled = FIRST + SIZES;
        // All of those between the sizes, and then more than a tenth of the others.
        for (looks, status) in [
            (FIRST..settled + 7, Status::Pass),
            (settled..settled + 8, Status::CouldNotJudge),
        ] {
            let mut made = Made {
                shots: looks.map(|at| (at, other)).collect(),
                ..Made::default()
            };
            let mut expected = PASS;
            expected[3] = status;
            assert_eq!(play(&mut made, 1).1, expected);
        }
    }

    #[test]
    fn a_machine_that_does_not_fit_is_refused_but_not_in_a_rehearsal() {
        for (good, rehearsal, taken) in [
            (Some(true), false, true),
            (Some(false), false, false),
            (None, false, false),
            (Some(false), true, true),
        ] {
            let facts = [
                Fact::new("lock", Some(true), json!({})),
                Fact::new("card", good, json!({})),
            ];
            let mut shown = Vec::new();
            let answer = order(rehearsal).accept(&facts, &mut |line| shown.push(line));
            assert_eq!(answer.is_ok(), taken, "{good:?}");
            assert_eq!(shown, facts.map(|fact| fact.line()));
        }
    }

    fn order(rehearsal: bool) -> Order {
        let mut words = vec!["--app-root", "root", "--card", "10DE:1234", "--rounds", "2"];
        words.extend(if rehearsal {
            ["--rehearsal", "--machine", "test"].iter()
        } else {
            [leave::ARGUMENT, "2020-02-29"].iter()
        });
        Order::parse(&words).unwrap()
    }

    #[test]
    fn a_refusal_or_a_failure_ends_the_rounds() {
        let finding = || (Verdict::Finding, "black".to_string());
        let open = || (Verdict::CouldNotJudge, "stopped".to_string());
        // Before the first round and before the third.
        for (refused, done) in [(1, 0), (3, 2)] {
            let mut made = Made {
                refused: Some(refused),
                ..Made::default()
            };
            let (seen, statuses) = play(&mut made, 4);
            assert_eq!(seen.rounds, done);
            assert_eq!(statuses[0], Status::CouldNotJudge);
            let expected = (Verdict::CouldNotBegin, "remote".to_string());
            assert_eq!(last(open(), &order(false), &seen), expected);
            // A black window before that is a finding all the same.
            assert_eq!(last(finding(), &order(false), &seen), finding());
        }
        for at in [0, 5, 200, 400] {
            let mut made = Made {
                fails: Some(at),
                ..Made::default()
            };
            let (seen, statuses) = play(&mut made, 4);
            assert_eq!(made.did.len(), at + 1);
            assert_eq!(statuses[0], Status::CouldNotJudge);
            assert_eq!(last(open(), &order(false), &seen), open());
        }
    }

    #[test]
    fn a_rehearsal_never_judges() {
        for verdict in [
            Verdict::Pass,
            Verdict::Finding,
            Verdict::CouldNotBegin,
            Verdict::CouldNotJudge,
        ] {
            let seen = Seen::default();
            let ended = last((verdict, "why".into()), &order(true), &seen);
            assert_eq!(ended.0, Verdict::CouldNotJudge);
            let says = format!("it ended with {verdict:?}: why");
            assert!(ended.1.contains(&says), "{ended:?}");
            // Without the switch the verdict stays.
            let ended = last((verdict, "why".into()), &order(false), &seen);
            assert_eq!(ended, (verdict, "why".into()));
        }
    }

    /// The script asks for the words above. It waits eight minutes, and if it ended the program, the application would stay.
    #[test]
    fn a_rehearsal_fits_its_script() {
        let script = include_str!("../../screen/run.ps1");
        assert!(script.contains(" $rehearsal 8 -Wanted 4 -Says 'it ended with Pass'"));
        let mut picture = Picture {
            order: order(true),
            print: &mut |_| {},
            seen: Seen::default(),
        };
        let cleanup = Duration::from_secs(60);
        assert!(picture.limit() + cleanup < Duration::from_secs(8 * 60));
        // Every round of the gate can take twice its time.
        picture.order.rounds = ROUNDS;
        assert!(picture.limit() >= Duration::from_secs(40) * ROUNDS);
    }

    #[test]
    fn a_run_needs_a_leave_and_a_rehearsal_its_machine() {
        let parse = |line: &str| Order::parse(&line.split(' ').collect::<Vec<_>>());
        let common = "--app-root root --card 10DE:1234 --rounds 50";
        let good = parse(&format!("{common} --i-was-told-to 2020-02-29")).unwrap();
        assert_eq!((good.rounds, good.rehearsal), (50, false));
        assert_eq!(good.right, "2020-02-29");
        let good = parse(&format!("--machine test {common} --rehearsal")).unwrap();
        assert_eq!((good.right.as_str(), good.rehearsal), ("test", true));
        for wrong in [
            common.to_string(),
            format!("{common} --rehearsal"),
            format!("{common} --machine test"),
            format!("{common} --rehearsal --i-was-told-to 2020-02-29"),
            format!("{common} --machine test --rehearsal --rehearsal"),
            format!("{common} --machine test --rehearsal --i-was-told-to 2020-02-29"),
            format!("{common} --i-was-told-to 2020-02-29").replace("50", "51"),
            format!("{common} --i-was-told-to 2020-02-29").replace("50", "0"),
            format!("{common} --i-was-told-to 2020-02-29").replace("10DE", "NVIDIA"),
        ] {
            assert_eq!(parse(&wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_sizes_go_down_to_the_smallest_and_back() {
        let size = |width, height| Size { width, height };
        let (rest, least) = (size(1300, 850), size(800, 600));
        let widths = sizes(rest, least).map(|size| size.width);
        let expected = [1200, 1100, 1000, 900, 800, 900, 1000, 1100, 1200, 1300];
        assert_eq!(widths, expected);
        assert_eq!(sizes(rest, least)[4], least);
        assert_eq!(sizes(rest, least)[9], rest);
        // On a small screen no size is below the smallest one.
        let small = sizes(size(700, 850), least);
        assert!(small.iter().all(|it| it.width == 800 && it.height >= 600));
    }

    /// Nothing is shown for it: the window of the desktop itself is there in every session with a screen.
    #[test]
    fn the_screens_are_listed_once() {
        let mut screens = monitors();
        let all = screens.len();
        screens.sort_unstable();
        screens.dedup();
        assert_eq!(screens.len(), all);
        for screen in screens {
            let area = rectangle(work_area(screen).unwrap()).size();
            assert!(area.width > 0 && area.height > 0);
        }
    }
}
